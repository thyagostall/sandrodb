use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use crate::btree::{BTree, BTreeCursor, Comparison, InsertOutcome, RemoveOutcome, UpdateMode};
use crate::error::{Error, Result};
use crate::free_list::FreeList;
use crate::pager::file::FilePager;
use crate::pager::recycle::RecyclePager;
use crate::pager::{PageId, byte_size};

pub const MAGIC: &[u8; 8] = b"SandroDB";
pub const FORMAT_VERSION: u64 = 2;
pub const META_SIZE: usize = 64;

pub struct Kv {
    pager: FilePager,
    free: FreeList,
    tree: BTree,
    allocated: HashSet<PageId>,
    failed: bool,
}

pub struct KvTransaction<'a> {
    kv: &'a mut Kv,
    before: Meta,
    state: TransactionState,
}

#[derive(Clone, Copy, PartialEq)]
enum TransactionState {
    Open,
    Aborted,
    Committed,
}

#[derive(Clone, Copy, PartialEq)]
struct Meta {
    root: PageId,
    flushed: u64,
    free: FreeList,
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

        let mut kv = Kv {
            pager,
            free,
            tree,
            allocated,
            failed: false,
        };

        if meta_on_disk.is_none() {
            kv.write_pages_and_meta()?;
        }

        Ok(kv)
    }

    pub fn begin(&mut self) -> KvTransaction<'_> {
        KvTransaction {
            before: self.capture_meta(),
            kv: self,
            state: TransactionState::Open,
        }
    }

    fn capture_meta(&self) -> Meta {
        Meta {
            root: self.tree.root(),
            flushed: self.pager.flushed(),
            free: self.free,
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
        self.allocated.clear();
    }
}

impl KvTransaction<'_> {
    pub fn get(&self, key: &[u8]) -> Result<Option<&[u8]>> {
        self.reject_aborted()?;
        self.kv.tree.get(&self.kv.pager, key)
    }

    pub fn seek(&self, key: &[u8], comparison: Comparison) -> Result<BTreeCursor<'_, FilePager>> {
        self.reject_aborted()?;
        self.kv.tree.seek(&self.kv.pager, key, comparison)
    }

    pub fn insert(&mut self, key: &[u8], val: &[u8], mode: UpdateMode) -> Result<InsertOutcome> {
        self.reject_aborted()?;

        let outcome = self.kv.tree.insert(
            &mut RecyclePager::new(
                &mut self.kv.pager,
                &mut self.kv.free,
                &mut self.kv.allocated,
            ),
            key,
            val,
            mode,
        );

        if outcome.is_err() {
            self.state = TransactionState::Aborted;
        }

        outcome
    }

    pub fn remove(&mut self, key: &[u8]) -> Result<RemoveOutcome> {
        self.reject_aborted()?;

        let outcome = self.kv.tree.remove(
            &mut RecyclePager::new(
                &mut self.kv.pager,
                &mut self.kv.free,
                &mut self.kv.allocated,
            ),
            key,
        );

        if outcome.is_err() {
            self.state = TransactionState::Aborted;
        }

        outcome
    }

    pub fn commit(mut self) -> Result<()> {
        self.reject_aborted()?;

        if self.kv.capture_meta() != self.before {
            self.kv.write_changes(self.before)?;
        }

        self.state = TransactionState::Committed;
        Ok(())
    }

    pub fn abort(self) {
        drop(self);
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
        if self.state == TransactionState::Committed {
            return;
        }

        self.kv.revert(self.before);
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
        let [magic, version, root, flushed, free_list @ ..] = fields;

        let header_valid = magic == u64::from_le_bytes(*MAGIC) && version == FORMAT_VERSION;
        let fits_in_file = byte_size(flushed) <= file_size;

        if !header_valid || !fits_in_file {
            return Err(Error::BadFile);
        }

        let root = PageId::from_disk(root, flushed).ok_or(Error::BadFile)?;
        let free = FreeList::from_disk(free_list, flushed).ok_or(Error::BadFile)?;

        Ok(Meta {
            root,
            flushed,
            free,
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
    use crate::node::PAGE_SIZE;
    use crate::test_helpers::{assert_tree_empty, temp_path};

    const MANY: usize = 2000;
    const REWRITE_KEYS: usize = 500;
    const ROUNDS: usize = 4;

    #[test]
    fn abort_should_discard_inserts() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        tx.abort();

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn abort_should_keep_committed_values() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        tx.abort();

        assert_kv_get(&mut kv, "a", "1");
    }

    #[test]
    fn commit_should_fail_after_failed_operation() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        tx.insert(b"", b"2", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(tx.commit(), Err(Error::TransactionAborted)));

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn commit_should_skip_write_when_nothing_changes() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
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
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert!(matches!(tx.commit(), Err(Error::Io(_))));

        assert_kv_get(&mut kv, "a", "1");

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_restore_free_list_on_failure() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        rewrite_keys(&mut kv, 0);
        rewrite_keys(&mut kv, 1);
        let before = kv.free;
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"key00000", b"new", UpdateMode::Upsert).unwrap();

        assert!(matches!(tx.commit(), Err(Error::Io(_))));

        assert_eq!(kv.free, before);

        unvassourate_writes(&kv, saved_fd);
    }

    #[test]
    fn commit_should_not_persist_failed_value() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        assert!(matches!(tx.commit(), Err(Error::Io(_))));
        unvassourate_writes(&kv, saved_fd);
        commit_insert(&mut kv, b"c", b"3");
        drop(kv);

        let mut kv = Kv::open(&path).unwrap();

        assert_kv_get(&mut kv, "a", "1");
        assert_eq!(kv.begin().get(b"b").unwrap(), None);
        assert_kv_get(&mut kv, "c", "3");
    }

    #[test]
    fn commit_should_work_after_failure_clears() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let saved_fd = vassourate_writes(&kv, &path);
        let mut tx = kv.begin();
        tx.insert(b"a", b"2", UpdateMode::Upsert).unwrap();
        assert!(matches!(tx.commit(), Err(Error::Io(_))));
        unvassourate_writes(&kv, saved_fd);

        commit_insert(&mut kv, b"a", b"2");

        assert_kv_get(&mut kv, "a", "2");
    }

    #[test]
    fn commit_should_write_meta_page() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut meta = [0; META_SIZE];

        commit_insert(&mut kv, b"a", b"1");

        kv.pager.file().read_exact_at(&mut meta, 0).unwrap();
        let fields: Vec<u64> = meta
            .as_chunks()
            .0
            .iter()
            .map(|&field| u64::from_le_bytes(field))
            .collect();

        assert_eq!(&meta[..8], b"SandroDB");
        assert_eq!(fields[1], 2);
        assert_eq!(fields[2], kv.tree.root().raw());
        assert_eq!(fields[3], kv.pager.flushed());

        for (position, field) in kv.free.to_disk().into_iter().enumerate() {
            assert_eq!(fields[4 + position], field);
        }
    }

    #[test]
    fn commit_should_copy_each_page_once_per_transaction() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let flushed_before = kv.pager.flushed();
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

        assert_eq!(kv.pager.flushed() - flushed_before, 1);
    }

    #[test]
    fn commit_should_persist_inserted_values() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        tx.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        tx.commit().unwrap();
        drop(kv);

        let mut kv = Kv::open(&path).unwrap();

        assert_kv_get(&mut kv, "a", "1");
        assert_kv_get(&mut kv, "b", "2");
    }

    #[test]
    fn commit_should_persist_many_keys() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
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

        let mut kv = Kv::open(&path).unwrap();

        for key_number in 0..MANY {
            assert_kv_get(
                &mut kv,
                &format!("key{key_number:05}"),
                &format!("val{key_number:05}"),
            );
        }
    }

    #[test]
    fn commit_should_persist_removal() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        commit_insert(&mut kv, b"b", b"2");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();
        tx.commit().unwrap();
        drop(kv);

        let mut kv = Kv::open(&path).unwrap();

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
        assert_kv_get(&mut kv, "b", "2");
    }

    #[test]
    fn commit_should_leave_empty_database_when_all_keys_removed() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let mut tx = kv.begin();
        tx.remove(b"a").unwrap();
        tx.commit().unwrap();
        drop(kv);

        let kv = Kv::open(&path).unwrap();

        assert_tree_empty(&kv.tree, &kv.pager);
    }

    #[test]
    fn commit_should_reuse_pages() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        rewrite_keys(&mut kv, 0);
        rewrite_keys(&mut kv, 1);
        let size = read_file_size(&kv);

        for round in 2..ROUNDS {
            rewrite_keys(&mut kv, round);
        }

        assert_eq!(read_file_size(&kv), size);
    }

    #[test]
    fn commit_should_persist_reused_pages() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();

        for round in 0..ROUNDS {
            rewrite_keys(&mut kv, round);
        }

        drop(kv);

        let mut kv = Kv::open(&path).unwrap();

        assert_keys_from_round(&mut kv, ROUNDS - 1);
    }

    #[test]
    fn commit_should_reuse_pages_after_reopen() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        rewrite_keys(&mut kv, 0);
        rewrite_keys(&mut kv, 1);
        drop(kv);
        let mut kv = Kv::open(&path).unwrap();
        let size = read_file_size(&kv);

        for round in 2..ROUNDS {
            rewrite_keys(&mut kv, round);
        }

        assert_eq!(read_file_size(&kv), size);
    }

    #[test]
    fn drop_should_discard_inserts() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        drop(tx);

        assert_eq!(kv.begin().get(b"a").unwrap(), None);
    }

    #[test]
    fn get_should_fail_on_corrupt_page() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let root = kv.tree.root();
        drop(kv);
        corrupt_page(&path, root);

        let mut kv = Kv::open(&path).unwrap();

        assert!(matches!(kv.begin().get(b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_fail_after_failed_operation() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"", b"1", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(tx.get(b"a"), Err(Error::TransactionAborted)));
    }

    #[test]
    fn get_should_return_value_inserted_in_same_transaction() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        tx.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        assert_eq!(tx.get(b"a").unwrap(), Some(&b"1"[..]));
    }

    #[test]
    fn seek_should_find_next_key_after_reopen() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        commit_insert(&mut kv, b"c", b"3");
        drop(kv);
        let mut kv = Kv::open(&path).unwrap();
        let tx = kv.begin();

        let cursor = tx.seek(b"b", Comparison::GreaterEqual).unwrap();

        assert_eq!(cursor.current(), Some((&b"c"[..], &b"3"[..])));
    }

    #[test]
    fn insert_should_reject_invalid_key() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        assert!(matches!(
            tx.insert(b"", b"1", UpdateMode::Upsert),
            Err(Error::KeyInvalid)
        ));
    }

    #[test]
    fn insert_should_fail_after_failed_operation() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();
        tx.insert(b"", b"1", UpdateMode::Upsert).unwrap_err();

        assert!(matches!(
            tx.insert(b"a", b"1", UpdateMode::Upsert),
            Err(Error::TransactionAborted)
        ));
    }

    #[test]
    fn insert_should_keep_state_when_free_list_is_corrupt() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        commit_insert(&mut kv, b"a", b"2");
        let [head_page, head_seq, ..] = kv.free.to_disk();
        drop(kv);
        zero_free_list_item(&path, PageId::new(head_page), head_seq);
        let mut kv = Kv::open(&path).unwrap();
        let before = kv.capture_meta().encode();
        let mut tx = kv.begin();

        assert!(matches!(
            tx.insert(b"b", b"2", UpdateMode::Upsert),
            Err(Error::Corrupt)
        ));
        drop(tx);

        assert_eq!(kv.capture_meta().encode(), before);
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

        assert_tree_empty(&kv.tree, &kv.pager);
    }

    #[test]
    fn remove_should_skip_missing_key() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        commit_insert(&mut kv, b"a", b"1");
        let mut tx = kv.begin();

        let outcome = tx.remove(b"z").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_eq!(tx.get(b"a").unwrap(), Some(&b"1"[..]));
    }

    #[test]
    fn remove_should_reject_invalid_key() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        let mut tx = kv.begin();

        assert!(matches!(tx.remove(b""), Err(Error::KeyInvalid)));
    }

    #[test]
    fn remove_should_fail_after_failed_operation() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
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

        file.write_all_at(&[0; 8], list_page.offset() + 8 + 8 * slot)
            .unwrap();
    }

    fn commit_insert(kv: &mut Kv, key: &[u8], val: &[u8]) {
        let mut tx = kv.begin();

        tx.insert(key, val, UpdateMode::Upsert).unwrap();
        tx.commit().unwrap();
    }

    fn assert_kv_get(kv: &mut Kv, key: &str, val: &str) {
        assert_eq!(
            kv.begin().get(key.as_bytes()).unwrap(),
            Some(val.as_bytes())
        );
    }

    fn vassourate_writes(kv: &Kv, path: &Path) -> RawFd {
        let fd = kv.pager.file().as_raw_fd();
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
        let fd = kv.pager.file().as_raw_fd();

        // SAFETY: saved_fd came from vassourate_writes and is closed only here.
        unsafe {
            assert_eq!(libc::dup2(saved_fd, fd), fd);
            libc::close(saved_fd);
        }
    }

    fn rewrite_keys(kv: &mut Kv, round: usize) {
        for key_number in 0..REWRITE_KEYS {
            commit_insert(
                kv,
                format!("key{key_number:05}").as_bytes(),
                format!("r{round}-{key_number:05}").as_bytes(),
            );
        }
    }

    fn assert_keys_from_round(kv: &mut Kv, round: usize) {
        for key_number in 0..REWRITE_KEYS {
            assert_kv_get(
                kv,
                &format!("key{key_number:05}"),
                &format!("r{round}-{key_number:05}"),
            );
        }
    }

    fn read_file_size(kv: &Kv) -> u64 {
        kv.pager.file().metadata().unwrap().len()
    }
}
