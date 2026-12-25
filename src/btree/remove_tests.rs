use super::*;
use crate::pager::memory::MemoryPager;
use crate::test_helpers::{Entry, assert_tree_empty, assert_tree_matches, long_key, tree_height, val_of_size};

const NUMBERED: usize = 2000;
const LONG: usize = 60;

#[test]
fn remove_should_reject_empty_key() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();

    assert!(matches!(tree.remove(&mut memory, b""), Err(Error::KeyInvalid)));

    assert_tree_empty(&tree, &memory);
}

#[test]
fn remove_should_reject_too_long_key() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();

    assert!(matches!(tree.remove(&mut memory, &[0; MAX_KEY_SIZE + 1]), Err(Error::KeyInvalid)));

    assert_tree_empty(&tree, &memory);
}

#[test]
fn remove_should_return_not_found_for_missing_key() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    tree.insert(&mut memory, b"a", b"1").unwrap();

    assert!(matches!(tree.remove(&mut memory, b"z"), Err(Error::NotFound)));

    assert_tree_matches(&tree, &memory, &[Entry::new(b"a", b"1")]);
}

#[test]
fn remove_should_return_not_found_for_key_between_keys_in_deep_tree() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);
    assert!(tree_height(&tree, &memory) >= 2);

    assert!(matches!(tree.remove(&mut memory, b"key00500x"), Err(Error::NotFound)));

    assert_tree_matches(&tree, &memory, &numbered);
}

#[test]
fn remove_should_return_not_found_for_key_after_all_in_deep_tree() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);
    assert!(tree_height(&tree, &memory) >= 2);

    assert!(matches!(tree.remove(&mut memory, b"zzz"), Err(Error::NotFound)));

    assert_tree_matches(&tree, &memory, &numbered);
}

#[test]
fn remove_should_remove_only_given_key() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    tree.insert(&mut memory, b"a", b"1").unwrap();
    tree.insert(&mut memory, b"b", b"2").unwrap();
    tree.insert(&mut memory, b"c", b"3").unwrap();

    tree.remove(&mut memory, b"b").unwrap();

    assert_tree_matches(&tree, &memory, &[Entry::new(b"a", b"1"), Entry::new(b"c", b"3")]);
}

#[test]
fn remove_should_remove_first_key_of_leaf() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let mut expected = insert_numbered(&mut tree, &mut memory);
    let root = read(&memory, tree.root).unwrap();
    let first_key = read(&memory, root.child(1)).unwrap().key(0).to_vec();
    let index = expected.iter().position(|entry| entry.key == first_key).unwrap();
    expected.remove(index);

    tree.remove(&mut memory, &first_key).unwrap();

    assert_tree_matches(&tree, &memory, &expected);
}

#[test]
fn remove_should_let_key_be_inserted_again() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);
    tree.remove(&mut memory, &numbered[1000].key).unwrap();

    tree.insert(&mut memory, &numbered[1000].key, &numbered[1000].val).unwrap();

    assert_tree_matches(&tree, &memory, &numbered);
}

#[test]
fn remove_should_leave_empty_tree_after_removing_all_keys() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);
    assert_eq!(read(&memory, tree.root).unwrap().node_type(), NodeType::Internal);

    for entry in &numbered {
        tree.remove(&mut memory, &entry.key).unwrap();
    }

    assert_tree_empty(&tree, &memory);
    assert_tree_matches(&tree, &memory, &[]);
}

#[test]
fn remove_should_keep_remaining_keys_when_removing_descending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);

    remove_descending(&mut tree, &mut memory, &numbered[NUMBERED / 2..]);

    assert_tree_matches(&tree, &memory, &numbered[..NUMBERED / 2]);
}

#[test]
fn remove_should_shrink_tree_when_removing_all_descending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let numbered = insert_numbered(&mut tree, &mut memory);

    remove_descending(&mut tree, &mut memory, &numbered);

    assert_eq!(tree_height(&tree, &memory), 1);
    assert_tree_matches(&tree, &memory, &[]);
}

#[test]
fn remove_should_keep_remaining_long_keys_when_removing_ascending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let long_entries = insert_long_keys(&mut tree, &mut memory);

    remove_ascending(&mut tree, &mut memory, &long_entries[..LONG / 2]);

    assert_tree_matches(&tree, &memory, &long_entries[LONG / 2..]);
}

#[test]
fn remove_should_shrink_tree_when_removing_all_long_keys_ascending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let long_entries = insert_long_keys(&mut tree, &mut memory);

    remove_ascending(&mut tree, &mut memory, &long_entries);

    assert_eq!(tree_height(&tree, &memory), 1);
    assert_tree_matches(&tree, &memory, &[]);
}

#[test]
fn remove_should_keep_remaining_long_keys_when_removing_descending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let long_entries = insert_long_keys(&mut tree, &mut memory);

    remove_descending(&mut tree, &mut memory, &long_entries[LONG / 2..]);

    assert_tree_matches(&tree, &memory, &long_entries[..LONG / 2]);
}

#[test]
fn remove_should_shrink_tree_when_removing_all_long_keys_descending() {
    let mut memory = MemoryPager::new();
    let mut tree = BTree::create(&mut memory).unwrap();
    let long_entries = insert_long_keys(&mut tree, &mut memory);

    remove_descending(&mut tree, &mut memory, &long_entries);

    assert_eq!(tree_height(&tree, &memory), 1);
    assert_tree_matches(&tree, &memory, &[]);
}

#[test]
fn remove_should_shrink_two_levels_when_only_child_empties() {
    let mut memory = MemoryPager::new();
    let sentinel = store_sentinel_leaf(&mut memory);
    let left = store_internal(&mut memory, &[sentinel]);
    let only_child = store_leaf(&mut memory, &[Entry::new(b"m", b"1")]);
    let right = store_internal(&mut memory, &[only_child]);
    let mut tree = BTree { root: store_internal(&mut memory, &[left, right]) };

    tree.remove(&mut memory, b"m").unwrap();

    assert_eq!(tree_height(&tree, &memory), 1);
    assert_tree_matches(&tree, &memory, &[]);
}

#[test]
fn remove_should_keep_middle_child_between_full_siblings() {
    let left = [Entry::new(b"", b""), Entry::new(b"a", val_of_size(3000)), Entry::new(b"a2", val_of_size(200))];
    let middle = [Entry::new(b"b", val_of_size(900)), Entry::new(b"b2", val_of_size(10))];
    let right = [Entry::new(b"c", val_of_size(3000)), Entry::new(b"c2", val_of_size(200))];
    let expected = [
        Entry::new(b"a", val_of_size(3000)),
        Entry::new(b"a2", val_of_size(200)),
        Entry::new(b"b", val_of_size(900)),
        Entry::new(b"c", val_of_size(3000)),
        Entry::new(b"c2", val_of_size(200)),
    ];
    let mut memory = MemoryPager::new();
    let leaves = [store_leaf(&mut memory, &left), store_leaf(&mut memory, &middle), store_leaf(&mut memory, &right)];
    let mut tree = BTree { root: store_internal(&mut memory, &leaves) };

    tree.remove(&mut memory, b"b2").unwrap();

    assert_eq!(read(&memory, tree.root).unwrap().key_count(), 3);
    assert_tree_matches(&tree, &memory, &expected);
}

#[test]
fn remove_should_keep_last_child_next_to_full_left_sibling() {
    let left = [Entry::new(b"", b""), Entry::new(b"a", val_of_size(3000)), Entry::new(b"a2", val_of_size(200))];
    let last = [Entry::new(b"b", val_of_size(900)), Entry::new(b"b2", val_of_size(10))];
    let expected =
        [Entry::new(b"a", val_of_size(3000)), Entry::new(b"a2", val_of_size(200)), Entry::new(b"b", val_of_size(900))];
    let mut memory = MemoryPager::new();
    let leaves = [store_leaf(&mut memory, &left), store_leaf(&mut memory, &last)];
    let mut tree = BTree { root: store_internal(&mut memory, &leaves) };

    tree.remove(&mut memory, b"b2").unwrap();

    assert_eq!(read(&memory, tree.root).unwrap().key_count(), 2);
    assert_tree_matches(&tree, &memory, &expected);
}

#[test]
fn remove_should_split_internal_node_when_parent_key_grows() {
    let mut memory = MemoryPager::new();
    let sentinel = store_sentinel_leaf(&mut memory);
    let left = store_internal(&mut memory, &[sentinel]);
    let (leaves, growing) = store_growing_key_leaves(&mut memory);
    let right = store_internal(&mut memory, &leaves);
    let mut tree = BTree { root: store_internal(&mut memory, &[left, right]) };

    tree.remove(&mut memory, b"00001").unwrap();

    assert_eq!(tree_height(&tree, &memory), 3);
    assert_eq!(read(&memory, tree.root).unwrap().key_count(), 3);
    assert_tree_matches(&tree, &memory, &growing);
}

#[test]
fn remove_should_split_root_when_parent_key_grows() {
    let mut memory = MemoryPager::new();
    let mut leaves = vec![store_sentinel_leaf(&mut memory)];
    let (growing_leaves, growing) = store_growing_key_leaves(&mut memory);
    leaves.extend(growing_leaves);
    let mut tree = BTree { root: store_internal(&mut memory, &leaves) };

    assert_eq!(tree_height(&tree, &memory), 2);

    tree.remove(&mut memory, b"00001").unwrap();

    assert_eq!(tree_height(&tree, &memory), 3);
    assert_tree_matches(&tree, &memory, &growing);
}

fn insert_numbered(tree: &mut BTree, memory: &mut MemoryPager) -> Vec<Entry> {
    let numbered: Vec<Entry> =
        (0..NUMBERED).map(|i| Entry::new(format!("key{i:05}").as_bytes(), format!("val{i:05}").as_bytes())).collect();

    for entry in &numbered {
        tree.insert(memory, &entry.key, &entry.val).unwrap();
    }

    numbered
}

fn insert_long_keys(tree: &mut BTree, memory: &mut MemoryPager) -> Vec<Entry> {
    let long_entries: Vec<Entry> = (0..LONG).map(|i| Entry::new(&long_key(i), b"")).collect();

    for entry in &long_entries {
        tree.insert(memory, &entry.key, &entry.val).unwrap();
    }

    assert!(tree_height(tree, memory) >= 3);
    long_entries
}

fn remove_ascending(tree: &mut BTree, memory: &mut MemoryPager, entries: &[Entry]) {
    for entry in entries {
        tree.remove(memory, &entry.key).unwrap();
    }
}

fn remove_descending(tree: &mut BTree, memory: &mut MemoryPager, entries: &[Entry]) {
    for entry in entries.iter().rev() {
        tree.remove(memory, &entry.key).unwrap();
    }
}

fn store_growing_key_leaves(memory: &mut MemoryPager) -> (Vec<PageId>, Vec<Entry>) {
    let mut growing: Vec<Entry> = (1..=5).map(|i| Entry::new(&long_key(i), b"")).collect();
    growing[0].val = val_of_size(100).to_vec();

    let mut leaves =
        vec![store_leaf(memory, &[Entry::new(b"00001", b"1"), Entry::new(&growing[0].key, &growing[0].val)])];

    for entry in &growing[1..] {
        leaves.push(store_leaf(memory, std::slice::from_ref(entry)));
    }

    (leaves, growing)
}

fn store_sentinel_leaf(memory: &mut MemoryPager) -> PageId {
    store_leaf(memory, &[Entry::new(b"", b"")])
}

fn store_leaf(memory: &mut MemoryPager, entries: &[Entry]) -> PageId {
    let entries: Vec<(&[u8], &[u8])> =
        entries.iter().map(|entry| (entry.key.as_slice(), entry.val.as_slice())).collect();

    memory.store(Node::leaf(&entries).page()).unwrap()
}

fn store_internal(memory: &mut MemoryPager, children: &[PageId]) -> PageId {
    let first_keys: Vec<Vec<u8>> = children.iter().map(|&child| read(memory, child).unwrap().key(0).to_vec()).collect();
    let children: Vec<ChildRef> = children.iter().zip(&first_keys).map(|(&id, key)| ChildRef { id, key }).collect();

    memory.store(Node::internal(&children).page()).unwrap()
}
