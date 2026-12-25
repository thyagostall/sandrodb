use std::fs::File;

use tempfile::{NamedTempFile, TempPath};

use crate::btree::{BTree, UpdateMode};
use crate::node::{ChildRef, MAX_KEY_SIZE, MAX_VAL_SIZE, Node, NodeType, PAGE_SIZE, Page};
use crate::pager::memory::MemoryPager;
use crate::pager::{PageId, Pager};

pub const NUMBERED_ENTRY_COUNT: usize = 2000;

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

pub fn insert_numbered_entries(tree: &mut BTree, memory: &mut MemoryPager) -> Vec<Entry> {
    let numbered_entries: Vec<Entry> = (0..NUMBERED_ENTRY_COUNT)
        .map(|number| {
            Entry::new(
                format!("key{number:05}").as_bytes(),
                format!("val{number:05}").as_bytes(),
            )
        })
        .collect();

    for entry in &numbered_entries {
        tree.insert(memory, &entry.key, &entry.val, UpdateMode::Upsert)
            .unwrap();
    }

    numbered_entries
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

pub fn store_self_pointing_page(memory: &mut MemoryPager) -> PageId {
    let page_id = memory.store(&[0; PAGE_SIZE]).unwrap();
    let self_pointing_node = Node::internal(&[ChildRef {
        id: page_id,
        key: b"",
    }]);

    *memory.get_mut(page_id).unwrap() = *self_pointing_node.page();
    page_id
}

pub fn store_leaf(memory: &mut MemoryPager, entries: &[Entry]) -> PageId {
    let entries: Vec<(&[u8], &[u8])> = entries
        .iter()
        .map(|entry| (entry.key.as_slice(), entry.val.as_slice()))
        .collect();

    memory.store(Node::leaf(&entries).page()).unwrap()
}

pub fn store_internal(memory: &mut MemoryPager, children: &[PageId]) -> PageId {
    let first_keys: Vec<Vec<u8>> = children
        .iter()
        .map(|&child| read(memory, child).key(0).to_vec())
        .collect();
    let children: Vec<ChildRef> = children
        .iter()
        .zip(&first_keys)
        .map(|(&id, key)| ChildRef { id, key })
        .collect();

    memory.store(Node::internal(&children).page()).unwrap()
}

pub fn temp_path() -> TempPath {
    NamedTempFile::new().unwrap().into_temp_path()
}

pub fn open_temp_file() -> File {
    tempfile::tempfile().unwrap()
}
