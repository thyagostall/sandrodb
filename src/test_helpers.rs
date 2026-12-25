use std::fs::{self, File, OpenOptions};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::btree::BTree;
use crate::node::{self, INTERNAL, LEAF, MAX_KEY_SIZE, MAX_VAL_SIZE, PAGE_SIZE};
use crate::pager::Pager;
use crate::pager::memory::MemoryPager;

static ZERO_BYTES: [u8; MAX_VAL_SIZE] = [0; MAX_VAL_SIZE];

pub struct Entry {
    pub key: Vec<u8>,
    pub val: Vec<u8>,
}

impl Entry {
    pub fn new(key: &[u8], val: &[u8]) -> Entry {
        Entry { key: key.to_vec(), val: val.to_vec() }
    }
}

struct TreeWalk<'a> {
    pager: &'a MemoryPager,
    expected: &'a [Entry],
    next: usize,
    leaf_depth: Option<usize>,
    reachable: u64,
}

pub fn val_of_size(len: usize) -> &'static [u8] {
    &ZERO_BYTES[..len]
}

pub fn long_key(i: usize) -> Vec<u8> {
    let mut key = vec![b'x'; MAX_KEY_SIZE];

    key[..5].copy_from_slice(format!("{i:05}").as_bytes());
    key
}

pub fn make_page(marker: u8) -> Vec<u8> {
    let mut page = vec![0; PAGE_SIZE];

    node::set_type(&mut page, LEAF);
    page[PAGE_SIZE - 1] = marker;
    page
}

pub fn tree_height(tree: &BTree, pager: &impl Pager) -> usize {
    let mut node = pager.get(tree.root);
    let mut height = 1;

    while node::get_type(node) == INTERNAL {
        node = pager.get(node::get_ptr(node, 0));
        height += 1;
    }

    height
}

pub fn assert_get(tree: &BTree, pager: &impl Pager, key: &str, val: &str) {
    assert_eq!(tree.get(pager, key.as_bytes()).unwrap(), val.as_bytes());
}

pub fn assert_tree_empty(tree: &BTree, pager: &impl Pager) {
    let root = pager.get(tree.root);

    assert_eq!(node::get_type(root), LEAF);
    assert_eq!(node::get_key_count(root), 1);
    assert!(node::get_key(root, 0).is_empty());
    assert!(node::get_val(root, 0).is_empty());
}

pub fn assert_tree_matches(tree: &BTree, memory: &MemoryPager, expected: &[Entry]) {
    let mut walk = TreeWalk { pager: memory, expected, next: 0, leaf_depth: None, reachable: 0 };
    let root = memory.get(tree.root);

    assert!(node::get_type(root) == LEAF || node::get_key_count(root) > 1);

    walk_node(&mut walk, tree.root, &[], None, 0);

    assert_eq!(walk.next, expected.len());
    assert_eq!(walk.reachable, memory.live_pages());
}

fn walk_node(walk: &mut TreeWalk, id: u64, low: &[u8], high: Option<&[u8]>, depth: usize) {
    let node = walk.pager.get(id);
    let count = node::get_key_count(node);
    walk.reachable += 1;

    assert!(count > 0);
    assert!(node::get_size(node) <= PAGE_SIZE);
    assert_eq!(node::get_key(node, 0), low);

    for i in 0..count {
        let key = node::get_key(node, i);

        assert!(i == 0 || node::get_key(node, i - 1) < key);
        assert!(high.is_none_or(|high| key < high));
    }

    if node::get_type(node) == LEAF {
        assert!(walk.leaf_depth.is_none_or(|leaf_depth| leaf_depth == depth));
        walk.leaf_depth = Some(depth);

        for i in 0..count {
            let key = node::get_key(node, i);
            assert_eq!(node::get_ptr(node, i), 0);

            if key.is_empty() {
                continue;
            }

            let expected = &walk.expected[walk.next];
            assert_eq!(key, expected.key);
            assert_eq!(node::get_val(node, i), expected.val);
            walk.next += 1;
        }

        return;
    }

    for i in 0..count {
        let child_high = if i + 1 < count { Some(node::get_key(node, i + 1)) } else { high };

        assert!(node::get_val(node, i).is_empty());
        walk_node(walk, node::get_ptr(node, i), node::get_key(node, i), child_high, depth + 1);
    }
}

pub fn temp_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("sandrodb-test-{}-{n}", std::process::id()))
}

pub fn open_temp_file() -> File {
    let path = temp_path();
    let file = OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();

    fs::remove_file(&path).unwrap();
    file
}

pub struct TempPath(PathBuf);

impl TempPath {
    pub fn new() -> TempPath {
        TempPath(temp_path())
    }
}

impl Deref for TempPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
