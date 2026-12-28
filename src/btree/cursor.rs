use super::{BTree, MAX_HEIGHT, find_less_equal, key_is_valid, read};
use crate::error::{Error, Result};
use crate::node::{Node, NodeType};
use crate::pager::PageReader;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

pub(crate) struct BTreeCursor<'p, P: PageReader> {
    pager: &'p P,
    path: Vec<Node<&'p [u8]>>,
    positions: Vec<usize>,
}

impl BTree {
    pub(crate) fn seek<'p, P: PageReader>(
        &self,
        pager: &'p P,
        key: &[u8],
        comparison: Comparison,
    ) -> Result<BTreeCursor<'p, P>> {
        if !key_is_valid(key) {
            return Err(Error::KeyInvalid);
        }

        let mut cursor = BTreeCursor::seek_less_equal(pager, self, key)?;
        let found_key = cursor.current().map(|(found_key, _)| found_key);

        match comparison {
            Comparison::LessEqual => {}
            Comparison::Less => {
                if found_key == Some(key) {
                    cursor.move_prev()?;
                }
            }
            Comparison::GreaterEqual => {
                if found_key.is_none_or(|found_key| found_key < key) {
                    cursor.move_next()?;
                }
            }
            Comparison::Greater => {
                if found_key.is_none_or(|found_key| found_key <= key) {
                    cursor.move_next()?;
                }
            }
        }

        Ok(cursor)
    }
}

impl<'p, P: PageReader> BTreeCursor<'p, P> {
    pub fn current(&self) -> Option<(&'p [u8], &'p [u8])> {
        let leaf = self.leaf();
        let position = self.leaf_position();

        if position >= leaf.key_count() || leaf.key(position).is_empty() {
            return None;
        }

        Some((leaf.into_key(position), leaf.into_val(position)))
    }

    pub fn move_next(&mut self) -> Result<()> {
        let mut level = self.path.len() - 1;

        while self.positions[level] + 1 >= self.path[level].key_count() {
            if level == 0 {
                *self.positions.last_mut().unwrap() = self.leaf().key_count();
                return Ok(());
            }

            level -= 1;
        }

        self.positions[level] += 1;

        for child_level in level + 1..self.path.len() {
            let child = self.read_child(child_level)?;

            self.path[child_level] = child;
            self.positions[child_level] = 0;
        }

        Ok(())
    }

    pub fn move_prev(&mut self) -> Result<()> {
        let mut level = self.path.len() - 1;

        while self.positions[level] == 0 {
            if level == 0 {
                return Ok(());
            }

            level -= 1;
        }

        self.positions[level] -= 1;

        for child_level in level + 1..self.path.len() {
            let child = self.read_child(child_level)?;

            self.path[child_level] = child;
            self.positions[child_level] = child.key_count() - 1;
        }

        Ok(())
    }

    fn seek_less_equal(pager: &'p P, tree: &BTree, key: &[u8]) -> Result<BTreeCursor<'p, P>> {
        let mut cursor = BTreeCursor {
            pager,
            path: Vec::new(),
            positions: Vec::new(),
        };
        let mut node = read(pager, tree.root())?;

        for _ in 0..MAX_HEIGHT {
            let position = find_less_equal(&node, key)?;

            cursor.path.push(node);
            cursor.positions.push(position);

            if node.node_type() == NodeType::Leaf {
                return Ok(cursor);
            }

            node = read(pager, node.child(position))?;
        }

        Err(Error::Corrupt)
    }

    fn read_child(&self, level: usize) -> Result<Node<&'p [u8]>> {
        let parent = self.path[level - 1];
        let child = read(self.pager, parent.child(self.positions[level - 1]))?;
        let is_leaf_level = level == self.path.len() - 1;

        if (child.node_type() == NodeType::Leaf) != is_leaf_level || child.key_count() == 0 {
            return Err(Error::Corrupt);
        }

        Ok(child)
    }

    fn leaf(&self) -> Node<&'p [u8]> {
        *self.path.last().unwrap()
    }

    fn leaf_position(&self) -> usize {
        *self.positions.last().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btree::UpdateMode;
    use crate::pager::memory::MemoryPager;
    use crate::test_helpers::{
        Entry, insert_numbered_entries, store_internal, store_leaf, store_self_pointing_page,
    };

    #[test]
    fn move_next_should_fail_when_leaves_are_at_different_depths() {
        let mut memory = MemoryPager::new();
        let shallow_leaf = store_leaf(&mut memory, &[Entry::new(b"", b""), Entry::new(b"b", b"")]);
        let deep_leaf = store_leaf(&mut memory, &[Entry::new(b"d", b"")]);
        let deep_internal = store_internal(&mut memory, &[deep_leaf]);
        let root = store_internal(&mut memory, &[shallow_leaf, deep_internal]);
        let tree = BTree::open(root);
        let mut cursor = tree.seek(&memory, b"b", Comparison::GreaterEqual).unwrap();

        assert!(matches!(cursor.move_next(), Err(Error::Corrupt)));
    }

    #[test]
    fn move_next_should_stay_after_last() {
        let (tree, memory) = build_three_key_tree();
        let mut cursor = tree.seek(&memory, b"f", Comparison::Greater).unwrap();

        cursor.move_next().unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn move_next_should_reach_first_key_from_start() {
        let (tree, memory) = build_three_key_tree();
        let mut cursor = tree.seek(&memory, b"a", Comparison::LessEqual).unwrap();

        cursor.move_next().unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"b"[..]));
    }

    #[test]
    fn move_next_should_visit_all_keys_in_order_across_leaves() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        let mut cursor = tree.seek(&memory, b"a", Comparison::GreaterEqual).unwrap();
        let mut visited = Vec::new();

        while let Some((key, val)) = cursor.current() {
            visited.push(Entry::new(key, val));
            cursor.move_next().unwrap();
        }

        assert_eq!(collect_keys(&visited), collect_keys(&numbered_entries));
    }

    #[test]
    fn move_prev_should_stay_before_first() {
        let (tree, memory) = build_three_key_tree();
        let mut cursor = tree.seek(&memory, b"a", Comparison::LessEqual).unwrap();

        cursor.move_prev().unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn move_prev_should_reach_last_key_from_end() {
        let (tree, memory) = build_three_key_tree();
        let mut cursor = tree.seek(&memory, b"f", Comparison::Greater).unwrap();

        cursor.move_prev().unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"f"[..]));
    }

    #[test]
    fn move_prev_should_visit_all_keys_in_reverse_order_across_leaves() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);
        let mut cursor = tree.seek(&memory, b"z", Comparison::LessEqual).unwrap();
        let mut visited = Vec::new();

        while let Some((key, val)) = cursor.current() {
            visited.push(Entry::new(key, val));
            cursor.move_prev().unwrap();
        }

        visited.reverse();
        assert_eq!(collect_keys(&visited), collect_keys(&numbered_entries));
    }

    #[test]
    fn seek_should_reject_empty_key() {
        let (tree, memory) = build_three_key_tree();

        assert!(matches!(
            tree.seek(&memory, b"", Comparison::GreaterEqual),
            Err(Error::KeyInvalid)
        ));
    }

    #[test]
    fn seek_should_fail_on_pointer_cycle() {
        let mut memory = MemoryPager::new();
        let tree = BTree::open(store_self_pointing_page(&mut memory));

        assert!(matches!(
            tree.seek(&memory, b"a", Comparison::GreaterEqual),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn seek_should_find_nothing_in_empty_tree() {
        let mut memory = MemoryPager::new();
        let tree = BTree::create(&mut memory).unwrap();

        let cursor = tree.seek(&memory, b"a", Comparison::GreaterEqual).unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn seek_should_find_equal_key_for_less_equal() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"d", Comparison::LessEqual).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"d"[..]));
    }

    #[test]
    fn seek_should_find_smaller_key_for_less_equal() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"e", Comparison::LessEqual).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"d"[..]));
    }

    #[test]
    fn seek_should_find_nothing_for_less_equal_before_all() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"a", Comparison::LessEqual).unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn seek_should_skip_equal_key_for_less() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"d", Comparison::Less).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"b"[..]));
    }

    #[test]
    fn seek_should_find_nothing_for_less_than_first() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"b", Comparison::Less).unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn seek_should_find_equal_key_for_greater_equal() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"d", Comparison::GreaterEqual).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"d"[..]));
    }

    #[test]
    fn seek_should_find_larger_key_for_greater_equal() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"c", Comparison::GreaterEqual).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"d"[..]));
    }

    #[test]
    fn seek_should_find_first_key_for_greater_equal_before_all() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"a", Comparison::GreaterEqual).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"b"[..]));
    }

    #[test]
    fn seek_should_find_nothing_for_greater_equal_after_all() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"g", Comparison::GreaterEqual).unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn seek_should_skip_equal_key_for_greater() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"d", Comparison::Greater).unwrap();

        assert_eq!(read_current_key(&cursor), Some(&b"f"[..]));
    }

    #[test]
    fn seek_should_find_nothing_for_greater_than_last() {
        let (tree, memory) = build_three_key_tree();

        let cursor = tree.seek(&memory, b"f", Comparison::Greater).unwrap();

        assert_eq!(cursor.current(), None);
    }

    #[test]
    fn seek_should_find_key_in_deep_tree() {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();
        let numbered_entries = insert_numbered_entries(&mut tree, &mut memory);

        let cursor = tree
            .seek(&memory, b"key01000", Comparison::GreaterEqual)
            .unwrap();

        let entry = &numbered_entries[1000];
        assert_eq!(
            cursor.current(),
            Some((entry.key.as_slice(), entry.val.as_slice()))
        );
    }

    fn build_three_key_tree() -> (BTree, MemoryPager) {
        let mut memory = MemoryPager::new();
        let mut tree = BTree::create(&mut memory).unwrap();

        for key in [b"b", b"d", b"f"] {
            tree.insert(&mut memory, key, b"", UpdateMode::Upsert)
                .unwrap();
        }

        (tree, memory)
    }

    fn read_current_key<'p>(cursor: &BTreeCursor<'p, MemoryPager>) -> Option<&'p [u8]> {
        cursor.current().map(|(key, _)| key)
    }

    fn collect_keys(entries: &[Entry]) -> Vec<&[u8]> {
        entries.iter().map(|entry| entry.key.as_slice()).collect()
    }
}
