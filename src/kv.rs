use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use crate::btree::{
    BTree, Comparison, InsertOutcome, RemoveOutcome, UpdateMode, key_is_valid, val_is_valid,
};
use crate::error::{Error, Result};
use crate::free_list::FreeList;
use crate::pager::file::{FilePager, SnapshotPager};
use crate::pager::recycle::RecyclePager;
use crate::pager::{PageId, byte_size};

mod cursor;
mod read_set;

use cursor::CombinedCursor;
pub use cursor::RecordingCursor;
use read_set::{KeyRange, ReadSet};

pub const MAGIC: &[u8; 8] = b"SandroDB";
pub const FORMAT_VERSION: u64 = 3;
pub const META_SIZE: usize = 72;

pub struct Kv {
    state: Mutex<KvState>,
}

struct KvState {
    pager: FilePager,
    free: FreeList,
    tree: BTree,
    allocated: HashSet<PageId>,
    version: u64,
    ongoing_versions: BTreeMap<u64, usize>,
    history: Vec<CommittedTransaction>,
    failed: bool,
}

struct CommittedTransaction {
    version: u64,
    written_keys: BTreeSet<Vec<u8>>,
}

pub struct KvTransaction<'a> {
    kv: &'a Kv,
    snapshot_root: BTree,
    snapshot_pages: SnapshotPager,
    snapshot_version: u64,
    pending_writes: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    read_set: ReadSet,
    state: TransactionState,
}

#[derive(Clone, Copy, PartialEq)]
enum TransactionState {
    Open,
    Aborted,
}

#[derive(Clone, Copy)]
struct Meta {
    root: PageId,
    flushed: u64,
    free: FreeList,
    version: u64,
}

impl Kv {
    pub fn open(path: impl AsRef<Path>) -> Result<Kv> {
        let file = open_file_synced(path.as_ref())?;
        let file_size = file.metadata()?.len();
        let meta_on_disk = if file_size > 0 {
            Some(read_meta(&file, file_size)?)
        } else {
            None
        };

        let mut pager = FilePager::open(file, meta_on_disk.map_or(1, |meta| meta.flushed))?;

        let mut allocated = HashSet::new();

        let (free, tree) = match meta_on_disk {
            None => {
                let mut free = FreeList::create(&mut pager)?;
                let tree = BTree::create(&mut RecyclePager::new(
                    &mut pager,
                    &mut free,
                    &mut allocated,
                ))?;

                (free, tree)
            }
            Some(meta) => (meta.free, BTree::open(meta.root)),
        };

        let mut state = KvState {
            pager,
            free,
            tree,
            allocated,
            version: meta_on_disk.map_or(0, |meta| meta.version),
            ongoing_versions: BTreeMap::new(),
            history: Vec::new(),
            failed: false,
        };

        if meta_on_disk.is_none() {
            state.write_pages_and_meta()?;
        }

        Ok(Kv {
            state: Mutex::new(state),
        })
    }

    pub fn begin(&self) -> KvTransaction<'_> {
        let mut state = self.lock_state();
        let version = state.version;

        state.add_ongoing_version(version);

        KvTransaction {
            kv: self,
            snapshot_root: BTree::open(state.tree.root()),
            snapshot_pages: state.pager.capture_snapshot(),
            snapshot_version: version,
            pending_writes: BTreeMap::new(),
            read_set: ReadSet::default(),
            state: TransactionState::Open,
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, KvState> {
        self.state
            .lock()
            .expect("a thread panicked while holding the KV state")
    }
}

impl KvState {
    fn capture_meta(&self) -> Meta {
        Meta {
            root: self.tree.root(),
            flushed: self.pager.flushed(),
            free: self.free,
            version: self.version,
        }
    }

    fn add_ongoing_version(&mut self, version: u64) {
        *self.ongoing_versions.entry(version).or_insert(0) += 1;
    }

    fn remove_ongoing_version(&mut self, version: u64) {
        let Some(count) = self.ongoing_versions.get_mut(&version) else {
            return;
        };

        *count -= 1;

        if *count == 0 {
            self.ongoing_versions.remove(&version);
        }
    }

    fn find_oldest_version(&self) -> Option<u64> {
        self.ongoing_versions.keys().next().copied()
    }

    fn detect_conflict(&self, snapshot_version: u64, read_set: &ReadSet) -> bool {
        self.history
            .iter()
            .rev()
            .take_while(|committed| committed.version > snapshot_version)
            .any(|committed| read_set.overlaps(&committed.written_keys))
    }

    fn trim_history(&mut self) {
        match self.find_oldest_version() {
            Some(oldest_version) => self
                .history
                .retain(|committed| committed.version > oldest_version),
            None => self.history.clear(),
        }
    }

    fn write_changes(&mut self, before: Meta) -> io::Result<()> {
        if self.failed {
            write_meta(self.pager.file(), before)?;
            self.failed = false;
        }

        if let Err(error) = self.write_pages_and_meta() {
            self.failed = true;
            return Err(error);
        }

        self.free.set_max_seq();
        Ok(())
    }

    fn write_pages_and_meta(&mut self) -> io::Result<()> {
        self.pager.write()?;
        self.pager.file().sync_all()?;
        write_meta(self.pager.file(), self.capture_meta())?;

        self.allocated.clear();
        Ok(())
    }

    fn revert(&mut self, before: Meta) {
        self.pager.discard(before.flushed);
        self.tree = BTree::open(before.root);
        self.free = before.free;
        self.version = before.version;
        self.allocated.clear();
    }

    fn apply_pending_writes(
        &mut self,
        pending_writes: &BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    ) -> Result<()> {
        let KvState {
            pager,
            free,
            tree,
            allocated,
            ..
        } = self;

        for (key, pending_val) in pending_writes {
            let mut pager = RecyclePager::new(pager, free, allocated);

            match pending_val {
                Some(val) => {
                    tree.insert(&mut pager, key, val, UpdateMode::Upsert)?;
                }
                None => {
                    tree.remove(&mut pager, key)?;
                }
            }
        }

        Ok(())
    }
}

impl KvTransaction<'_> {
    pub fn get(&self, key: &[u8]) -> Result<Option<&[u8]>> {
        self.reject_aborted()?;
        self.read_set.record(KeyRange::from_key(key));

        match self.pending_writes.get(key) {
            Some(pending_val) => Ok(pending_val.as_deref()),
            None => self.snapshot_root.get(&self.snapshot_pages, key),
        }
    }

    pub fn seek(&self, key: &[u8], comparison: Comparison) -> Result<RecordingCursor<'_>> {
        self.reject_aborted()?;

        let cursor = CombinedCursor::seek(
            &self.snapshot_root,
            &self.snapshot_pages,
            &self.pending_writes,
            key,
            comparison,
        )?;

        Ok(RecordingCursor::new(
            cursor,
            &self.read_set,
            key,
            comparison,
        ))
    }

    pub fn insert(&mut self, key: &[u8], val: &[u8], mode: UpdateMode) -> Result<InsertOutcome> {
        self.reject_aborted()?;

        let outcome = self.add_pending_insert(key, val, mode);

        if outcome.is_err() {
            self.state = TransactionState::Aborted;
        }

        outcome
    }

    pub fn remove(&mut self, key: &[u8]) -> Result<RemoveOutcome> {
        self.reject_aborted()?;

        let outcome = self.add_pending_remove(key);

        if outcome.is_err() {
            self.state = TransactionState::Aborted;
        }

        outcome
    }

    pub fn commit(mut self) -> Result<()> {
        self.reject_aborted()?;

        if self.pending_writes.is_empty() {
            return Ok(());
        }

        let mut state = self.kv.lock_state();

        if state.detect_conflict(self.snapshot_version, &self.read_set) {
            return Err(Error::Conflict);
        }

        let before = state.capture_meta();
        let oldest_version = state.find_oldest_version().unwrap_or(state.version);
        let commit_version = state.version + 1;

        state.free.set_max_reusable_version(oldest_version);
        state.free.set_commit_version(commit_version);

        if let Err(error) = state.apply_pending_writes(&self.pending_writes) {
            state.revert(before);
            return Err(error);
        }

        state.version = commit_version;

        if let Err(error) = state.write_changes(before) {
            state.revert(before);
            return Err(error.into());
        }

        state.history.push(CommittedTransaction {
            version: commit_version,
            written_keys: std::mem::take(&mut self.pending_writes)
                .into_keys()
                .collect(),
        });
        Ok(())
    }

    pub fn abort(self) {
        drop(self);
    }

    fn add_pending_insert(
        &mut self,
        key: &[u8],
        val: &[u8],
        mode: UpdateMode,
    ) -> Result<InsertOutcome> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        if !val_is_valid(val) {
            return Err(Error::ValInvalid);
        }

        let outcome = match (self.get(key)?, mode) {
            (Some(_), UpdateMode::InsertOnly) | (None, UpdateMode::UpdateOnly) => {
                return Ok(InsertOutcome::Skipped);
            }
            (Some(old_val), _) => InsertOutcome::Updated(old_val.to_vec()),
            (None, _) => InsertOutcome::Inserted,
        };

        self.pending_writes.insert(key.to_vec(), Some(val.to_vec()));
        Ok(outcome)
    }

    fn add_pending_remove(&mut self, key: &[u8]) -> Result<RemoveOutcome> {
        let Some(old_val) = self.get(key)?.map(<[u8]>::to_vec) else {
            return Ok(RemoveOutcome::Skipped);
        };

        self.pending_writes.insert(key.to_vec(), None);
        Ok(RemoveOutcome::Removed(old_val))
    }

    fn reject_aborted(&self) -> Result<()> {
        if self.state == TransactionState::Aborted {
            return Err(Error::TransactionAborted);
        }

        Ok(())
    }
}

impl Drop for KvTransaction<'_> {
    fn drop(&mut self) {
        let mut state = self.kv.lock_state();

        state.remove_ongoing_version(self.snapshot_version);
        state.trim_history();
    }
}

fn open_file_synced(path: &Path) -> io::Result<File> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };

    let dir_file = File::open(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644)
        .open(path)?;

    dir_file.sync_all()?;
    Ok(file)
}

fn read_meta(file: &File, file_size: u64) -> Result<Meta> {
    let mut page = [0; META_SIZE];

    if file.read_at(&mut page, 0)? != META_SIZE {
        return Err(Error::BadFile);
    }

    Meta::decode(&page, file_size)
}

fn write_meta(file: &File, meta_to_write: Meta) -> io::Result<()> {
    file.write_all_at(&meta_to_write.encode(), 0)?;
    file.sync_all()
}

impl Meta {
    fn decode(page: &[u8; META_SIZE], file_size: u64) -> Result<Meta> {
        let (words, _) = page.as_chunks::<8>();
        let fields: [u64; META_SIZE / 8] =
            std::array::from_fn(|position| u64::from_le_bytes(words[position]));
        let [
            magic,
            format,
            root,
            flushed,
            head_page,
            head_seq,
            tail_page,
            tail_seq,
            version,
        ] = fields;

        let header_valid = magic == u64::from_le_bytes(*MAGIC) && format == FORMAT_VERSION;
        let fits_in_file = byte_size(flushed) <= file_size;

        if !header_valid || !fits_in_file {
            return Err(Error::BadFile);
        }

        let root = PageId::from_disk(root, flushed).ok_or(Error::BadFile)?;
        let free = FreeList::from_disk([head_page, head_seq, tail_page, tail_seq], flushed)
            .ok_or(Error::BadFile)?;

        Ok(Meta {
            root,
            flushed,
            free,
            version,
        })
    }

    fn encode(&self) -> [u8; META_SIZE] {
        let [head_page, head_seq, tail_page, tail_seq] = self.free.to_disk();
        let fields = [
            u64::from_le_bytes(*MAGIC),
            FORMAT_VERSION,
            self.root.raw(),
            self.flushed,
            head_page,
            head_seq,
            tail_page,
            tail_seq,
            self.version,
        ];
        let mut page = [0; META_SIZE];

        for (slot, field) in page.as_chunks_mut::<8>().0.iter_mut().zip(fields) {
            *slot = field.to_le_bytes();
        }

        page
    }
}

#[cfg(test)]
mod tests {
    use std::os::fd::{AsRawFd, RawFd};

    use super::*;
    use crate::node::{MAX_VAL_SIZE, PAGE_SIZE};
    use crate::test_helpers::{assert_tree_empty, temp_path};

    const MANY: usize = 2000;
    const REWRITE_KEYS: usize = 500;
    const ROUNDS: usize = 4;
    const THREADS: usize = 4;
    const KEYS_PER_THREAD: usize = 50;

    #[test]
    fn abort_should_discard_inserts() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        tx.abort();

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn abort_should_leave_tree_unchanged() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let before = kv.lock_state().capture_meta().encode();
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        tx.remove(b"a").unwrap();

        tx.abort();

        assert_eq!(kv.lock_state().capture_meta().encode(), before);
    }

    #[test]
    fn abort_should_keep_committed_values() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        tx.abort();

        assert_kv_get(&kv, "a", "1");
    }

    #[test]
    fn begin_should_track_transaction_version() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");

        let tx = kv.begin();

        assert_eq!(tx.kv.lock_state().find_oldest_version(), Some(1));
    }

    #[test]
    fn commit_should_fail_after_failed_operation() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        tx.insert(b"", b"2", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(tx.commit(), Err(Error::TransactionAborted)));

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn commit_should_keep_state_when_free_list_is_corrupt() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"a", b"2");

        let [head_page, head_seq, ..] = kv.lock_state().free.to_disk();
        drop(kv);
        zero_free_list_item(&path, PageId::new(head_page), head_seq);

        let kv = Kv::open(&path).unwrap();
        let before = kv.lock_state().capture_meta().encode();
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();

        let committed = tx.commit();

        assert!(matches!(committed, Err(Error::Corrupt)));
        assert_eq!(kv.lock_state().capture_meta().encode(), before);
    }

    #[test]
    fn commit_should_keep_version_when_nothing_changes() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::InsertOnly).unwrap();

        tx.commit().unwrap();

        assert_eq!(kv.lock_state().version, 1);
    }

    #[test]
    fn commit_should_skip_write_when_nothing_changes() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();

        let outcome = tx.insert(b"a", b"2", UpdateMode::InsertOnly).unwrap();
        let committed = tx.commit();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert!(committed.is_ok());

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_keep_old_value_on_failure() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert!(matches!(tx.commit(), Err(Error::Io(_))));

        assert_kv_get(&kv, "a", "1");

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_keep_version_on_failure() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert!(matches!(tx.commit(), Err(Error::Io(_))));

        assert_eq!(kv.lock_state().version, 1);

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_restore_free_list_on_failure() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        rewrite_keys(&kv, 0);
        rewrite_keys(&kv, 1);
        let before = kv.lock_state().free;
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"key00000", b"new", UpdateMode::Upsert).unwrap();

        assert!(matches!(tx.commit(), Err(Error::Io(_))));

        assert_eq!(kv.lock_state().free, before);

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_not_persist_failed_value() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        assert!(matches!(tx.commit(), Err(Error::Io(_))));
        unvassourate_writes(&kv, saved_fd);
        commit_insert(&kv, b"c", b"3");
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_kv_get(&kv, "a", "1");
        assert_eq!(kv.begin().get(b"b").unwrap(), None);
        assert_kv_get(&kv, "c", "3");
    }

    #[test]
    fn commit_should_work_after_failure_clears() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();
        assert!(matches!(tx.commit(), Err(Error::Io(_))));
        unvassourate_writes(&kv, saved_fd);

        commit_insert(&kv, b"a", b"2");

        assert_kv_get(&kv, "a", "2");
    }

    #[test]
    fn commit_should_write_meta_page() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut meta = [0; META_SIZE];

        commit_insert(&kv, b"a", b"1");

        kv.lock_state()
            .pager
            .file()
            .read_exact_at(&mut meta, 0)
            .unwrap();
        let fields: Vec<u64> = meta
            .as_chunks()
            .0
            .iter()
            .map(|&field| u64::from_le_bytes(field))
            .collect();

        assert_eq!(&meta[..8], b"SandroDB");
        assert_eq!(fields[1], FORMAT_VERSION);
        assert_eq!(fields[2], kv.lock_state().tree.root().raw());
        assert_eq!(fields[3], kv.lock_state().pager.flushed());

        for (position, field) in kv.lock_state().free.to_disk().into_iter().enumerate() {
            assert_eq!(fields[4 + position], field);
        }

        assert_eq!(fields[8], kv.lock_state().version);
    }

    #[test]
    fn commit_should_copy_each_page_once_per_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let flushed_before = kv.lock_state().pager.flushed();
        let mut tx = kv.begin();

        for key_number in 0..100 {
            tx.insert(
                format!("key{key_number:03}").as_bytes(),
                b"1",
                UpdateMode::Upsert,
            )
            .unwrap();
        }

        tx.commit().unwrap();

        assert_eq!(kv.lock_state().pager.flushed() - flushed_before, 1);
    }

    #[test]
    fn commit_should_increment_version() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();

        commit_insert(&kv, b"a", b"1");

        assert_eq!(kv.lock_state().version, 1);
    }

    #[test]
    fn commit_should_persist_version() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"b", b"2");
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_eq!(kv.lock_state().version, 2);
    }

    #[test]
    fn commit_should_apply_writes_of_concurrent_transactions() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut first_tx = kv.begin();
        let mut second_tx = kv.begin();
        first_tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        second_tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();

        first_tx.commit().unwrap();
        second_tx.commit().unwrap();

        assert_kv_get(&kv, "a", "1");
        assert_kv_get(&kv, "b", "2");
    }

    #[test]
    fn commit_should_apply_writes_from_threads() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();

        std::thread::scope(|scope| {
            for thread_number in 0..THREADS {
                let kv = &kv;

                scope.spawn(move || {
                    for key_number in 0..KEYS_PER_THREAD {
                        let key = format!("t{thread_number}-k{key_number:03}");

                        commit_insert(kv, key.as_bytes(), b"1");
                    }
                });
            }
        });

        for thread_number in 0..THREADS {
            for key_number in 0..KEYS_PER_THREAD {
                assert_kv_get(&kv, &format!("t{thread_number}-k{key_number:03}"), "1");
            }
        }
    }

    #[test]
    fn commit_should_skip_conflict_check_when_nothing_changes() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let tx = kv.begin();
        tx.get(b"a").unwrap();

        commit_insert(&kv, b"a", b"2");

        tx.commit().unwrap();
    }

    #[test]
    fn commit_should_succeed_when_read_key_changed_before_begin() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let _older_tx = kv.begin();
        commit_insert(&kv, b"a", b"2");
        let mut tx = kv.begin();
        tx.get(b"a").unwrap();
        tx.insert(b"total", b"1", UpdateMode::Upsert).unwrap();

        tx.commit().unwrap();
    }

    #[test]
    fn commit_should_succeed_when_concurrent_commit_changes_unread_key() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        tx.get(b"a").unwrap();
        tx.insert(b"total", b"1", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"c", b"2");

        tx.commit().unwrap();
    }

    #[test]
    fn commit_should_fail_when_concurrent_commit_changes_read_key() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        tx.get(b"a").unwrap();
        tx.insert(b"total", b"1", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"a", b"2");

        assert!(matches!(tx.commit(), Err(Error::Conflict)));
        assert_kv_get(&kv, "a", "2");
        assert_eq!(kv.begin().get(b"total").unwrap(), None);
    }

    #[test]
    fn commit_should_fail_on_write_skew() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut first_tx = kv.begin();
        let mut second_tx = kv.begin();
        first_tx.get(b"a").unwrap();
        first_tx.get(b"c").unwrap();
        second_tx.get(b"a").unwrap();
        second_tx.get(b"c").unwrap();
        first_tx.insert(b"a", b"0", UpdateMode::Upsert).unwrap();
        second_tx.insert(b"c", b"0", UpdateMode::Upsert).unwrap();

        first_tx.commit().unwrap();

        assert!(matches!(second_tx.commit(), Err(Error::Conflict)));
    }

    #[test]
    fn commit_should_succeed_when_concurrent_commit_inserts_past_last_scanned_key() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        let cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();
        assert_eq!(collect_keys(cursor.take(2)), ["a", "c"]);
        tx.insert(b"total", b"2", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"d", b"2");

        tx.commit().unwrap();
    }

    #[test]
    fn commit_should_fail_when_concurrent_commit_inserts_inside_scanned_range() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        let cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();
        assert_eq!(collect_keys(cursor.take(2)), ["a", "c"]);
        tx.insert(b"total", b"2", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"b", b"2");

        assert!(matches!(tx.commit(), Err(Error::Conflict)));
    }

    #[test]
    fn commit_should_fail_when_concurrent_commit_inserts_inside_descending_scan() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        let cursor = tx.seek(b"c", Comparison::LessEqual).unwrap();
        assert_eq!(collect_keys(cursor.take(2)), ["c", "a"]);
        tx.insert(b"total", b"2", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"b", b"2");

        assert!(matches!(tx.commit(), Err(Error::Conflict)));
    }

    #[test]
    fn commit_should_fail_when_concurrent_commit_inserts_after_scan_reached_end() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        let cursor = tx.seek(b"x", Comparison::GreaterEqual).unwrap();
        assert!(collect_keys(cursor).is_empty());
        tx.insert(b"total", b"0", UpdateMode::Upsert).unwrap();

        commit_insert(&kv, b"z", b"2");

        assert!(matches!(tx.commit(), Err(Error::Conflict)));
    }

    #[test]
    fn commit_should_persist_inserted_values() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        tx.commit().unwrap();
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_kv_get(&kv, "a", "1");
        assert_kv_get(&kv, "b", "2");
    }

    #[test]
    fn commit_should_persist_many_keys() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        for key_number in 0..MANY {
            tx.insert(
                format!("key{key_number:05}").as_bytes(),
                format!("val{key_number:05}").as_bytes(),
                UpdateMode::Upsert,
            )
            .unwrap();
        }

        tx.commit().unwrap();
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        for key_number in 0..MANY {
            assert_kv_get(
                &kv,
                &format!("key{key_number:05}"),
                &format!("val{key_number:05}"),
            );
        }
    }

    #[test]
    fn commit_should_skip_removal_of_key_inserted_in_same_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        tx.remove(b"a").unwrap();

        tx.commit().unwrap();

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn commit_should_persist_removal() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"b", b"2");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();
        tx.commit().unwrap();
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
        assert_kv_get(&kv, "b", "2");
    }

    #[test]
    fn commit_should_leave_empty_database_when_all_keys_removed() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();
        tx.commit().unwrap();
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        let state = kv.lock_state();

        assert_tree_empty(&state.tree, &state.pager);
    }

    #[test]
    fn commit_should_reuse_pages() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        rewrite_keys(&kv, 0);
        rewrite_keys(&kv, 1);
        let size = read_file_size(&kv);

        for round in 2..ROUNDS {
            rewrite_keys(&kv, round);
        }

        assert_eq!(read_file_size(&kv), size);
    }

    #[test]
    fn commit_should_persist_reused_pages() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();

        for round in 0..ROUNDS {
            rewrite_keys(&kv, round);
        }

        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_keys_from_round(&kv, ROUNDS - 1);
    }

    #[test]
    fn commit_should_keep_pages_of_older_snapshot() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        rewrite_keys(&kv, 0);
        rewrite_keys(&kv, 1);
        let size = read_file_size(&kv);

        let mut state = kv.lock_state();
        let version = state.version;
        state.add_ongoing_version(version);
        drop(state);
        rewrite_keys(&kv, 2);

        assert!(read_file_size(&kv) > size);
    }

    #[test]
    fn commit_should_reuse_pages_after_reopen() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        rewrite_keys(&kv, 0);
        rewrite_keys(&kv, 1);
        drop(kv);
        let kv = Kv::open(&path).unwrap();
        let size = read_file_size(&kv);

        for round in 2..ROUNDS {
            rewrite_keys(&kv, round);
        }

        assert_eq!(read_file_size(&kv), size);
    }

    #[test]
    fn drop_should_discard_inserts() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        drop(tx);

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn drop_should_clear_history_when_no_transaction_runs() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();

        commit_insert(&kv, b"a", b"1");

        assert!(kv.lock_state().history.is_empty());
    }

    #[test]
    fn drop_should_keep_history_needed_by_running_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let _running_tx = kv.begin();

        commit_insert(&kv, b"a", b"1");

        assert_eq!(kv.lock_state().history.len(), 1);
    }

    #[test]
    fn drop_should_forget_transaction_version() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let tx = kv.begin();

        drop(tx);

        assert_eq!(kv.lock_state().find_oldest_version(), None);
    }

    #[test]
    fn get_should_fail_on_corrupt_page() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let root = kv.lock_state().tree.root();
        drop(kv);
        corrupt_page(&path, root);

        let kv = Kv::open(&path).unwrap();

        assert!(matches!(kv.begin().get(b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_fail_after_failed_operation() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"", b"1", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(tx.get(b"a"), Err(Error::TransactionAborted)));
    }

    #[test]
    fn get_should_hide_key_removed_in_same_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();

        tx.remove(b"a").unwrap();

        assert_eq!(tx.get(b"a").unwrap(), None);
    }

    #[test]
    fn get_should_hide_value_committed_after_begin() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let tx = kv.begin();

        commit_insert(&kv, b"a", b"1");

        assert_eq!(tx.get(b"a").unwrap(), None);
    }

    #[test]
    fn get_should_read_snapshot_after_later_commits_free_its_pages() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        rewrite_keys(&kv, 0);
        let tx = kv.begin();

        for round in 1..ROUNDS {
            rewrite_keys(&kv, round);
        }

        for key_number in 0..REWRITE_KEYS {
            let key = format!("key{key_number:05}");
            let val = format!("r0-{key_number:05}");

            assert_eq!(tx.get(key.as_bytes()).unwrap(), Some(val.as_bytes()));
        }
    }

    #[test]
    fn get_should_return_value_inserted_in_same_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        assert_eq!(tx.get(b"a").unwrap(), Some(&b"1"[..]));
    }

    #[test]
    fn seek_should_hide_key_committed_after_begin() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let tx = kv.begin();

        commit_insert(&kv, b"b", b"2");

        let cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();
        assert_eq!(collect_keys(cursor), ["a"]);
    }

    #[test]
    fn seek_should_find_next_key_after_reopen() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"c", b"3");
        drop(kv);
        let kv = Kv::open(&path).unwrap();
        let tx = kv.begin();

        let mut cursor = tx.seek(b"b", Comparison::GreaterEqual).unwrap();

        assert_eq!(
            cursor.next().transpose().unwrap(),
            Some((&b"c"[..], &b"3"[..]))
        );
    }

    #[test]
    fn seek_should_find_nothing_past_last_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();

        let mut cursor = tx.seek(b"b", Comparison::Greater).unwrap();

        assert_eq!(cursor.next().transpose().unwrap(), None);
    }

    #[test]
    fn seek_should_find_pending_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"c", b"3");
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();

        let mut cursor = tx.seek(b"a", Comparison::Greater).unwrap();

        assert_eq!(
            cursor.next().transpose().unwrap(),
            Some((&b"b"[..], &b"2"[..]))
        );
    }

    #[test]
    fn seek_should_skip_removed_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"b", b"2");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();

        let mut cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();

        assert_eq!(
            cursor.next().transpose().unwrap(),
            Some((&b"b"[..], &b"2"[..]))
        );
    }

    #[test]
    fn seek_should_return_pending_value_over_snapshot_value() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        let mut cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();

        assert_eq!(
            cursor.next().transpose().unwrap(),
            Some((&b"a"[..], &b"2"[..]))
        );
    }

    #[test]
    fn next_should_merge_pending_writes_ascending() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        write_pending_keys(&mut tx);

        let cursor = tx.seek(b"a", Comparison::GreaterEqual).unwrap();

        assert_eq!(collect_keys(cursor), ["a", "b", "d", "e"]);
    }

    #[test]
    fn next_should_merge_pending_writes_descending() {
        let path = temp_path();
        let kv = open_kv_with_committed_keys(&path);
        let mut tx = kv.begin();
        write_pending_keys(&mut tx);

        let cursor = tx.seek(b"e", Comparison::LessEqual).unwrap();

        assert_eq!(collect_keys(cursor), ["e", "d", "b", "a"]);
    }

    #[test]
    fn insert_should_skip_existing_key_in_insert_only_mode() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();

        let outcome = tx.insert(b"a", b"2", UpdateMode::InsertOnly).unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(tx.get(b"a").unwrap(), Some(&b"1"[..]));
    }

    #[test]
    fn insert_should_skip_missing_key_in_update_only_mode() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        let outcome = tx.insert(b"a", b"1", UpdateMode::UpdateOnly).unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(tx.get(b"a").unwrap(), None);
    }

    #[test]
    fn insert_should_reject_invalid_val() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        assert!(matches!(
            tx.insert(b"a", &[0; MAX_VAL_SIZE + 1], UpdateMode::Upsert),
            Err(Error::ValInvalid)
        ));
    }

    #[test]
    fn insert_should_return_old_value_from_snapshot() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();

        let outcome = tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert_eq!(outcome, InsertOutcome::Updated(b"1".to_vec()));
    }

    #[test]
    fn insert_should_return_old_value_from_pending_writes() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        let outcome = tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert_eq!(outcome, InsertOutcome::Updated(b"1".to_vec()));
    }

    #[test]
    fn insert_should_reject_invalid_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        assert!(matches!(
            tx.insert(b"", b"1", UpdateMode::Upsert),
            Err(Error::KeyInvalid)
        ));
    }

    #[test]
    fn insert_should_fail_after_failed_operation() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"", b"1", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(
            tx.insert(b"a", b"1", UpdateMode::Upsert),
            Err(Error::TransactionAborted)
        ));
    }

    #[test]
    fn open_should_fail_in_missing_directory() {
        assert!(matches!(
            Kv::open("/tmp/sandrodb-missing-dir/db"),
            Err(Error::Io(_))
        ));
    }

    #[test]
    fn open_should_reject_wrong_magic() {
        let path = temp_path();

        write_meta_page(&path, b"NotADB!!", 1, 2);

        assert!(matches!(Kv::open(&path), Err(Error::BadFile)));
    }

    #[test]
    fn open_should_reject_truncated_file() {
        let path = temp_path();

        write_meta_page(&path, MAGIC, 1, 100);

        assert!(matches!(Kv::open(&path), Err(Error::BadFile)));
    }

    #[test]
    fn open_should_create_empty_database() {
        let path = temp_path();

        let kv = Kv::open(&path).unwrap();

        let state = kv.lock_state();

        assert_tree_empty(&state.tree, &state.pager);
    }

    #[test]
    fn remove_should_skip_missing_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();

        let outcome = tx.remove(b"z").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_eq!(tx.get(b"a").unwrap(), Some(&b"1"[..]));
    }

    #[test]
    fn remove_should_skip_key_removed_in_same_transaction() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();

        let outcome = tx.remove(b"a").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
    }

    #[test]
    fn remove_should_return_old_value() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        commit_insert(&kv, b"a", b"1");
        let mut tx = kv.begin();

        let outcome = tx.remove(b"a").unwrap();

        assert_eq!(outcome, RemoveOutcome::Removed(b"1".to_vec()));
    }

    #[test]
    fn remove_should_reject_invalid_key() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        assert!(matches!(tx.remove(b""), Err(Error::KeyInvalid)));
    }

    #[test]
    fn remove_should_fail_after_failed_operation() {
        let path = temp_path();
        let kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.remove(b"").unwrap_err();

        assert!(matches!(tx.remove(b"a"), Err(Error::TransactionAborted)));
    }

    fn write_meta_page(path: &Path, magic: &[u8; 8], root: u64, flushed: u64) {
        let mut meta_page = [0; PAGE_SIZE];
        let fields = [u64::from_le_bytes(*magic), FORMAT_VERSION, root, flushed];
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .unwrap();

        for (slot, field) in meta_page.as_chunks_mut().0.iter_mut().zip(fields) {
            *slot = field.to_le_bytes();
        }

        file.write_all_at(&meta_page, 0).unwrap();
    }

    fn corrupt_page(path: &Path, id: PageId) {
        let file = OpenOptions::new().write(true).open(path).unwrap();

        file.write_all_at(&[0xFF, 0xFF], id.offset()).unwrap();
    }

    fn zero_free_list_item(path: &Path, list_page: PageId, seq: u64) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        let slot = seq % crate::free_list::CAPACITY;

        file.write_all_at(&[0; 8], list_page.offset() + 8 + 16 * slot)
            .unwrap();
    }

    fn commit_insert(kv: &Kv, key: &[u8], val: &[u8]) {
        let mut tx = kv.begin();

        tx.insert(key, val, UpdateMode::Upsert).unwrap();
        tx.commit().unwrap();
    }

    fn open_kv_with_committed_keys(path: &Path) -> Kv {
        let kv = Kv::open(path).unwrap();

        commit_insert(&kv, b"a", b"1");
        commit_insert(&kv, b"c", b"3");
        commit_insert(&kv, b"e", b"5");
        kv
    }

    fn write_pending_keys(tx: &mut KvTransaction) {
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        tx.remove(b"c").unwrap();
        tx.insert(b"d", b"4", UpdateMode::Upsert).unwrap();
    }

    fn collect_keys<'a>(cursor: impl Iterator<Item = Result<(&'a [u8], &'a [u8])>>) -> Vec<String> {
        cursor
            .map(|entry| String::from_utf8(entry.unwrap().0.to_vec()).unwrap())
            .collect()
    }

    fn assert_kv_get(kv: &Kv, key: &str, val: &str) {
        assert_eq!(
            kv.begin().get(key.as_bytes()).unwrap(),
            Some(val.as_bytes())
        );
    }

    fn vassourate_writes(kv: &Kv, path: &Path) -> RawFd {
        let fd = kv.lock_state().pager.file().as_raw_fd();
        let read_only = File::open(path).unwrap();

        // SAFETY: dup and dup2 only touch descriptors this test owns.
        unsafe {
            let saved_fd = libc::dup(fd);

            assert!(saved_fd >= 0);
            assert_eq!(libc::dup2(read_only.as_raw_fd(), fd), fd);
            saved_fd
        }
    }

    fn unvassourate_writes(kv: &Kv, saved_fd: RawFd) {
        let fd = kv.lock_state().pager.file().as_raw_fd();

        // SAFETY: saved_fd came from vassourate_writes and is closed only here.
        unsafe {
            assert_eq!(libc::dup2(saved_fd, fd), fd);
            libc::close(saved_fd);
        }
    }

    fn rewrite_keys(kv: &Kv, round: usize) {
        for key_number in 0..REWRITE_KEYS {
            commit_insert(
                kv,
                format!("key{key_number:05}").as_bytes(),
                format!("r{round}-{key_number:05}").as_bytes(),
            );
        }
    }

    fn assert_keys_from_round(kv: &Kv, round: usize) {
        for key_number in 0..REWRITE_KEYS {
            assert_kv_get(
                kv,
                &format!("key{key_number:05}"),
                &format!("r{round}-{key_number:05}"),
            );
        }
    }

    fn read_file_size(kv: &Kv) -> u64 {
        kv.lock_state().pager.file().metadata().unwrap().len()
    }
}
