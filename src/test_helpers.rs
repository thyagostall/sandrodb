use std::fs::File;

use tempfile::{NamedTempFile, TempPath};

use crate::btree::BTree;
use crate::node::{MAX_KEY_SIZE, MAX_VAL_SIZE, Node, NodeType, PAGE_SIZE, Page};
use crate::pager::memory::MemoryPager;
use crate::pager::{PageId, Pager};

static ZERO_BYTES: [u8; MAX_VAL_SIZE] = [0; MAX_VAL_SIZE];

pub struct Entry {
    pub key: Vec<u8>,
    pub val: Vec<u8>,
}

impl Entry {
    pub fn new(key: &[u8], val: &[u8]) -> Entry {
        Entry {
            key: key.to_vec(),
            val: val.to_vec(),
        }
    }
}

struct TreeWalk<'a> {
    pager: &'a MemoryPager,
    expected: &'a [Entry],
    next: usize,
    leaf_depth: Option<usize>,
    reachable: u64,
}

pub fn build_val_of_size(len: usize) -> &'static [u8] {
    &ZERO_BYTES[..len]
}

pub fn build_long_key(i: usize) -> Vec<u8> {
    let mut key = vec![b'x'; MAX_KEY_SIZE];

    key[..5].copy_from_slice(format!("{i:05}").as_bytes());
    key
}

pub fn make_page(marker: u8) -> Page {
    let mut page = [0; PAGE_SIZE];

    page[0] = NodeType::Leaf as u8;
    page[PAGE_SIZE - 1] = marker;
    page
}

pub fn measure_tree_height(tree: &BTree, pager: &impl Pager) -> usize {
    let mut node = read(pager, tree.root());
    let mut height = 1;

    while node.node_type() == NodeType::Internal {
        node = read(pager, node.child(0));
        height += 1;
    }

    height
}

pub fn assert_get(tree: &BTree, pager: &impl Pager, key: &str, val: &str) {
    assert_eq!(
        tree.get(pager, key.as_bytes()).unwrap(),
        Some(val.as_bytes())
    );
}

pub fn assert_tree_empty(tree: &BTree, pager: &impl Pager) {
    let root = read(pager, tree.root());

    assert_eq!(root.node_type(), NodeType::Leaf);
    assert_eq!(root.key_count(), 1);
    assert!(root.key(0).is_empty());
    assert!(root.val(0).is_empty());
}

pub fn assert_tree_matches(tree: &BTree, memory: &MemoryPager, expected: &[Entry]) {
    let mut walk = TreeWalk {
        pager: memory,
        expected,
        next: 0,
        leaf_depth: None,
        reachable: 0,
    };
    let root = read(memory, tree.root());

    assert!(root.node_type() == NodeType::Leaf || root.key_count() > 1);

    walk_node(&mut walk, tree.root(), &[], None, 0);

    assert_eq!(walk.next, expected.len());
    assert_eq!(walk.reachable, memory.count_live_pages());
}

fn read(pager: &impl Pager, id: PageId) -> Node<&[u8]> {
    Node::read(pager.get(id).unwrap()).unwrap()
}

fn walk_node(walk: &mut TreeWalk, id: PageId, low: &[u8], high: Option<&[u8]>, depth: usize) {
    let node = read(walk.pager, id);
    let count = node.key_count();
    walk.reachable += 1;

    assert!(count > 0);
    assert!(node.size() <= PAGE_SIZE);
    assert_eq!(node.key(0), low);

    for i in 0..count {
        let key = node.key(i);

        assert!(i == 0 || node.key(i - 1) < key);
        assert!(high.is_none_or(|high| key < high));
    }

    if node.node_type() == NodeType::Leaf {
        assert!(walk.leaf_depth.is_none_or(|leaf_depth| leaf_depth == depth));
        walk.leaf_depth = Some(depth);

        for i in 0..count {
            let key = node.key(i);

            if key.is_empty() {
                continue;
            }

            let expected = &walk.expected[walk.next];
            assert_eq!(key, expected.key);
            assert_eq!(node.val(i), expected.val);
            walk.next += 1;
        }

        return;
    }

    for i in 0..count {
        let child_high = if i + 1 < count {
            Some(node.key(i + 1))
        } else {
            high
        };

        assert!(node.val(i).is_empty());
        walk_node(walk, node.child(i), node.key(i), child_high, depth + 1);
    }
}

pub fn temp_path() -> TempPath {
    NamedTempFile::new().unwrap().into_temp_path()
}

pub fn open_temp_file() -> File {
    tempfile::tempfile().unwrap()
}
