use crate::error::{Error, Result};
use crate::node::{ChildRef, HEADER_SIZE, MAX_KEY_SIZE, MAX_VAL_SIZE, Node, NodeType, PAGE_SIZE};
use crate::pager::{PageId, PageReader, Pager};

mod cursor;

pub(crate) use cursor::BTreeCursor;
pub use cursor::Comparison;

const MAX_HEIGHT: usize = 64;

pub struct BTree {
    root: PageId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    Upsert,
    UpdateOnly,
    InsertOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    Updated(Vec<u8>),
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed(Vec<u8>),
    Skipped,
}

struct NodeAfterInsert {
    node: Node<Vec<u8>>,
    old_val: Option<Vec<u8>>,
}

struct NodeAfterRemove {
    node: Node<Vec<u8>>,
    old_val: Vec<u8>,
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

        Ok(BTree {
            root: pager.store(Node::leaf(&[sentinel]).page())?,
        })
    }

    pub fn get<'p>(&self, pager: &'p impl PageReader, key: &[u8]) -> Result<Option<&'p [u8]>> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let mut node = read(pager, self.root)?;

        for _ in 0..MAX_HEIGHT {
            if node.node_type() == NodeType::Leaf {
                return Ok(node
                    .find_position(key)
                    .ok()
                    .map(|index| node.into_val(index)));
            }

            node = read(pager, node.child(find_less_equal(&node, key)?))?;
        }

        Err(Error::Corrupt)
    }

    pub fn insert(
        &mut self,
        pager: &mut impl Pager,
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

        let Some(inserted) = insert_into(pager, self.root, key, val, mode, 0)? else {
            return Ok(InsertOutcome::Skipped);
        };

        self.store_new_root(pager, &inserted.node)?;
        Ok(match inserted.old_val {
            Some(old_val) => InsertOutcome::Updated(old_val),
            None => InsertOutcome::Inserted,
        })
    }

    pub fn remove(&mut self, pager: &mut impl Pager, key: &[u8]) -> Result<RemoveOutcome> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let Some(removed) = remove_from(pager, self.root, key, 0)? else {
            return Ok(RemoveOutcome::Skipped);
        };

        self.store_new_root(pager, &removed.node)?;
        self.shrink_root(pager)?;
        Ok(RemoveOutcome::Removed(removed.old_val))
    }

    fn store_new_root(&mut self, pager: &mut impl Pager, new: &Node<Vec<u8>>) -> Result<()> {
        let stored = store_split(pager, self.root, new)?;

        self.root = match stored.as_slice() {
            [(id, _)] => *id,
            _ => pager.store(Node::internal(&build_child_refs(&stored)).page())?,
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

fn read(pager: &impl PageReader, id: PageId) -> Result<Node<&[u8]>> {
    Node::read(pager.get(id)?)
}

pub(crate) fn key_is_valid(key: &[u8]) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_SIZE
}

pub(crate) fn val_is_valid(val: &[u8]) -> bool {
    val.len() <= MAX_VAL_SIZE
}

fn find_less_equal(node: &Node<&[u8]>, key: &[u8]) -> Result<usize> {
    match node.find_position(key) {
        Ok(index) => Ok(index),
        Err(0) => Err(Error::Corrupt),
        Err(index) => Ok(index - 1),
    }
}

fn insert_into(
    pager: &mut impl Pager,
    node_id: PageId,
    key: &[u8],
    val: &[u8],
    mode: UpdateMode,
    depth: usize,
) -> Result<Option<NodeAfterInsert>> {
    let node = read(pager, node_id)?;

    if node.node_type() == NodeType::Leaf {
        return Ok(match (node.find_position(key), mode) {
            (Ok(_), UpdateMode::InsertOnly) | (Err(_), UpdateMode::UpdateOnly) => None,
            (Ok(index), _) => Some(NodeAfterInsert {
                node: Node::leaf_update(&node, index, key, val),
                old_val: Some(node.val(index).to_vec()),
            }),
            (Err(index), _) => Some(NodeAfterInsert {
                node: Node::leaf_insert(&node, index, key, val),
                old_val: None,
            }),
        });
    }

    if depth == MAX_HEIGHT {
        return Err(Error::Corrupt);
    }

    let child_index = find_less_equal(&node, key)?;
    let child_id = node.child(child_index);

    let Some(inserted) = insert_into(pager, child_id, key, val, mode, depth + 1)? else {
        return Ok(None);
    };
    let stored = store_split(pager, child_id, &inserted.node)?;
    let node = Node::replace_children(
        &read(pager, node_id)?,
        child_index,
        1,
        &build_child_refs(&stored),
    );

    Ok(Some(NodeAfterInsert {
        node,
        old_val: inserted.old_val,
    }))
}

fn store_split(
    pager: &mut impl Pager,
    old_id: PageId,
    node: &Node<Vec<u8>>,
) -> Result<Vec<(PageId, Node<Vec<u8>>)>> {
    let mut pieces = node.split();

    if pieces.len() == 1 {
        let piece = pieces.remove(0);

        return Ok(vec![(pager.replace(old_id, piece.page())?, piece)]);
    }

    pager.free(old_id)?;

    pieces
        .into_iter()
        .map(|piece| Ok((pager.store(piece.page())?, piece)))
        .collect()
}

fn build_child_refs(stored: &[(PageId, Node<Vec<u8>>)]) -> Vec<ChildRef<'_>> {
    stored
        .iter()
        .map(|(id, piece)| ChildRef {
            id: *id,
            key: piece.key(0),
        })
        .collect()
}

fn remove_from(
    pager: &mut impl Pager,
    node_id: PageId,
    key: &[u8],
    depth: usize,
) -> Result<Option<NodeAfterRemove>> {
    let node = read(pager, node_id)?;

    if node.node_type() == NodeType::Leaf {
        return Ok(node.find_position(key).ok().map(|index| NodeAfterRemove {
            node: Node::leaf_remove(&node, index),
            old_val: node.val(index).to_vec(),
        }));
    }

    if depth == MAX_HEIGHT {
        return Err(Error::Corrupt);
    }

    let child_index = find_less_equal(&node, key)?;
    let child_id = node.child(child_index);
    let only_child = node.key_count() == 1;

    let Some(removed) = remove_from(pager, child_id, key, depth + 1)? else {
        return Ok(None);
    };
    let child = removed.node;
    let old_val = removed.old_val;

    if let Some((left_index, merged)) = merge_with_sibling(pager, node_id, child_index, &child)? {
        let node = store_merged(pager, node_id, left_index, &merged)?;

        return Ok(Some(NodeAfterRemove { node, old_val }));
    }

    if child.key_count() == 0 {
        if !only_child {
            return Err(Error::Corrupt);
        }

        pager.free(child_id)?;
        return Ok(Some(NodeAfterRemove {
            node: Node::internal(&[]),
            old_val,
        }));
    }

    let stored = store_split(pager, child_id, &child)?;
    let node = Node::replace_children(
        &read(pager, node_id)?,
        child_index,
        1,
        &build_child_refs(&stored),
    );

    Ok(Some(NodeAfterRemove { node, old_val }))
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

        if can_merge(&left, updated)? {
            return Ok(Some((index - 1, Node::merge(&left, updated))));
        }
    }

    if index + 1 < parent.key_count() {
        let right = read(pager, parent.child(index + 1))?;

        if can_merge(updated, &right)? {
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

    let child = ChildRef {
        id: pager.store(merged.page())?,
        key: merged.key(0),
    };

    Ok(Node::replace_children(
        &read(pager, parent_id)?,
        left_index,
        2,
        &[child],
    ))
}

fn can_merge(left: &Node<impl AsRef<[u8]>>, right: &Node<impl AsRef<[u8]>>) -> Result<bool> {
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
        Entry, NUMBERED_ENTRY_COUNT, assert_get, assert_tree_empty, assert_tree_matches,
        build_long_key, build_val_of_size, insert_numbered_entries, measure_tree_height,
        store_internal, store_leaf, store_self_pointing_page,
    };

    const LONG_ENTRY_COUNT: usize = 60;

    #[test]
    fn create_should_make_empty_tree() {
        let mut memory = MemoryPager::new();

        let tree = BTree::create(&mut memory).unwrap();

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn get_should_fail_on_pointer_cycle() {
        let mut memory = MemoryPager::new();
        let tree = BTree::open(store_self_pointing_page(&mut memory));

        assert!(matches!(tree.get(&memory, b"a"), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_fail_when_first_internal_key_is_not_smallest() {
        let mut memory = MemoryPager::new();
        let leaf = BTree::create(&mut memory).unwrap().root();
        let root = memory
            .store(
                Node::internal(&[ChildRef {
                    id: leaf,
                    key: b"m",
                }])
                .page(),
            )
            .unwrap();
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

        assert!(matches!(
            tree.get(&memory, &[0; MAX_KEY_SIZE + 1]),
            Err(Error::KeyInvalid)
        ));
    }

    #[test]
    fn get_should_return_none_for_key_before_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"b", b"2", UpdateMode::Upsert)
            .unwrap();

        assert_eq!(tree.get(&memory, b"a").unwrap(), None);
    }

    #[test]
    fn get_should_return_none_for_key_after_all() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"b", b"2", UpdateMode::Upsert)
            .unwrap();

        assert_eq!(tree.get(&memory, b"c").unwrap(), None);
    }

    #[test]
    fn insert_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(
            tree.insert(&mut memory, b"", b"1", UpdateMode::Upsert),
            Err(Error::KeyInvalid)
        ));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(
            tree.insert(
                &mut memory,
                &[0; MAX_KEY_SIZE + 1],
                b"1",
                UpdateMode::Upsert
            ),
            Err(Error::KeyInvalid)
        ));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_reject_too_long_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(
            tree.insert(
                &mut memory,
                b"a",
                &[0; MAX_VAL_SIZE + 1],
                UpdateMode::Upsert
            ),
            Err(Error::ValInvalid)
        ));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_skip_existing_key_in_insert_only_mode() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();
        let root = tree.root();

        let outcome = tree
            .insert(&mut memory, b"a", b"2", UpdateMode::InsertOnly)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(tree.root(), root);
        assert_tree_matches(&tree, &memory, &[Entry::new(b"a", b"1")]);
    }

    #[test]
    fn insert_should_skip_missing_key_in_update_only_mode() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let root = tree.root();

        let outcome = tree
            .insert(&mut memory, b"a", b"1", UpdateMode::UpdateOnly)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(tree.root(), root);
        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn insert_should_skip_missing_key_in_update_only_mode_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        let root = tree.root();

        let outcome = tree
            .insert(&mut memory, b"key00500x", b"1", UpdateMode::UpdateOnly)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Skipped);
        assert_eq!(tree.root(), root);
        assert_tree_matches(&tree, &memory, &numbered_entries);
    }

    #[test]
    fn insert_should_add_missing_key_in_insert_only_mode() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        let outcome = tree
            .insert(&mut memory, b"a", b"1", UpdateMode::InsertOnly)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Inserted);
        assert_get(&tree, &memory, "a", "1");
    }

    #[test]
    fn insert_should_update_existing_key_in_update_only_mode() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        let outcome = tree
            .insert(&mut memory, b"a", b"2", UpdateMode::UpdateOnly)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Updated(b"1".to_vec()));
        assert_get(&tree, &memory, "a", "2");
    }

    #[test]
    fn insert_should_return_old_value_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        assert!(measure_tree_height(&tree, &memory) >= 2);
        let entry = &numbered_entries[500];

        let outcome = tree
            .insert(&mut memory, &entry.key, b"updated", UpdateMode::Upsert)
            .unwrap();

        assert_eq!(outcome, InsertOutcome::Updated(entry.val.clone()));
    }

    #[test]
    fn insert_should_store_first_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        assert_get(&tree, &memory, "a", "1");
    }

    #[test]
    fn insert_should_store_keys_in_any_order() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        tree.insert(&mut memory, b"b", b"2", UpdateMode::Upsert)
            .unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();
        tree.insert(&mut memory, b"c", b"3", UpdateMode::Upsert)
            .unwrap();

        assert_get(&tree, &memory, "a", "1");
        assert_get(&tree, &memory, "b", "2");
        assert_get(&tree, &memory, "c", "3");
    }

    #[test]
    fn insert_should_update_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        tree.insert(&mut memory, b"a", b"updated", UpdateMode::Upsert)
            .unwrap();

        assert_get(&tree, &memory, "a", "updated");
    }

    #[test]
    fn insert_should_not_duplicate_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        tree.insert(&mut memory, b"a", b"updated", UpdateMode::Upsert)
            .unwrap();

        assert_eq!(read(&memory, tree.root).unwrap().key_count(), 2);
    }

    #[test]
    fn insert_should_store_max_size_key_and_value() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let entry = Entry::new(&build_long_key(1), build_val_of_size(MAX_VAL_SIZE));

        tree.insert(&mut memory, &entry.key, &entry.val, UpdateMode::Upsert)
            .unwrap();

        assert_tree_matches(&tree, &memory, &[entry]);
    }

    #[test]
    fn insert_should_store_large_values() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        for i in 0..20 {
            tree.insert(
                &mut memory,
                format!("big{i:02}").as_bytes(),
                build_val_of_size(MAX_VAL_SIZE),
                UpdateMode::Upsert,
            )
            .unwrap();
        }

        for i in 0..20 {
            assert_eq!(
                tree.get(&memory, format!("big{i:02}").as_bytes())
                    .unwrap()
                    .unwrap()
                    .len(),
                MAX_VAL_SIZE
            );
        }
    }

    #[test]
    fn insert_should_split_when_update_grows_value() {
        let expected = [
            Entry::new(b"a", build_val_of_size(2000)),
            Entry::new(b"b", build_val_of_size(3000)),
        ];
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(
            &mut memory,
            b"a",
            build_val_of_size(2000),
            UpdateMode::Upsert,
        )
        .unwrap();
        tree.insert(&mut memory, b"b", build_val_of_size(10), UpdateMode::Upsert)
            .unwrap();
        assert_eq!(
            read(&memory, tree.root).unwrap().node_type(),
            NodeType::Leaf
        );

        tree.insert(
            &mut memory,
            b"b",
            build_val_of_size(3000),
            UpdateMode::Upsert,
        )
        .unwrap();

        assert_eq!(
            read(&memory, tree.root).unwrap().node_type(),
            NodeType::Internal
        );
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn insert_should_split_leaf_in_three() {
        let expected = [
            Entry::new(b"a", build_val_of_size(2000)),
            Entry::new(b"b", build_val_of_size(3000)),
            Entry::new(b"c", build_val_of_size(2000)),
        ];
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(
            &mut memory,
            b"a",
            build_val_of_size(2000),
            UpdateMode::Upsert,
        )
        .unwrap();
        tree.insert(
            &mut memory,
            b"c",
            build_val_of_size(2000),
            UpdateMode::Upsert,
        )
        .unwrap();

        tree.insert(
            &mut memory,
            b"b",
            build_val_of_size(3000),
            UpdateMode::Upsert,
        )
        .unwrap();

        let root = read(&memory, tree.root).unwrap();
        assert_eq!(root.node_type(), NodeType::Internal);
        assert_eq!(root.key_count(), 3);
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn insert_should_grow_root_into_internal_node() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        insert_numbered_entries(&mut tree, &mut memory);

        assert_eq!(
            read(&memory, tree.root).unwrap().node_type(),
            NodeType::Internal
        );
    }

    #[test]
    fn insert_should_keep_all_keys_after_growing() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);

        for entry in &numbered_entries {
            assert_eq!(
                tree.get(&memory, &entry.key).unwrap(),
                Some(entry.val.as_slice())
            );
        }
    }

    #[test]
    fn insert_should_grow_tree_to_height_three() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        let long_entries = insert_long_keys(&mut tree, &mut memory);

        assert!(measure_tree_height(&tree, &memory) >= 3);
        assert_tree_matches(&tree, &memory, &long_entries);
    }

    #[test]
    fn remove_should_reject_empty_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(
            tree.remove(&mut memory, b""),
            Err(Error::KeyInvalid)
        ));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn remove_should_reject_too_long_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        assert!(matches!(
            tree.remove(&mut memory, &[0; MAX_KEY_SIZE + 1]),
            Err(Error::KeyInvalid)
        ));

        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn remove_should_skip_missing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        let outcome = tree.remove(&mut memory, b"z").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_tree_matches(&tree, &memory, &[Entry::new(b"a", b"1")]);
    }

    #[test]
    fn remove_should_skip_key_between_keys_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        assert!(measure_tree_height(&tree, &memory) >= 2);

        let outcome = tree.remove(&mut memory, b"key00500x").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_tree_matches(&tree, &memory, &numbered_entries);
    }

    #[test]
    fn remove_should_skip_key_after_all_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        assert!(measure_tree_height(&tree, &memory) >= 2);

        let outcome = tree.remove(&mut memory, b"zzz").unwrap();

        assert_eq!(outcome, RemoveOutcome::Skipped);
        assert_tree_matches(&tree, &memory, &numbered_entries);
    }

    #[test]
    fn remove_should_return_old_value_of_existing_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();

        let outcome = tree.remove(&mut memory, b"a").unwrap();

        assert_eq!(outcome, RemoveOutcome::Removed(b"1".to_vec()));
        assert_tree_empty(&tree, &memory);
    }

    #[test]
    fn remove_should_return_old_value_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        assert!(measure_tree_height(&tree, &memory) >= 2);
        let entry = &numbered_entries[500];

        let outcome = tree.remove(&mut memory, &entry.key).unwrap();

        assert_eq!(outcome, RemoveOutcome::Removed(entry.val.clone()));
    }

    #[test]
    fn remove_should_remove_only_given_key() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        tree.insert(&mut memory, b"a", b"1", UpdateMode::Upsert)
            .unwrap();
        tree.insert(&mut memory, b"b", b"2", UpdateMode::Upsert)
            .unwrap();
        tree.insert(&mut memory, b"c", b"3", UpdateMode::Upsert)
            .unwrap();

        tree.remove(&mut memory, b"b").unwrap();

        assert_tree_matches(
            &tree,
            &memory,
            &[Entry::new(b"a", b"1"), Entry::new(b"c", b"3")],
        );
    }

    #[test]
    fn remove_should_remove_first_key_of_leaf() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let mut expected = insert_numbered_entries(&mut tree, &mut memory);
        let root = read(&memory, tree.root).unwrap();
        let first_key = read(&memory, root.child(1)).unwrap().key(0).to_vec();
        let index = expected
            .iter()
            .position(|entry| entry.key == first_key)
            .unwrap();
        expected.remove(index);

        tree.remove(&mut memory, &first_key).unwrap();

        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn remove_should_let_key_be_inserted_again() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        tree.remove(&mut memory, &numbered_entries[1000].key)
            .unwrap();

        tree.insert(
            &mut memory,
            &numbered_entries[1000].key,
            &numbered_entries[1000].val,
            UpdateMode::Upsert,
        )
        .unwrap();

        assert_tree_matches(&tree, &memory, &numbered_entries);
    }

    #[test]
    fn remove_should_leave_empty_tree_after_removing_all_keys() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        assert_eq!(
            read(&memory, tree.root).unwrap().node_type(),
            NodeType::Internal
        );

        for entry in &numbered_entries {
            tree.remove(&mut memory, &entry.key).unwrap();
        }

        assert_tree_empty(&tree, &memory);
        assert_tree_matches(&tree, &memory, &[]);
    }

    #[test]
    fn remove_should_keep_remaining_keys_when_removing_descending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);

        remove_descending(
            &mut tree,
            &mut memory,
            &numbered_entries[NUMBERED_ENTRY_COUNT / 2..],
        );

        assert_tree_matches(
            &tree,
            &memory,
            &numbered_entries[..NUMBERED_ENTRY_COUNT / 2],
        );
    }

    #[test]
    fn remove_should_shrink_tree_when_removing_all_descending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);

        remove_descending(&mut tree, &mut memory, &numbered_entries);

        assert_eq!(measure_tree_height(&tree, &memory), 1);
        assert_tree_matches(&tree, &memory, &[]);
    }

    #[test]
    fn remove_should_keep_remaining_long_keys_when_removing_ascending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let long_entries = insert_long_keys(&mut tree, &mut memory);

        remove_ascending(
            &mut tree,
            &mut memory,
            &long_entries[..LONG_ENTRY_COUNT / 2],
        );

        assert_tree_matches(&tree, &memory, &long_entries[LONG_ENTRY_COUNT / 2..]);
    }

    #[test]
    fn remove_should_shrink_tree_when_removing_all_long_keys_ascending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let long_entries = insert_long_keys(&mut tree, &mut memory);

        remove_ascending(&mut tree, &mut memory, &long_entries);

        assert_eq!(measure_tree_height(&tree, &memory), 1);
        assert_tree_matches(&tree, &memory, &[]);
    }

    #[test]
    fn remove_should_keep_remaining_long_keys_when_removing_descending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let long_entries = insert_long_keys(&mut tree, &mut memory);

        remove_descending(
            &mut tree,
            &mut memory,
            &long_entries[LONG_ENTRY_COUNT / 2..],
        );

        assert_tree_matches(&tree, &memory, &long_entries[..LONG_ENTRY_COUNT / 2]);
    }

    #[test]
    fn remove_should_shrink_tree_when_removing_all_long_keys_descending() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let long_entries = insert_long_keys(&mut tree, &mut memory);

        remove_descending(&mut tree, &mut memory, &long_entries);

        assert_eq!(measure_tree_height(&tree, &memory), 1);
        assert_tree_matches(&tree, &memory, &[]);
    }

    #[test]
    fn remove_should_shrink_two_levels_when_only_child_empties() {
        let mut memory = MemoryPager::new();
        let sentinel = store_sentinel_leaf(&mut memory);
        let left = store_internal(&mut memory, &[sentinel]);
        let only_child = store_leaf(&mut memory, &[Entry::new(b"m", b"1")]);
        let right = store_internal(&mut memory, &[only_child]);
        let mut tree = BTree {
            root: store_internal(&mut memory, &[left, right]),
        };

        tree.remove(&mut memory, b"m").unwrap();

        assert_eq!(measure_tree_height(&tree, &memory), 1);
        assert_tree_matches(&tree, &memory, &[]);
    }

    #[test]
    fn remove_should_keep_middle_child_between_full_siblings() {
        let left = [
            Entry::new(b"", b""),
            Entry::new(b"a", build_val_of_size(3000)),
            Entry::new(b"a2", build_val_of_size(200)),
        ];
        let middle = [
            Entry::new(b"b", build_val_of_size(900)),
            Entry::new(b"b2", build_val_of_size(10)),
        ];
        let right = [
            Entry::new(b"c", build_val_of_size(3000)),
            Entry::new(b"c2", build_val_of_size(200)),
        ];
        let expected = [
            Entry::new(b"a", build_val_of_size(3000)),
            Entry::new(b"a2", build_val_of_size(200)),
            Entry::new(b"b", build_val_of_size(900)),
            Entry::new(b"c", build_val_of_size(3000)),
            Entry::new(b"c2", build_val_of_size(200)),
        ];
        let mut memory = MemoryPager::new();
        let leaves = [
            store_leaf(&mut memory, &left),
            store_leaf(&mut memory, &middle),
            store_leaf(&mut memory, &right),
        ];
        let mut tree = BTree {
            root: store_internal(&mut memory, &leaves),
        };

        tree.remove(&mut memory, b"b2").unwrap();

        assert_eq!(read(&memory, tree.root).unwrap().key_count(), 3);
        assert_tree_matches(&tree, &memory, &expected);
    }

    #[test]
    fn remove_should_keep_last_child_next_to_full_left_sibling() {
        let left = [
            Entry::new(b"", b""),
            Entry::new(b"a", build_val_of_size(3000)),
            Entry::new(b"a2", build_val_of_size(200)),
        ];
        let last = [
            Entry::new(b"b", build_val_of_size(900)),
            Entry::new(b"b2", build_val_of_size(10)),
        ];
        let expected = [
            Entry::new(b"a", build_val_of_size(3000)),
            Entry::new(b"a2", build_val_of_size(200)),
            Entry::new(b"b", build_val_of_size(900)),
        ];
        let mut memory = MemoryPager::new();
        let leaves = [
            store_leaf(&mut memory, &left),
            store_leaf(&mut memory, &last),
        ];
        let mut tree = BTree {
            root: store_internal(&mut memory, &leaves),
        };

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
        let mut tree = BTree {
            root: store_internal(&mut memory, &[left, right]),
        };

        tree.remove(&mut memory, b"00001").unwrap();

        assert_eq!(measure_tree_height(&tree, &memory), 3);
        assert_eq!(read(&memory, tree.root).unwrap().key_count(), 3);
        assert_tree_matches(&tree, &memory, &growing);
    }

    #[test]
    fn remove_should_split_root_when_parent_key_grows() {
        let mut memory = MemoryPager::new();
        let mut leaves = vec![store_sentinel_leaf(&mut memory)];
        let (growing_leaves, growing) = store_growing_key_leaves(&mut memory);
        leaves.extend(growing_leaves);
        let mut tree = BTree {
            root: store_internal(&mut memory, &leaves),
        };

        assert_eq!(measure_tree_height(&tree, &memory), 2);

        tree.remove(&mut memory, b"00001").unwrap();

        assert_eq!(measure_tree_height(&tree, &memory), 3);
        assert_tree_matches(&tree, &memory, &growing);
    }

    fn insert_long_keys(tree: &mut BTree, memory: &mut MemoryPager) -> Vec<Entry> {
        let long_entries: Vec<Entry> = (0..LONG_ENTRY_COUNT)
            .map(|i| Entry::new(&build_long_key(i), b""))
            .collect();

        for entry in &long_entries {
            tree.insert(memory, &entry.key, &entry.val, UpdateMode::Upsert)
                .unwrap();
        }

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
        let mut growing: Vec<Entry> = (1..=5)
            .map(|i| Entry::new(&build_long_key(i), b""))
            .collect();
        growing[0].val = build_val_of_size(100).to_vec();

        let mut leaves = vec![store_leaf(
            memory,
            &[
                Entry::new(b"00001", b"1"),
                Entry::new(&growing[0].key, &growing[0].val),
            ],
        )];

        for entry in &growing[1..] {
            leaves.push(store_leaf(memory, std::slice::from_ref(entry)));
        }

        (leaves, growing)
    }

    fn store_sentinel_leaf(memory: &mut MemoryPager) -> PageId {
        store_leaf(memory, &[Entry::new(b"", b"")])
    }
}
