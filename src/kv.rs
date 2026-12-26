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
    failed: bool,
}

#[derive(Clone, Copy)]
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

        let (free, tree) = match meta_on_disk {
            None => {
                let mut free = FreeList::create(&mut pager)?;
                let tree = BTree::create(&mut RecyclePager::new(&mut pager, &mut free))?;

                (free, tree)
            }
            Some(meta) => (meta.free, BTree::open(meta.root)),
        };

        Ok(Kv {
            pager,
            free,
            tree,
            failed: false,
        })
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<&[u8]>> {
        self.tree.get(&self.pager, key)
    }

    pub fn seek(&self, key: &[u8], comparison: Comparison) -> Result<BTreeCursor<'_, FilePager>> {
        self.tree.seek(&self.pager, key, comparison)
    }

    pub fn insert(&mut self, key: &[u8], val: &[u8], mode: UpdateMode) -> Result<InsertOutcome> {
        let before = self.capture_meta();
        let outcome = self.tree.insert(
            &mut RecyclePager::new(&mut self.pager, &mut self.free),
            key,
            val,
            mode,
        );

        self.commit_or_revert(before, outcome, |outcome| {
            *outcome != InsertOutcome::Skipped
        })
    }

    pub fn remove(&mut self, key: &[u8]) -> Result<RemoveOutcome> {
        let before = self.capture_meta();
        let outcome = self
            .tree
            .remove(&mut RecyclePager::new(&mut self.pager, &mut self.free), key);

        self.commit_or_revert(before, outcome, |outcome| {
            *outcome != RemoveOutcome::Skipped
        })
    }

    fn capture_meta(&self) -> Meta {
        Meta {
            root: self.tree.root(),
            flushed: self.pager.flushed(),
            free: self.free,
        }
    }

    fn commit_or_revert<Outcome>(
        &mut self,
        before: Meta,
        update: Result<Outcome>,
        is_changed: fn(&Outcome) -> bool,
    ) -> Result<Outcome> {
        let outcome = match update {
            Ok(outcome) => outcome,
            Err(error) => {
                self.revert(before);
                return Err(error);
            }
        };

        if !is_changed(&outcome) {
            return Ok(outcome);
        }

        if self.failed {
            if let Err(error) = write_meta(self.pager.file(), before) {
                self.revert(before);
                return Err(error.into());
            }

            self.failed = false;
        }

        if let Err(error) = self.commit() {
            self.revert(before);
            self.failed = true;
            return Err(error.into());
        }

        self.free.set_max_seq();
        Ok(outcome)
    }

    fn revert(&mut self, before: Meta) {
        self.pager.discard(before.flushed);
        self.tree = BTree::open(before.root);
        self.free = before.free;
    }

    fn commit(&mut self) -> io::Result<()> {
        self.pager.write()?;
        self.pager.file().sync_all()?;

        write_meta(self.pager.file(), self.capture_meta())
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
        let fields: [u64; META_SIZE / 8] = std::array::from_fn(|i| u64::from_le_bytes(words[i]));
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
    fn get_should_fail_on_corrupt_page() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        let root = db.tree.root();
        drop(db);
        corrupt_page(&path, root);

        let db = Kv::open(&path).unwrap();

        assert!(matches!(db.get(b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_return_set_value() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();

        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        assert_kv_get(&db, "a", "1");
    }

    #[test]
    fn seek_should_find_next_key_after_reopen() {
        let path = temp_path();
        let mut kv = Kv::open(&path).unwrap();
        kv.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        kv.insert(b"c", b"3", UpdateMode::Upsert).unwrap();
        drop(kv);
        let kv = Kv::open(&path).unwrap();

        let cursor = kv.seek(b"b", Comparison::GreaterEqual).unwrap();

        assert_eq!(cursor.current(), Some((&b"c"[..], &b"3"[..])));
    }

    #[test]
    fn insert_should_skip_commit_when_nothing_changes() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        let meta_before = db.capture_meta().encode();
        let size_before = read_file_size(&db);

        let outcome = db.insert(b"a", b"2", UpdateMode::InsertOnly).unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(db.capture_meta().encode(), meta_before);
        assert_eq!(read_file_size(&db), size_before);
        assert_kv_get(&db, "a", "1");
    }

    #[test]
    fn insert_should_keep_state_when_free_list_is_corrupt() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        db.insert(b"a", b"2", UpdateMode::Upsert).unwrap();
        let [head_page, head_seq, ..] = db.free.to_disk();
        drop(db);
        zero_free_list_item(&path, PageId::new(head_page), head_seq);
        let mut db = Kv::open(&path).unwrap();
        let before = db.capture_meta().encode();

        assert!(matches!(
            db.insert(b"b", b"2", UpdateMode::Upsert),
            Err(Error::Corrupt)
        ));

        assert_eq!(db.capture_meta().encode(), before);
    }

    #[test]
    fn insert_should_reject_invalid_key() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();

        assert!(matches!(
            db.insert(b"", b"1", UpdateMode::Upsert),
            Err(Error::KeyInvalid)
        ));
    }

    #[test]
    fn insert_should_persist_value() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        db.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_kv_get(&db, "a", "1");
        assert_kv_get(&db, "b", "2");
    }

    #[test]
    fn insert_should_persist_many_keys() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();

        for i in 0..MANY {
            db.insert(
                format!("key{i:05}").as_bytes(),
                format!("val{i:05}").as_bytes(),
                UpdateMode::Upsert,
            )
            .unwrap();
        }

        drop(db);

        let db = Kv::open(&path).unwrap();

        for i in 0..MANY {
            assert_kv_get(&db, &format!("key{i:05}"), &format!("val{i:05}"));
        }
    }

    #[test]
    fn insert_should_write_meta_page() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        let mut meta = [0; META_SIZE];

        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        db.pager.file().read_exact_at(&mut meta, 0).unwrap();
        let fields: Vec<u64> = meta
            .as_chunks()
            .0
            .iter()
            .map(|&field| u64::from_le_bytes(field))
            .collect();

        assert_eq!(&meta[..8], b"SandroDB");
        assert_eq!(fields[1], 2);
        assert_eq!(fields[2], db.tree.root().raw());
        assert_eq!(fields[3], db.pager.flushed());

        for (i, field) in db.free.to_disk().into_iter().enumerate() {
            assert_eq!(fields[4 + i], field);
        }
    }

    #[test]
    fn insert_should_keep_old_value_on_failure() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        let saved_fd = vassourate_writes(&db, &path);

        assert!(matches!(
            db.insert(b"a", b"2", UpdateMode::Upsert),
            Err(Error::Io(_))
        ));

        assert_kv_get(&db, "a", "1");

        unvassourate_writes(&db, saved_fd);
    }

    #[test]
    fn insert_should_not_persist_failed_value() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        let saved_fd = vassourate_writes(&db, &path);
        assert!(matches!(
            db.insert(b"b", b"2", UpdateMode::Upsert),
            Err(Error::Io(_))
        ));
        unvassourate_writes(&db, saved_fd);
        db.insert(b"c", b"3", UpdateMode::Upsert).unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_kv_get(&db, "a", "1");
        assert_eq!(db.get(b"b").unwrap(), None);
        assert_kv_get(&db, "c", "3");
    }

    #[test]
    fn insert_should_work_after_failure_clears() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        let saved_fd = vassourate_writes(&db, &path);
        assert!(matches!(
            db.insert(b"a", b"2", UpdateMode::Upsert),
            Err(Error::Io(_))
        ));
        unvassourate_writes(&db, saved_fd);

        db.insert(b"a", b"2", UpdateMode::Upsert).unwrap();

        assert_kv_get(&db, "a", "2");
    }

    #[test]
    fn insert_should_restore_free_list_on_failure() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        let before = db.free;
        let saved_fd = vassourate_writes(&db, &path);

        assert!(matches!(
            db.insert(b"key00000", b"new", UpdateMode::Upsert),
            Err(Error::Io(_))
        ));

        assert_eq!(db.free, before);

        unvassourate_writes(&db, saved_fd);
    }

    #[test]
    fn insert_should_reuse_pages() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        let size = read_file_size(&db);

        for round in 2..ROUNDS {
            rewrite_keys(&mut db, round);
        }

        assert_eq!(read_file_size(&db), size);
    }

    #[test]
    fn insert_should_persist_reused_pages() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();

        for round in 0..ROUNDS {
            rewrite_keys(&mut db, round);
        }

        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_keys_from_round(&db, ROUNDS - 1);
    }

    #[test]
    fn insert_should_reuse_pages_after_reopen() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        drop(db);
        let mut db = Kv::open(&path).unwrap();
        let size = read_file_size(&db);

        for round in 2..ROUNDS {
            rewrite_keys(&mut db, round);
        }

        assert_eq!(read_file_size(&db), size);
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

        let db = Kv::open(&path).unwrap();

        assert_tree_empty(&db.tree, &db.pager);
    }

    #[test]
    fn remove_should_skip_missing_key() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();

        let outcome = db.remove(b"z").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_kv_get(&db, "a", "1");
    }

    #[test]
    fn remove_should_reject_invalid_key() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();

        assert!(matches!(db.remove(b""), Err(Error::KeyInvalid)));
    }

    #[test]
    fn remove_should_persist_removal() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        db.insert(b"b", b"2", UpdateMode::Upsert).unwrap();
        db.remove(b"a").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_eq!(db.get(b"a").unwrap(), None);
        assert_kv_get(&db, "b", "2");
    }

    #[test]
    fn remove_should_leave_empty_database_when_all_keys_removed() {
        let path = temp_path();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1", UpdateMode::Upsert).unwrap();
        db.remove(b"a").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_tree_empty(&db.tree, &db.pager);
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

    fn assert_kv_get(db: &Kv, key: &str, val: &str) {
        assert_eq!(db.get(key.as_bytes()).unwrap(), Some(val.as_bytes()));
    }

    fn vassourate_writes(db: &Kv, path: &Path) -> RawFd {
        let fd = db.pager.file().as_raw_fd();
        let read_only = File::open(path).unwrap();

        // SAFETY: dup and dup2 only touch descriptors this test owns.
        unsafe {
            let saved_fd = libc::dup(fd);

            assert!(saved_fd >= 0);
            assert_eq!(libc::dup2(read_only.as_raw_fd(), fd), fd);
            saved_fd
        }
    }

    fn unvassourate_writes(db: &Kv, saved_fd: RawFd) {
        let fd = db.pager.file().as_raw_fd();

        // SAFETY: saved_fd came from vassourate_writes and is closed only here.
        unsafe {
            assert_eq!(libc::dup2(saved_fd, fd), fd);
            libc::close(saved_fd);
        }
    }

    fn rewrite_keys(db: &mut Kv, round: usize) {
        for i in 0..REWRITE_KEYS {
            db.insert(
                format!("key{i:05}").as_bytes(),
                format!("r{round}-{i:05}").as_bytes(),
                UpdateMode::Upsert,
            )
            .unwrap();
        }
    }

    fn assert_keys_from_round(db: &Kv, round: usize) {
        for i in 0..REWRITE_KEYS {
            assert_kv_get(db, &format!("key{i:05}"), &format!("r{round}-{i:05}"));
        }
    }

    fn read_file_size(db: &Kv) -> u64 {
        db.pager.file().metadata().unwrap().len()
    }
}
