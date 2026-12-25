use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use crate::btree::{self, BTree};
use crate::bytes::{get_u64, set_u64};
use crate::free_list::FreeList;
use crate::node::PAGE_SIZE;
use crate::pager::file::FilePager;
use crate::pager::recycle::RecyclePager;

pub const MAGIC: &[u8; 8] = b"SandroDB";
pub const FORMAT_VERSION: u64 = 2;
pub const META_SIZE: usize = 64;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Error {
    NotFound,
    KeyInvalid,
    ValInvalid,
    Io,
    BadFile,
}

pub struct Kv {
    file: File,
    pager: FilePager,
    free: FreeList,
    tree: BTree,
    failed: bool,
}

#[derive(Clone, Copy)]
struct Meta {
    root: u64,
    flushed: u64,
    head_page: u64,
    head_seq: u64,
    tail_page: u64,
    tail_seq: u64,
}

impl From<btree::Error> for Error {
    fn from(error: btree::Error) -> Error {
        match error {
            btree::Error::NotFound => Error::NotFound,
            btree::Error::KeyInvalid => Error::KeyInvalid,
            btree::Error::ValInvalid => Error::ValInvalid,
        }
    }
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Error {
        Error::Io
    }
}

impl Kv {
    pub fn open(path: impl AsRef<Path>) -> Result<Kv, Error> {
        let file = open_file_synced(path.as_ref())?;
        let file_size = file.metadata()?.len();
        let meta_on_disk = if file_size > 0 { Some(read_meta(&file, file_size)?) } else { None };

        let mut pager = FilePager::open(file.as_raw_fd(), meta_on_disk.map_or(1, |meta| meta.flushed))?;

        let (free, tree) = match meta_on_disk {
            None => {
                let mut free = FreeList::create(&mut pager);
                let tree = BTree::create(&mut RecyclePager::new(&mut pager, &mut free));

                (free, tree)
            }
            Some(meta) => {
                let free = FreeList {
                    head_page: meta.head_page,
                    head_seq: meta.head_seq,
                    tail_page: meta.tail_page,
                    tail_seq: meta.tail_seq,
                    max_seq: meta.tail_seq,
                };

                (free, BTree { root: meta.root })
            }
        };

        Ok(Kv { file, pager, free, tree, failed: false })
    }

    pub fn get(&self, key: &[u8]) -> Result<&[u8], Error> {
        Ok(self.tree.get(&self.pager, key)?)
    }

    pub fn insert(&mut self, key: &[u8], val: &[u8]) -> Result<(), Error> {
        let before = self.current_meta();

        self.tree.insert(&mut RecyclePager::new(&mut self.pager, &mut self.free), key, val)?;

        self.commit_or_revert(before)
    }

    pub fn remove(&mut self, key: &[u8]) -> Result<(), Error> {
        let before = self.current_meta();

        self.tree.remove(&mut RecyclePager::new(&mut self.pager, &mut self.free), key)?;

        self.commit_or_revert(before)
    }

    fn current_meta(&self) -> Meta {
        Meta {
            root: self.tree.root,
            flushed: self.pager.flushed,
            head_page: self.free.head_page,
            head_seq: self.free.head_seq,
            tail_page: self.free.tail_page,
            tail_seq: self.free.tail_seq,
        }
    }

    fn commit_or_revert(&mut self, before: Meta) -> Result<(), Error> {
        if self.failed {
            if write_meta(&self.file, before).is_err() {
                self.revert(before);
                return Err(Error::Io);
            }

            self.failed = false;
        }

        if self.commit().is_err() {
            self.revert(before);
            self.failed = true;
            return Err(Error::Io);
        }

        self.free.set_max_seq();
        Ok(())
    }

    fn revert(&mut self, before: Meta) {
        self.pager.discard(before.flushed);
        self.tree.root = before.root;
        self.free.head_page = before.head_page;
        self.free.head_seq = before.head_seq;
        self.free.tail_page = before.tail_page;
        self.free.tail_seq = before.tail_seq;
    }

    fn commit(&mut self) -> io::Result<()> {
        self.pager.write()?;
        self.file.sync_all()?;

        write_meta(&self.file, self.current_meta())
    }
}

fn open_file_synced(path: &Path) -> io::Result<File> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };

    let dir_file = File::open(dir)?;
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o644).open(path)?;

    dir_file.sync_all()?;
    Ok(file)
}

fn read_meta(file: &File, file_size: u64) -> Result<Meta, Error> {
    let mut page = [0; META_SIZE];
    let bytes_read = file.read_at(&mut page, 0)?;

    if bytes_read != META_SIZE || &page[..8] != MAGIC || get_u64(&page[8..]) != FORMAT_VERSION {
        return Err(Error::BadFile);
    }

    let meta_on_disk = Meta {
        root: get_u64(&page[16..]),
        flushed: get_u64(&page[24..]),
        head_page: get_u64(&page[32..]),
        head_seq: get_u64(&page[40..]),
        tail_page: get_u64(&page[48..]),
        tail_seq: get_u64(&page[56..]),
    };

    if !meta_is_valid(meta_on_disk, file_size) {
        return Err(Error::BadFile);
    }

    Ok(meta_on_disk)
}

fn meta_is_valid(meta_on_disk: Meta, file_size: u64) -> bool {
    let page_id_valid = |id: u64| id != 0 && id < meta_on_disk.flushed;

    let page_ids_valid = page_id_valid(meta_on_disk.root)
        && page_id_valid(meta_on_disk.head_page)
        && page_id_valid(meta_on_disk.tail_page);

    let seqs_valid = meta_on_disk.head_seq <= meta_on_disk.tail_seq;
    let fits_in_file = meta_on_disk.flushed <= file_size / PAGE_SIZE as u64;

    page_ids_valid && seqs_valid && fits_in_file
}

fn write_meta(file: &File, meta_to_write: Meta) -> io::Result<()> {
    file.write_all_at(&encode_meta(meta_to_write), 0)?;
    file.sync_all()
}

fn encode_meta(meta_to_write: Meta) -> [u8; META_SIZE] {
    let mut page = [0; META_SIZE];

    page[..8].copy_from_slice(MAGIC);
    set_u64(&mut page[8..], FORMAT_VERSION);
    set_u64(&mut page[16..], meta_to_write.root);
    set_u64(&mut page[24..], meta_to_write.flushed);
    set_u64(&mut page[32..], meta_to_write.head_page);
    set_u64(&mut page[40..], meta_to_write.head_seq);
    set_u64(&mut page[48..], meta_to_write.tail_page);
    set_u64(&mut page[56..], meta_to_write.tail_seq);

    page
}

#[cfg(test)]
mod tests {
    use std::os::fd::RawFd;

    use super::*;
    use crate::test_helpers::{TempPath, assert_tree_empty};

    const MANY: usize = 2000;
    const REWRITE_KEYS: usize = 500;
    const ROUNDS: usize = 4;

    #[test]
    fn get_should_return_set_value() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();

        db.insert(b"a", b"1").unwrap();

        assert_kv_get(&db, "a", "1");
    }

    #[test]
    fn insert_should_reject_invalid_key() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();

        assert_eq!(db.insert(b"", b"1"), Err(Error::KeyInvalid));
    }

    #[test]
    fn insert_should_persist_value() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        db.insert(b"b", b"2").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_kv_get(&db, "a", "1");
        assert_kv_get(&db, "b", "2");
    }

    #[test]
    fn insert_should_persist_many_keys() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();

        for i in 0..MANY {
            db.insert(format!("key{i:05}").as_bytes(), format!("val{i:05}").as_bytes()).unwrap();
        }

        drop(db);

        let db = Kv::open(&path).unwrap();

        for i in 0..MANY {
            assert_kv_get(&db, &format!("key{i:05}"), &format!("val{i:05}"));
        }
    }

    #[test]
    fn insert_should_write_meta_page() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        let mut meta = [0; META_SIZE];

        db.insert(b"a", b"1").unwrap();

        db.file.read_exact_at(&mut meta, 0).unwrap();
        assert_eq!(&meta[..8], b"SandroDB");
        assert_eq!(get_u64(&meta[8..]), 2);
        assert_eq!(get_u64(&meta[16..]), db.tree.root);
        assert_eq!(get_u64(&meta[24..]), db.pager.flushed);
        assert_eq!(get_u64(&meta[32..]), db.free.head_page);
        assert_eq!(get_u64(&meta[40..]), db.free.head_seq);
        assert_eq!(get_u64(&meta[48..]), db.free.tail_page);
        assert_eq!(get_u64(&meta[56..]), db.free.tail_seq);
    }

    #[test]
    fn insert_should_keep_old_value_on_failure() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        let saved_fd = vassourate_writes(&db, &path);

        assert_eq!(db.insert(b"a", b"2"), Err(Error::Io));

        assert_kv_get(&db, "a", "1");

        unvassourate_writes(&db, saved_fd);
    }

    #[test]
    fn insert_should_not_persist_failed_value() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        let saved_fd = vassourate_writes(&db, &path);
        assert_eq!(db.insert(b"b", b"2"), Err(Error::Io));
        unvassourate_writes(&db, saved_fd);
        db.insert(b"c", b"3").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_kv_get(&db, "a", "1");
        assert_eq!(db.get(b"b"), Err(Error::NotFound));
        assert_kv_get(&db, "c", "3");
    }

    #[test]
    fn insert_should_work_after_failure_clears() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        let saved_fd = vassourate_writes(&db, &path);
        assert_eq!(db.insert(b"a", b"2"), Err(Error::Io));
        unvassourate_writes(&db, saved_fd);

        db.insert(b"a", b"2").unwrap();

        assert_kv_get(&db, "a", "2");
    }

    #[test]
    fn insert_should_restore_free_list_on_failure() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        let before = db.free;
        let saved_fd = vassourate_writes(&db, &path);

        assert_eq!(db.insert(b"key00000", b"new"), Err(Error::Io));

        assert_eq!(db.free, before);

        unvassourate_writes(&db, saved_fd);
    }

    #[test]
    fn insert_should_reuse_pages() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        let size = file_size(&db);

        for round in 2..ROUNDS {
            rewrite_keys(&mut db, round);
        }

        assert_eq!(file_size(&db), size);
    }

    #[test]
    fn insert_should_persist_reused_pages() {
        let path = TempPath::new();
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
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        rewrite_keys(&mut db, 0);
        rewrite_keys(&mut db, 1);
        drop(db);
        let mut db = Kv::open(&path).unwrap();
        let size = file_size(&db);

        for round in 2..ROUNDS {
            rewrite_keys(&mut db, round);
        }

        assert_eq!(file_size(&db), size);
    }

    #[test]
    fn open_should_fail_in_missing_directory() {
        assert_eq!(Kv::open("/tmp/sandrodb-missing-dir/db").err(), Some(Error::Io));
    }

    #[test]
    fn open_should_reject_wrong_magic() {
        let path = TempPath::new();

        write_meta_page(&path, b"NotADB!!", 1, 2);

        assert_eq!(Kv::open(&path).err(), Some(Error::BadFile));
    }

    #[test]
    fn open_should_reject_truncated_file() {
        let path = TempPath::new();

        write_meta_page(&path, MAGIC, 1, 100);

        assert_eq!(Kv::open(&path).err(), Some(Error::BadFile));
    }

    #[test]
    fn open_should_create_empty_database() {
        let path = TempPath::new();

        let db = Kv::open(&path).unwrap();

        assert_tree_empty(&db.tree, &db.pager);
    }

    #[test]
    fn remove_should_reject_invalid_key() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();

        assert_eq!(db.remove(b""), Err(Error::KeyInvalid));
    }

    #[test]
    fn remove_should_persist_removal() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        db.insert(b"b", b"2").unwrap();
        db.remove(b"a").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_eq!(db.get(b"a"), Err(Error::NotFound));
        assert_kv_get(&db, "b", "2");
    }

    #[test]
    fn remove_should_leave_empty_database_when_all_keys_removed() {
        let path = TempPath::new();
        let mut db = Kv::open(&path).unwrap();
        db.insert(b"a", b"1").unwrap();
        db.remove(b"a").unwrap();
        drop(db);

        let db = Kv::open(&path).unwrap();

        assert_tree_empty(&db.tree, &db.pager);
    }

    fn write_meta_page(path: &Path, magic: &[u8; 8], root: u64, flushed: u64) {
        let mut meta_page = vec![0; PAGE_SIZE];
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).unwrap();

        meta_page[..8].copy_from_slice(magic);
        set_u64(&mut meta_page[8..], FORMAT_VERSION);
        set_u64(&mut meta_page[16..], root);
        set_u64(&mut meta_page[24..], flushed);

        file.write_all_at(&meta_page, 0).unwrap();
    }

    fn assert_kv_get(db: &Kv, key: &str, val: &str) {
        assert_eq!(db.get(key.as_bytes()), Ok(val.as_bytes()));
    }

    fn vassourate_writes(db: &Kv, path: &Path) -> RawFd {
        let fd = db.file.as_raw_fd();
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
        let fd = db.file.as_raw_fd();

        // SAFETY: saved_fd came from vassourate_writes and is closed only here.
        unsafe {
            assert_eq!(libc::dup2(saved_fd, fd), fd);
            libc::close(saved_fd);
        }
    }

    fn rewrite_keys(db: &mut Kv, round: usize) {
        for i in 0..REWRITE_KEYS {
            db.insert(format!("key{i:05}").as_bytes(), format!("r{round}-{i:05}").as_bytes()).unwrap();
        }
    }

    fn assert_keys_from_round(db: &Kv, round: usize) {
        for i in 0..REWRITE_KEYS {
            assert_kv_get(db, &format!("key{i:05}"), &format!("r{round}-{i:05}"));
        }
    }

    fn file_size(db: &Kv) -> u64 {
        db.file.metadata().unwrap().len()
    }
}
