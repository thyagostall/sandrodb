use crate::node::{self, ChildRef, HEADER_SIZE, INTERNAL, LEAF, MAX_KEY_SIZE, MAX_VAL_SIZE, PAGE_SIZE};
use crate::pager::Pager;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Error {
    NotFound,
    KeyInvalid,
    ValInvalid,
}

pub struct BTree {
    pub root: u64,
}

enum Merge {
    Left(Vec<u8>),
    Right(Vec<u8>),
}

impl BTree {
    pub fn create(pager: &mut impl Pager) -> BTree {
        let mut leaf = vec![0; PAGE_SIZE];

        node::set_type(&mut leaf, LEAF);
        node::set_key_count(&mut leaf, 1);
        node::set_entry(&mut leaf, 0, 0, &[], &[]);

        BTree { root: pager.store(&leaf) }
    }

    pub fn get<'p>(&self, pager: &'p impl Pager, key: &[u8]) -> Result<&'p [u8], Error> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let mut node = pager.get(self.root);

        while node::get_type(node) == INTERNAL {
            node = pager.get(node::get_ptr(node, find_child(node, key)));
        }

        let position = node::find_position(node, key);

        if !position.found {
            return Err(Error::NotFound);
        }

        Ok(node::get_val(node, position.index))
    }

    pub fn insert(&mut self, pager: &mut impl Pager, key: &[u8], val: &[u8]) -> Result<(), Error> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        if !val_is_valid(val) {
            return Err(Error::ValInvalid);
        }

        let mut new = vec![0; 2 * PAGE_SIZE];
        let root = pager.get(self.root).to_vec();
        insert_into(pager, &mut new, &root, key, val);

        self.store_new_root(pager, &new);
        Ok(())
    }

    pub fn remove(&mut self, pager: &mut impl Pager, key: &[u8]) -> Result<(), Error> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let mut new = vec![0; 2 * PAGE_SIZE];
        let root = pager.get(self.root).to_vec();

        if !remove_from(pager, &mut new, &root, key) {
            return Err(Error::NotFound);
        }

        self.store_new_root(pager, &new);
        self.shrink_root(pager);
        Ok(())
    }

    fn store_new_root(&mut self, pager: &mut impl Pager, new: &[u8]) {
        let children = store_split(pager, self.root, new);

        self.root = if children.len() == 1 { children[0].id } else { store_root(pager, &children) };
    }

    fn shrink_root(&mut self, pager: &mut impl Pager) {
        loop {
            let root = pager.get(self.root);

            if node::get_type(root) != INTERNAL || node::get_key_count(root) != 1 {
                return;
            }

            let child_id = node::get_ptr(root, 0);

            pager.free(self.root);
            self.root = child_id;
        }
    }
}

fn key_is_valid(key: &[u8]) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_SIZE
}

fn val_is_valid(val: &[u8]) -> bool {
    val.len() <= MAX_VAL_SIZE
}

fn find_child(node: &[u8], key: &[u8]) -> u16 {
    let position = node::find_position(node, key);

    assert!(position.found || position.index > 0);
    if position.found { position.index } else { position.index - 1 }
}

fn insert_into(pager: &mut impl Pager, new: &mut [u8], node: &[u8], key: &[u8], val: &[u8]) {
    if node::get_type(node) == LEAF {
        let position = node::find_position(node, key);

        if position.found {
            node::leaf_update(new, node, position.index, key, val);
        } else {
            node::leaf_insert(new, node, position.index, key, val);
        }

        return;
    }

    let child_index = find_child(node, key);
    let child_id = node::get_ptr(node, child_index);

    let mut child = vec![0; 2 * PAGE_SIZE];
    let old_child = pager.get(child_id).to_vec();
    insert_into(pager, &mut child, &old_child, key, val);

    let children = store_split(pager, child_id, &child);

    node::replace_children(new, node, child_index, 1, &children);
}

fn store_split(pager: &mut impl Pager, old_id: u64, node: &[u8]) -> Vec<ChildRef> {
    let pieces = node::split(node);

    pager.free(old_id);

    pieces.iter().map(|piece| ChildRef { id: pager.store(piece), key: node::get_key(piece, 0).to_vec() }).collect()
}

fn store_root(pager: &mut impl Pager, children: &[ChildRef]) -> u64 {
    let mut root = vec![0; PAGE_SIZE];

    node::set_type(&mut root, INTERNAL);
    node::set_key_count(&mut root, children.len() as u16);

    for (k, child) in children.iter().enumerate() {
        node::set_entry(&mut root, k as u16, child.id, &child.key, &[]);
    }

    pager.store(&root)
}

fn remove_from(pager: &mut impl Pager, new: &mut [u8], node: &[u8], key: &[u8]) -> bool {
    if node::get_type(node) == LEAF {
        let position = node::find_position(node, key);

        if !position.found {
            return false;
        }

        node::leaf_remove(new, node, position.index);
        return true;
    }

    let child_index = find_child(node, key);
    let child_id = node::get_ptr(node, child_index);

    let mut child = vec![0; 2 * PAGE_SIZE];
    let old_child = pager.get(child_id).to_vec();

    if !remove_from(pager, &mut child, &old_child, key) {
        return false;
    }

    match should_merge(pager, node, child_index, &child) {
        Some(Merge::Left(sibling)) => {
            store_merged(pager, new, node, child_index - 1, &sibling, &child);
            return true;
        }
        Some(Merge::Right(sibling)) => {
            store_merged(pager, new, node, child_index, &child, &sibling);
            return true;
        }
        None => {}
    }

    if node::get_key_count(&child) == 0 {
        assert!(node::get_key_count(node) == 1 && child_index == 0);

        pager.free(child_id);
        node::set_type(new, INTERNAL);
        node::set_key_count(new, 0);
        return true;
    }

    let children = store_split(pager, child_id, &child);

    node::replace_children(new, node, child_index, 1, &children);
    true
}

fn should_merge(pager: &impl Pager, parent: &[u8], index: u16, updated: &[u8]) -> Option<Merge> {
    if node::get_size(updated) > PAGE_SIZE / 4 {
        return None;
    }

    if index > 0 {
        let left = pager.get(node::get_ptr(parent, index - 1));

        if fits_merged(left, updated) {
            return Some(Merge::Left(left.to_vec()));
        }
    }

    if index + 1 < node::get_key_count(parent) {
        let right = pager.get(node::get_ptr(parent, index + 1));

        if fits_merged(updated, right) {
            return Some(Merge::Right(right.to_vec()));
        }
    }

    None
}

fn store_merged(pager: &mut impl Pager, new: &mut [u8], node: &[u8], index: u16, left: &[u8], right: &[u8]) {
    let mut merged = vec![0; PAGE_SIZE];
    node::merge(&mut merged, left, right);

    pager.free(node::get_ptr(node, index));
    pager.free(node::get_ptr(node, index + 1));

    let child = ChildRef { id: pager.store(&merged), key: node::get_key(&merged, 0).to_vec() };
    node::replace_children(new, node, index, 2, &[child]);
}

fn fits_merged(left: &[u8], right: &[u8]) -> bool {
    node::get_size(left) + node::get_size(right) - HEADER_SIZE <= PAGE_SIZE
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

        let tree = BTree::create(&mut memory);

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn get_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let tree = BTree::create(&mut memory);

        assert_eq!(tree.get(&memory, b""), Err(Error::KeyInvalid));
    }

    #[test]
    fn get_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let tree = BTree::create(&mut memory);

        assert_eq!(tree.get(&memory, &[0; MAX_KEY_SIZE + 1]), Err(Error::KeyInvalid));
    }

    #[test]
    fn get_should_return_not_found_for_key_before_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"b", b"2").unwrap();

        assert_eq!(tree.get(&memory, b"a"), Err(Error::NotFound));
    }

    #[test]
    fn get_should_return_not_found_for_key_after_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"b", b"2").unwrap();

        assert_eq!(tree.get(&memory, b"c"), Err(Error::NotFound));
    }

    #[test]
    fn insert_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        assert_eq!(tree.insert(&mut memory, b"", b"1"), Err(Error::KeyInvalid));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        assert_eq!(tree.insert(&mut memory, &[0; MAX_KEY_SIZE + 1], b"1"), Err(Error::KeyInvalid));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        assert_eq!(tree.insert(&mut memory, b"a", &[0; MAX_VAL_SIZE + 1]), Err(Error::ValInvalid));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_store_first_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        tree.insert(&mut memory, b"a", b"1").unwrap();

        assert_get(&tree, &memory, "a", "1");
    }

    #[test]
    fn insert_should_store_keys_in_any_order() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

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
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"a", b"1").unwrap();

        tree.insert(&mut memory, b"a", b"updated").unwrap();

        assert_get(&tree, &memory, "a", "updated");
    }

    #[test]
    fn insert_should_not_duplicate_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"a", b"1").unwrap();

        tree.insert(&mut memory, b"a", b"updated").unwrap();

        assert_eq!(node::get_key_count(memory.get(tree.root)), 2);
    }

    #[test]
    fn insert_should_store_max_size_key_and_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);
        let entry = Entry::new(&long_key(1), val_of_size(MAX_VAL_SIZE));

        tree.insert(&mut memory, &entry.key, &entry.val).unwrap();

        assert_tree_matches(&tree, &memory, &[entry]);
    }

    #[test]
    fn insert_should_store_large_values() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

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
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"a", val_of_size(2000)).unwrap();
        tree.insert(&mut memory, b"b", val_of_size(10)).unwrap();
        assert_eq!(node::get_type(memory.get(tree.root)), LEAF);

        tree.insert(&mut memory, b"b", val_of_size(3000)).unwrap();

        assert_eq!(node::get_type(memory.get(tree.root)), INTERNAL);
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
        let mut tree = BTree::create(&mut memory);
        tree.insert(&mut memory, b"a", val_of_size(2000)).unwrap();
        tree.insert(&mut memory, b"c", val_of_size(2000)).unwrap();

        tree.insert(&mut memory, b"b", val_of_size(3000)).unwrap();

        let root = memory.get(tree.root);
        assert_eq!(node::get_type(root), INTERNAL);
        assert_eq!(node::get_key_count(root), 3);
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn insert_should_grow_root_into_internal_node() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        insert_many_keys(&mut tree, &mut memory);

        assert_eq!(node::get_type(memory.get(tree.root)), INTERNAL);
    }

    #[test]
    fn insert_should_keep_all_keys_after_growing() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

        insert_many_keys(&mut tree, &mut memory);

        for i in 0..MANY {
            assert_get(&tree, &memory, &format!("key{i:05}"), &format!("val{i:05}"));
        }
    }

    #[test]
    fn insert_should_grow_tree_to_height_three() {
        let expected: Vec<Entry> = (0..60).map(|i| Entry::new(&long_key(i), b"")).collect();
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory);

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
