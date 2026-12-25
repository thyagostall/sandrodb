use crate::error::{Error, Result};
use crate::node::{ChildRef, HEADER_SIZE, MAX_KEY_SIZE, MAX_VAL_SIZE, Node, NodeType, PAGE_SIZE};
use crate::pager::{PageId, Pager};

const MAX_HEIGHT: usize = 64;

pub struct BTree {
    root: PageId,
}

impl BTree {
    pub fn open(root: PageId) -> BTree {
        BTree { root }
    }

    pub fn root(&self) -> PageId {
        self.root
    }

    pub fn create(pager: &mut impl Pager) -> Result<BTree> {
        let sentinel: (&[u8], &[u8]) = (b"", b"");

        Ok(BTree { root: pager.store(Node::leaf(&[sentinel]).page())? })
    }

    pub fn get<'p>(&self, pager: &'p impl Pager, key: &[u8]) -> Result<&'p [u8]> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let mut node = read(pager, self.root)?;

        for _ in 0..MAX_HEIGHT {
            if node.node_type() == NodeType::Leaf {
                return match node.find_position(key) {
                    Ok(index) => Ok(node.into_val(index)),
                    Err(_) => Err(Error::NotFound),
                };
            }

            node = read(pager, node.child(find_child(&node, key)?))?;
        }

        Err(Error::Corrupt)
    }

    pub fn insert(&mut self, pager: &mut impl Pager, key: &[u8], val: &[u8]) -> Result<()> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        if !val_is_valid(val) {
            return Err(Error::ValInvalid);
        }

        let new = insert_into(pager, self.root, key, val, 0)?;

        self.store_new_root(pager, &new)
    }

    pub fn remove(&mut self, pager: &mut impl Pager, key: &[u8]) -> Result<()> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let new = remove_from(pager, self.root, key, 0)?.ok_or(Error::NotFound)?;

        self.store_new_root(pager, &new)?;
        self.shrink_root(pager)
    }

    fn store_new_root(&mut self, pager: &mut impl Pager, new: &Node<Vec<u8>>) -> Result<()> {
        let stored = store_split(pager, self.root, new)?;

        self.root = match stored.as_slice() {
            [(id, _)] => *id,
            _ => pager.store(Node::internal(&child_refs(&stored)).page())?,
        };
        Ok(())
    }

    fn shrink_root(&mut self, pager: &mut impl Pager) -> Result<()> {
        loop {
            let root = read(pager, self.root)?;

            if root.node_type() != NodeType::Internal || root.key_count() != 1 {
                return Ok(());
            }

            let child_id = root.child(0);

            pager.free(self.root)?;
            self.root = child_id;
        }
    }
}

fn read(pager: &impl Pager, id: PageId) -> Result<Node<&[u8]>> {
    Node::read(pager.get(id)?)
}

fn key_is_valid(key: &[u8]) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_SIZE
}

fn val_is_valid(val: &[u8]) -> bool {
    val.len() <= MAX_VAL_SIZE
}

fn find_child(node: &Node<&[u8]>, key: &[u8]) -> Result<usize> {
    match node.find_position(key) {
        Ok(index) => Ok(index),
        Err(0) => Err(Error::Corrupt),
        Err(index) => Ok(index - 1),
    }
}

fn insert_into(pager: &mut impl Pager, node_id: PageId, key: &[u8], val: &[u8], depth: usize) -> Result<Node<Vec<u8>>> {
    let node = read(pager, node_id)?;

    if node.node_type() == NodeType::Leaf {
        return Ok(match node.find_position(key) {
            Ok(index) => Node::leaf_update(&node, index, key, val),
            Err(index) => Node::leaf_insert(&node, index, key, val),
        });
    }

    if depth == MAX_HEIGHT {
        return Err(Error::Corrupt);
    }

    let child_index = find_child(&node, key)?;
    let child_id = node.child(child_index);

    let child = insert_into(pager, child_id, key, val, depth + 1)?;
    let stored = store_split(pager, child_id, &child)?;

    Ok(Node::replace_children(&read(pager, node_id)?, child_index, 1, &child_refs(&stored)))
}

fn store_split(pager: &mut impl Pager, old_id: PageId, node: &Node<Vec<u8>>) -> Result<Vec<(PageId, Node<Vec<u8>>)>> {
    let pieces = node.split();

    pager.free(old_id)?;

    pieces.into_iter().map(|piece| Ok((pager.store(piece.page())?, piece))).collect()
}

fn child_refs(stored: &[(PageId, Node<Vec<u8>>)]) -> Vec<ChildRef<'_>> {
    stored.iter().map(|(id, piece)| ChildRef { id: *id, key: piece.key(0) }).collect()
}

fn remove_from(pager: &mut impl Pager, node_id: PageId, key: &[u8], depth: usize) -> Result<Option<Node<Vec<u8>>>> {
    let node = read(pager, node_id)?;

    if node.node_type() == NodeType::Leaf {
        return Ok(node.find_position(key).ok().map(|index| Node::leaf_remove(&node, index)));
    }

    if depth == MAX_HEIGHT {
        return Err(Error::Corrupt);
    }

    let child_index = find_child(&node, key)?;
    let child_id = node.child(child_index);
    let only_child = node.key_count() == 1;

    let Some(child) = remove_from(pager, child_id, key, depth + 1)? else {
        return Ok(None);
    };

    if let Some((left_index, merged)) = merge_with_sibling(pager, node_id, child_index, &child)? {
        return Ok(Some(store_merged(pager, node_id, left_index, &merged)?));
    }

    if child.key_count() == 0 {
        if !only_child {
            return Err(Error::Corrupt);
        }

        pager.free(child_id)?;
        return Ok(Some(Node::internal(&[])));
    }

    let stored = store_split(pager, child_id, &child)?;

    Ok(Some(Node::replace_children(&read(pager, node_id)?, child_index, 1, &child_refs(&stored))))
}

fn merge_with_sibling(
    pager: &impl Pager,
    parent_id: PageId,
    index: usize,
    updated: &Node<Vec<u8>>,
) -> Result<Option<(usize, Node<Vec<u8>>)>> {
    if updated.size() > PAGE_SIZE / 4 {
        return Ok(None);
    }

    let parent = read(pager, parent_id)?;

    if index > 0 {
        let left = read(pager, parent.child(index - 1))?;

        if fits_merged(&left, updated)? {
            return Ok(Some((index - 1, Node::merge(&left, updated))));
        }
    }

    if index + 1 < parent.key_count() {
        let right = read(pager, parent.child(index + 1))?;

        if fits_merged(updated, &right)? {
            return Ok(Some((index, Node::merge(updated, &right))));
        }
    }

    Ok(None)
}

fn store_merged(
    pager: &mut impl Pager,
    parent_id: PageId,
    left_index: usize,
    merged: &Node<Vec<u8>>,
) -> Result<Node<Vec<u8>>> {
    let parent = read(pager, parent_id)?;
    let left_id = parent.child(left_index);
    let right_id = parent.child(left_index + 1);

    pager.free(left_id)?;
    pager.free(right_id)?;

    let child = ChildRef { id: pager.store(merged.page())?, key: merged.key(0) };

    Ok(Node::replace_children(&read(pager, parent_id)?, left_index, 2, &[child]))
}

fn fits_merged(left: &Node<impl AsRef<[u8]>>, right: &Node<impl AsRef<[u8]>>) -> Result<bool> {
    if left.node_type() != right.node_type() {
        return Err(Error::Corrupt);
    }

    Ok(left.size() + right.size() - HEADER_SIZE <= PAGE_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::memory::MemoryPager;
    use crate::test_helpers::{
        Entry, assert_get, assert_tree_empty, assert_tree_matches, long_key, tree_height, val_of_size,
    };

    const MANY: usize = 2000;

    #[test]
    fn create_should_make_empty_tree() {
        let mut memory = MemoryPager::new();

        let tree = BTree::create(&mut memory).unwrap();

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn get_should_fail_on_pointer_cycle() {
        let mut memory = MemoryPager::new();
        let first = memory.store(&[0; PAGE_SIZE]).unwrap();
        let cycle = Node::internal(&[ChildRef { id: first, key: b"" }]);
        *memory.get_mut(first).unwrap() = *cycle.page();
        let tree = BTree::open(first);

        assert!(matches!(tree.get(&memory, b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_fail_when_first_internal_key_is_not_smallest() {
        let mut memory = MemoryPager::new();
        let leaf = BTree::create(&mut memory).unwrap().root();
        let root = memory.store(Node::internal(&[ChildRef { id: leaf, key: b"m" }]).page()).unwrap();
        let tree = BTree::open(root);

        assert!(matches!(tree.get(&memory, b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(tree.get(&memory, b""), Err(Error::KeyInvalid)));
    }

    #[test]
    fn get_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(tree.get(&memory, &[0; MAX_KEY_SIZE + 1]), Err(Error::KeyInvalid)));
    }

    #[test]
    fn get_should_return_not_found_for_key_before_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"b", b"2").unwrap();

        assert!(matches!(tree.get(&memory, b"a"), Err(Error::NotFound)));
    }

    #[test]
    fn get_should_return_not_found_for_key_after_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"b", b"2").unwrap();

        assert!(matches!(tree.get(&memory, b"c"), Err(Error::NotFound)));
    }

    #[test]
    fn insert_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(tree.insert(&mut memory, b"", b"1"), Err(Error::KeyInvalid)));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(tree.insert(&mut memory, &[0; MAX_KEY_SIZE + 1], b"1"), Err(Error::KeyInvalid)));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(tree.insert(&mut memory, b"a", &[0; MAX_VAL_SIZE + 1]), Err(Error::ValInvalid)));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_store_first_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        tree.insert(&mut memory, b"a", b"1").unwrap();

        assert_get(&tree, &memory, "a", "1");
    }

    #[test]
    fn insert_should_store_keys_in_any_order() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        tree.insert(&mut memory, b"b", b"2").unwrap();
        tree.insert(&mut memory, b"a", b"1").unwrap();
        tree.insert(&mut memory, b"c", b"3").unwrap();

        assert_get(&tree, &memory, "a", "1");
        assert_get(&tree, &memory, "b", "2");
        assert_get(&tree, &memory, "c", "3");
    }

    #[test]
    fn insert_should_update_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1").unwrap();

        tree.insert(&mut memory, b"a", b"updated").unwrap();

        assert_get(&tree, &memory, "a", "updated");
    }

    #[test]
    fn insert_should_not_duplicate_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1").unwrap();

        tree.insert(&mut memory, b"a", b"updated").unwrap();

        assert_eq!(read(&memory, tree.root).unwrap().key_count(), 2);
    }

    #[test]
    fn insert_should_store_max_size_key_and_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let entry = Entry::new(&long_key(1), val_of_size(MAX_VAL_SIZE));

        tree.insert(&mut memory, &entry.key, &entry.val).unwrap();

        assert_tree_matches(&tree, &memory, &[entry]);
    }

    #[test]
    fn insert_should_store_large_values() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        for i in 0..20 {
            tree.insert(&mut memory, format!("big{i:02}").as_bytes(), val_of_size(MAX_VAL_SIZE)).unwrap();
        }

        for i in 0..20 {
            assert_eq!(tree.get(&memory, format!("big{i:02}").as_bytes()).unwrap().len(), MAX_VAL_SIZE);
        }
    }

    #[test]
    fn insert_should_split_when_update_grows_value() {
        let expected = [Entry::new(b"a", val_of_size(2000)), Entry::new(b"b", val_of_size(3000))];
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", val_of_size(2000)).unwrap();
        tree.insert(&mut memory, b"b", val_of_size(10)).unwrap();
        assert_eq!(read(&memory, tree.root).unwrap().node_type(), NodeType::Leaf);

        tree.insert(&mut memory, b"b", val_of_size(3000)).unwrap();

        assert_eq!(read(&memory, tree.root).unwrap().node_type(), NodeType::Internal);
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn insert_should_split_leaf_in_three() {
        let expected = [
            Entry::new(b"a", val_of_size(2000)),
            Entry::new(b"b", val_of_size(3000)),
            Entry::new(b"c", val_of_size(2000)),
        ];
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", val_of_size(2000)).unwrap();
        tree.insert(&mut memory, b"c", val_of_size(2000)).unwrap();

        tree.insert(&mut memory, b"b", val_of_size(3000)).unwrap();

        let root = read(&memory, tree.root).unwrap();
        assert_eq!(root.node_type(), NodeType::Internal);
        assert_eq!(root.key_count(), 3);
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn insert_should_grow_root_into_internal_node() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        insert_many_keys(&mut tree, &mut memory);

        assert_eq!(read(&memory, tree.root).unwrap().node_type(), NodeType::Internal);
    }

    #[test]
    fn insert_should_keep_all_keys_after_growing() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        insert_many_keys(&mut tree, &mut memory);

        for i in 0..MANY {
            assert_get(&tree, &memory, &format!("key{i:05}"), &format!("val{i:05}"));
        }
    }

    #[test]
    fn insert_should_grow_tree_to_height_three() {
        let expected: Vec<Entry> = (0..60).map(|i| Entry::new(&long_key(i), b"")).collect();
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        for entry in &expected {
            tree.insert(&mut memory, &entry.key, &entry.val).unwrap();
        }

        assert!(tree_height(&tree, &memory) >= 3);
        assert_tree_matches(&tree, &memory, &expected);
    }

    fn insert_many_keys(tree: &mut BTree, memory: &mut MemoryPager) {
        for i in 0..MANY {
            tree.insert(memory, format!("key{i:05}").as_bytes(), format!("val{i:05}").as_bytes()).unwrap();
        }
    }
}

#[cfg(test)]
mod remove_tests;
