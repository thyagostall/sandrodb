use crate::error::{Error, Result};
use crate::pager::PageId;

pub const PAGE_SIZE: usize = 4096;
pub const MAX_KEY_SIZE: usize = 1000;
pub const MAX_VAL_SIZE: usize = 3000;

pub type Page = [u8; PAGE_SIZE];

const TYPE_POS: usize = 0;
const KEY_COUNT_POS: usize = 2;

const KV_KEY_LEN_POS: usize = 0;
const KV_VAL_LEN_POS: usize = 2;

pub const HEADER_SIZE: usize = 4;
const POINTER_SIZE: usize = 8;
const OFFSET_SIZE: usize = 2;
const KV_SIZES_SIZE: usize = 4;

const _: () = assert!(
    HEADER_SIZE + POINTER_SIZE + OFFSET_SIZE + KV_SIZES_SIZE + MAX_KEY_SIZE + MAX_VAL_SIZE
        <= PAGE_SIZE,
    "a node with one max-size key-value must fit in a page"
);

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[repr(u16)]
pub enum NodeType {
    Internal = 1,
    Leaf = 2,
}

impl TryFrom<u16> for NodeType {
    type Error = Error;

    fn try_from(raw: u16) -> Result<NodeType> {
        match raw {
            1 => Ok(NodeType::Internal),
            2 => Ok(NodeType::Leaf),
            _ => Err(Error::Corrupt),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Node<B> {
    data: B,
}

pub struct ChildRef<'a> {
    pub id: PageId,
    pub key: &'a [u8],
}

impl<B: AsRef<[u8]>> Node<B> {
    pub fn node_type(&self) -> NodeType {
        NodeType::try_from(self.read_u16(TYPE_POS))
            .expect("node type is checked when the node is read")
    }

    pub fn key_count(&self) -> usize {
        usize::from(self.read_u16(KEY_COUNT_POS))
    }

    pub fn child(&self, i: usize) -> PageId {
        assert_eq!(self.node_type(), NodeType::Internal);

        PageId::new(self.ptr(i))
    }

    fn ptr(&self, i: usize) -> u64 {
        assert!(i < self.key_count());

        self.read_u64(HEADER_SIZE + POINTER_SIZE * i)
    }

    pub fn key(&self, i: usize) -> &[u8] {
        let (key_start, key_len, _) = self.kv_layout(i);

        &self.bytes()[key_start..key_start + key_len]
    }

    pub fn val(&self, i: usize) -> &[u8] {
        let (key_start, key_len, val_len) = self.kv_layout(i);
        let val_start = key_start + key_len;

        &self.bytes()[val_start..val_start + val_len]
    }

    pub fn size(&self) -> usize {
        self.kv_pos(self.key_count())
    }

    pub fn find_position(&self, key: &[u8]) -> std::result::Result<usize, usize> {
        for i in 0..self.key_count() {
            let existing = self.key(i);

            if existing == key {
                return Ok(i);
            }

            if existing > key {
                return Err(i);
            }
        }

        Err(self.key_count())
    }

    pub fn split(&self) -> Vec<Node<Vec<u8>>> {
        let count = self.key_count();

        if self.range_size(0, count) <= PAGE_SIZE {
            return vec![self.build_from_range(0, count)];
        }

        let right_start = self.find_split_point(0, count);

        if self.range_size(0, right_start) <= PAGE_SIZE {
            return vec![
                self.build_from_range(0, right_start),
                self.build_from_range(right_start, count),
            ];
        }

        let middle_start = self.find_split_point(0, right_start);

        vec![
            self.build_from_range(0, middle_start),
            self.build_from_range(middle_start, right_start),
            self.build_from_range(right_start, count),
        ]
    }

    fn find_split_point(&self, from: usize, to: usize) -> usize {
        let mut split = from + (to - from) / 2;

        while self.range_size(from, split) > PAGE_SIZE {
            split -= 1;
        }
        assert!(split > from);

        while self.range_size(split, to) > PAGE_SIZE {
            split += 1;
        }
        assert!(split < to);

        split
    }

    fn build_from_range(&self, from: usize, to: usize) -> Node<Vec<u8>> {
        assert!(self.range_size(from, to) <= PAGE_SIZE);

        let mut new = Node::empty(self.node_type(), to - from, PAGE_SIZE);

        new.copy_entries(0, self, from, to - from);
        new
    }

    fn range_size(&self, from: usize, to: usize) -> usize {
        HEADER_SIZE + (POINTER_SIZE + OFFSET_SIZE) * (to - from) + self.offset(to)
            - self.offset(from)
    }

    fn kv_layout(&self, i: usize) -> (usize, usize, usize) {
        assert!(i < self.key_count());

        let kv = self.kv_pos(i);
        let key_len = usize::from(self.read_u16(kv + KV_KEY_LEN_POS));
        let val_len = usize::from(self.read_u16(kv + KV_VAL_LEN_POS));

        (kv + KV_SIZES_SIZE, key_len, val_len)
    }

    fn kv_pos(&self, i: usize) -> usize {
        HEADER_SIZE + (POINTER_SIZE + OFFSET_SIZE) * self.key_count() + self.offset(i)
    }

    fn offset(&self, i: usize) -> usize {
        if i == 0 {
            return 0;
        }

        usize::from(self.read_u16(self.offset_pos(i)))
    }

    fn offset_pos(&self, i: usize) -> usize {
        assert!(1 <= i && i <= self.key_count());

        HEADER_SIZE + POINTER_SIZE * self.key_count() + OFFSET_SIZE * (i - 1)
    }

    fn is_valid(&self) -> bool {
        let len = self.bytes().len();

        if len < HEADER_SIZE {
            return false;
        }

        let Ok(node_type) = NodeType::try_from(self.read_u16(TYPE_POS)) else {
            return false;
        };
        let is_internal = node_type == NodeType::Internal;

        let count = self.key_count();
        let kvs_start = HEADER_SIZE + (POINTER_SIZE + OFFSET_SIZE) * count;
        let mut offset = 0;

        if kvs_start > len {
            return false;
        }

        for i in 0..count {
            let kv = kvs_start + offset;

            if kv + KV_SIZES_SIZE > len {
                return false;
            }

            let key_len = usize::from(self.read_u16(kv + KV_KEY_LEN_POS));
            let val_len = usize::from(self.read_u16(kv + KV_VAL_LEN_POS));
            offset += KV_SIZES_SIZE + key_len + val_len;

            let entry_fits = kvs_start + offset <= len && self.offset(i + 1) == offset;
            let child_valid = !is_internal || self.ptr(i) != 0;

            if !entry_fits || !child_valid {
                return false;
            }
        }

        true
    }

    fn read_u16(&self, pos: usize) -> u16 {
        u16::from_le_bytes([self.bytes()[pos], self.bytes()[pos + 1]])
    }

    fn read_u64(&self, pos: usize) -> u64 {
        u64::from_le_bytes(*self.bytes()[pos..].first_chunk().unwrap())
    }

    fn bytes(&self) -> &[u8] {
        self.data.as_ref()
    }
}

impl<'a> Node<&'a [u8]> {
    pub fn read(data: &'a [u8]) -> Result<Node<&'a [u8]>> {
        let node = Node { data };

        if !node.is_valid() {
            return Err(Error::Corrupt);
        }

        Ok(node)
    }

    pub fn into_key(self, i: usize) -> &'a [u8] {
        let (key_start, key_len, _) = self.kv_layout(i);

        &self.data[key_start..key_start + key_len]
    }

    pub fn into_val(self, i: usize) -> &'a [u8] {
        let (key_start, key_len, val_len) = self.kv_layout(i);
        let val_start = key_start + key_len;

        &self.data[val_start..val_start + val_len]
    }
}

impl Node<Vec<u8>> {
    pub fn leaf(entries: &[(&[u8], &[u8])]) -> Node<Vec<u8>> {
        let mut new = Node::empty(NodeType::Leaf, entries.len(), PAGE_SIZE);

        for (i, (key, val)) in entries.iter().enumerate() {
            new.set_entry(i, 0, key, val);
        }

        new
    }

    pub fn internal(children: &[ChildRef]) -> Node<Vec<u8>> {
        let mut new = Node::empty(NodeType::Internal, children.len(), PAGE_SIZE);

        for (i, child) in children.iter().enumerate() {
            new.set_entry(i, child.id.raw(), child.key, &[]);
        }

        new
    }

    pub fn leaf_insert(
        old: &Node<impl AsRef<[u8]>>,
        i: usize,
        key: &[u8],
        val: &[u8],
    ) -> Node<Vec<u8>> {
        let old_count = old.key_count();
        assert!(i <= old_count);

        let mut new = Node::empty(NodeType::Leaf, old_count + 1, 2 * PAGE_SIZE);

        new.copy_entries(0, old, 0, i);
        new.set_entry(i, 0, key, val);
        new.copy_entries(i + 1, old, i, old_count - i);
        new
    }

    pub fn leaf_update(
        old: &Node<impl AsRef<[u8]>>,
        i: usize,
        key: &[u8],
        val: &[u8],
    ) -> Node<Vec<u8>> {
        let old_count = old.key_count();
        assert!(i < old_count);

        let mut new = Node::empty(NodeType::Leaf, old_count, 2 * PAGE_SIZE);

        new.copy_entries(0, old, 0, i);
        new.set_entry(i, 0, key, val);
        new.copy_entries(i + 1, old, i + 1, old_count - i - 1);
        new
    }

    pub fn leaf_remove(old: &Node<impl AsRef<[u8]>>, i: usize) -> Node<Vec<u8>> {
        let old_count = old.key_count();
        assert!(i < old_count);

        let mut new = Node::empty(NodeType::Leaf, old_count - 1, PAGE_SIZE);

        new.copy_entries(0, old, 0, i);
        new.copy_entries(i, old, i + 1, old_count - i - 1);
        new
    }

    pub fn replace_children(
        old: &Node<impl AsRef<[u8]>>,
        index: usize,
        replaced: usize,
        children: &[ChildRef],
    ) -> Node<Vec<u8>> {
        let old_count = old.key_count();
        assert!(replaced > 0);
        assert!(index + replaced <= old_count);

        let after = index + replaced;
        let mut new = Node::empty(
            NodeType::Internal,
            old_count - replaced + children.len(),
            2 * PAGE_SIZE,
        );

        new.copy_entries(0, old, 0, index);

        for (k, child) in children.iter().enumerate() {
            new.set_entry(index + k, child.id.raw(), child.key, &[]);
        }

        new.copy_entries(index + children.len(), old, after, old_count - after);
        new
    }

    pub fn merge(left: &Node<impl AsRef<[u8]>>, right: &Node<impl AsRef<[u8]>>) -> Node<Vec<u8>> {
        let left_count = left.key_count();
        let right_count = right.key_count();

        assert_eq!(left.node_type(), right.node_type());

        let mut new = Node::empty(left.node_type(), left_count + right_count, PAGE_SIZE);

        new.copy_entries(0, left, 0, left_count);
        new.copy_entries(left_count, right, 0, right_count);

        assert!(new.size() <= PAGE_SIZE);
        new
    }

    pub fn page(&self) -> &Page {
        assert!(self.size() <= PAGE_SIZE);

        self.data[..PAGE_SIZE].try_into().unwrap()
    }

    fn empty(node_type: NodeType, key_count: usize, capacity: usize) -> Node<Vec<u8>> {
        let mut new = Node {
            data: vec![0; capacity],
        };

        new.set_type(node_type);
        new.set_key_count(key_count);
        new
    }

    fn copy_entries(&mut self, dst: usize, old: &Node<impl AsRef<[u8]>>, src: usize, n: usize) {
        for i in 0..n {
            self.set_entry(
                dst + i,
                old.ptr(src + i),
                old.key(src + i),
                old.val(src + i),
            );
        }
    }

    fn set_entry(&mut self, i: usize, ptr: u64, key: &[u8], val: &[u8]) {
        self.set_ptr(i, ptr);
        self.set_kv(i, key, val);
    }

    fn set_kv(&mut self, i: usize, key: &[u8], val: &[u8]) {
        assert!(i < self.key_count());

        let kv = self.kv_pos(i);
        let key_start = kv + KV_SIZES_SIZE;
        let val_start = key_start + key.len();
        let next_offset = self.offset(i) + KV_SIZES_SIZE + key.len() + val.len();

        self.write_u16(kv + KV_KEY_LEN_POS, to_u16(key.len()));
        self.write_u16(kv + KV_VAL_LEN_POS, to_u16(val.len()));
        self.data[key_start..val_start].copy_from_slice(key);
        self.data[val_start..val_start + val.len()].copy_from_slice(val);

        self.set_offset(i + 1, next_offset);
    }

    fn set_offset(&mut self, i: usize, offset: usize) {
        let pos = self.offset_pos(i);

        self.write_u16(pos, to_u16(offset));
    }

    fn set_ptr(&mut self, i: usize, page: u64) {
        assert!(i < self.key_count());

        self.write_u64(HEADER_SIZE + POINTER_SIZE * i, page);
    }

    fn set_type(&mut self, node_type: NodeType) {
        self.write_u16(TYPE_POS, node_type as u16);
    }

    fn set_key_count(&mut self, count: usize) {
        self.write_u16(KEY_COUNT_POS, to_u16(count));
    }

    fn write_u16(&mut self, pos: usize, value: u16) {
        self.data[pos..pos + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn write_u64(&mut self, pos: usize, value: u64) {
        self.data[pos..pos + 8].copy_from_slice(&value.to_le_bytes());
    }
}

fn to_u16(value: usize) -> u16 {
    u16::try_from(value).expect("value fits in two bytes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::build_val_of_size;

    #[test]
    fn copy_entries_should_do_nothing_for_zero_entries() {
        let old = build_old_node();
        let mut new = Node::empty(NodeType::Leaf, 0, PAGE_SIZE);
        let before = new.data.clone();

        new.copy_entries(0, &old, 0, 0);

        assert_eq!(new.data, before);
    }

    #[test]
    fn copy_entries_should_copy_whole_node() {
        let old = build_old_node();
        let mut new = Node::empty(NodeType::Leaf, 3, PAGE_SIZE);

        new.copy_entries(0, &old, 0, 3);

        assert_eq!(new.size(), old.size());
        assert_eq!(new.data[..old.size()], old.data[..old.size()]);
    }

    #[test]
    fn copy_entries_should_append_after_existing_entries() {
        let old = build_old_node();
        let mut new = Node::empty(NodeType::Leaf, 3, PAGE_SIZE);
        new.set_entry(0, 9, b"x", b"xxxx");

        new.copy_entries(1, &old, 1, 2);

        assert_eq!(new.key(0), b"x");
        assert_eq!(new.ptr(1), 2);
        assert_entry(&new, 1, "b", "22");
        assert_eq!(new.ptr(2), 3);
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn find_position_should_return_start_for_empty_node() {
        let node = Node::empty(NodeType::Leaf, 0, PAGE_SIZE);

        assert_eq!(node.find_position(b"a"), Err(0));
    }

    #[test]
    fn find_position_should_return_start_for_key_before_all() {
        let node = build_old_node();

        assert_eq!(node.find_position(b"0"), Err(0));
    }

    #[test]
    fn find_position_should_return_next_index_for_key_between_keys() {
        let node = build_old_node();

        assert_eq!(node.find_position(b"aa"), Err(1));
        assert_eq!(node.find_position(b"bb"), Err(2));
    }

    #[test]
    fn find_position_should_return_end_for_key_after_all() {
        let node = build_old_node();

        assert_eq!(node.find_position(b"d"), Err(3));
    }

    #[test]
    fn find_position_should_find_existing_keys() {
        let node = build_old_node();

        assert_eq!(node.find_position(b"a"), Ok(0));
        assert_eq!(node.find_position(b"b"), Ok(1));
        assert_eq!(node.find_position(b"c"), Ok(2));
    }

    #[test]
    fn find_position_should_compare_bytes_unsigned() {
        let node = Node::leaf(&[(&[0xFF], b"")]);

        assert_eq!(node.find_position(&[0x01]), Err(0));
    }

    #[test]
    fn internal_should_store_children() {
        let node = Node::internal(&[build_child_ref(5, ""), build_child_ref(9, "f")]);

        assert_eq!(node.node_type(), NodeType::Internal);
        assert_eq!(node.key_count(), 2);
        assert_child(&node, 0, 5, "");
        assert_child(&node, 1, 9, "f");
    }

    #[test]
    fn key_should_point_into_node() {
        let node = Node::leaf(&[(b"ab", b"xyz")]);

        assert_eq!(node.key(0).as_ptr(), node.data[18..].as_ptr());
    }

    #[test]
    fn leaf_should_store_entries() {
        let node = Node::leaf(&[(b"a", b"1"), (b"bb", b"22")]);

        assert_eq!(node.node_type(), NodeType::Leaf);
        assert_eq!(node.key_count(), 2);
        assert_eq!(node.ptr(0), 0);
        assert_eq!(node.ptr(1), 0);
        assert_entry(&node, 0, "a", "1");
        assert_entry(&node, 1, "bb", "22");
    }

    #[test]
    fn leaf_insert_should_insert_at_start() {
        let old = build_old_node();

        let new = Node::leaf_insert(&old, 0, b"0", b"new");

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 4);
        assert_entry(&new, 0, "0", "new");
        assert_entry(&new, 1, "a", "1");
        assert_entry(&new, 2, "b", "22");
        assert_entry(&new, 3, "c", "333");
    }

    #[test]
    fn leaf_insert_should_insert_in_middle() {
        let old = build_old_node();

        let new = Node::leaf_insert(&old, 2, b"bb", b"new");

        assert_eq!(new.key_count(), 4);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "bb", "new");
        assert_entry(&new, 3, "c", "333");
    }

    #[test]
    fn leaf_insert_should_insert_at_end() {
        let old = build_old_node();

        let new = Node::leaf_insert(&old, 3, b"d", b"new");

        assert_eq!(new.key_count(), 4);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "c", "333");
        assert_entry(&new, 3, "d", "new");
    }

    #[test]
    fn leaf_remove_should_remove_first_entry() {
        let old = build_old_node();

        let new = Node::leaf_remove(&old, 0);

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 2);
        assert_entry(&new, 0, "b", "22");
        assert_entry(&new, 1, "c", "333");
    }

    #[test]
    fn leaf_remove_should_remove_middle_entry() {
        let old = build_old_node();

        let new = Node::leaf_remove(&old, 1);

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 2);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "c", "333");
    }

    #[test]
    fn leaf_remove_should_remove_last_entry() {
        let old = build_old_node();

        let new = Node::leaf_remove(&old, 2);

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 2);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
    }

    #[test]
    fn leaf_update_should_replace_value() {
        let old = build_old_node();

        let new = Node::leaf_update(&old, 1, b"b", b"updated");

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 3);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "updated");
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn merge_should_merge_leaves() {
        let left = Node::leaf(&[(b"a", b"1"), (b"b", b"22")]);
        let right = Node::leaf(&[(b"c", b"333")]);

        let new = Node::merge(&left, &right);

        assert_eq!(new.node_type(), NodeType::Leaf);
        assert_eq!(new.key_count(), 3);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn merge_should_merge_internal_nodes() {
        let left = Node::internal(&[build_child_ref(5, ""), build_child_ref(9, "f")]);
        let right = Node::internal(&[build_child_ref(2, "p")]);

        let new = Node::merge(&left, &right);

        assert_eq!(new.node_type(), NodeType::Internal);
        assert_eq!(new.key_count(), 3);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 9, "f");
        assert_child(&new, 2, 2, "p");
    }

    #[test]
    fn offset_should_return_zero_for_first_entry() {
        let node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        assert_eq!(node.offset(0), 0);
    }

    #[test]
    fn page_should_hold_node_bytes() {
        let node = build_old_node();

        let page = node.page();

        assert_eq!(page[..node.size()], node.data[..node.size()]);
    }

    #[test]
    fn read_should_reject_unknown_type() {
        let mut node = build_old_node();
        node.data[TYPE_POS] = 9;

        assert!(matches!(Node::read(&node.data), Err(Error::Corrupt)));
    }

    #[test]
    fn read_should_reject_key_count_past_page() {
        let mut node = build_old_node();
        node.data[KEY_COUNT_POS..KEY_COUNT_POS + 2].copy_from_slice(&u16::MAX.to_le_bytes());

        assert!(matches!(
            Node::read(&node.data[..PAGE_SIZE]),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn read_should_reject_entry_past_page() {
        let mut node = Node::leaf(&[(b"a", b"1")]);
        let key_len_pos = HEADER_SIZE + POINTER_SIZE + OFFSET_SIZE + KV_KEY_LEN_POS;
        node.data[key_len_pos..key_len_pos + 2].copy_from_slice(&u16::MAX.to_le_bytes());

        assert!(matches!(
            Node::read(&node.data[..PAGE_SIZE]),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn read_should_reject_internal_child_zero() {
        let mut node = build_internal_node();
        node.set_ptr(1, 0);

        assert!(matches!(Node::read(&node.data), Err(Error::Corrupt)));
    }

    #[test]
    fn read_should_accept_built_node() {
        let node = build_internal_node();

        let read = Node::read(&node.data).unwrap();

        assert_child(&read, 1, 9, "f");
    }

    #[test]
    fn replace_children_should_replace_child_with_one() {
        let old = build_internal_node();

        let new = Node::replace_children(&old, 1, 1, &[build_child_ref(12, "f")]);

        assert_eq!(new.node_type(), NodeType::Internal);
        assert_eq!(new.key_count(), 3);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_child_with_two() {
        let old = build_internal_node();

        let new = Node::replace_children(
            &old,
            1,
            1,
            &[build_child_ref(12, "f"), build_child_ref(13, "k")],
        );

        assert_eq!(new.key_count(), 4);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 13, "k");
        assert_child(&new, 3, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_child_with_three() {
        let old = build_internal_node();

        let new = Node::replace_children(
            &old,
            1,
            1,
            &[
                build_child_ref(12, "f"),
                build_child_ref(13, "h"),
                build_child_ref(14, "k"),
            ],
        );

        assert_eq!(new.key_count(), 5);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 13, "h");
        assert_child(&new, 3, 14, "k");
        assert_child(&new, 4, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_first_child() {
        let old = build_internal_node();

        let new = Node::replace_children(
            &old,
            0,
            1,
            &[build_child_ref(20, ""), build_child_ref(21, "c")],
        );

        assert_eq!(new.key_count(), 4);
        assert_child(&new, 0, 20, "");
        assert_child(&new, 1, 21, "c");
        assert_child(&new, 2, 9, "f");
        assert_child(&new, 3, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_last_child() {
        let old = build_internal_node();

        let new = Node::replace_children(
            &old,
            2,
            1,
            &[build_child_ref(30, "p"), build_child_ref(31, "t")],
        );

        assert_eq!(new.key_count(), 4);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 9, "f");
        assert_child(&new, 2, 30, "p");
        assert_child(&new, 3, 31, "t");
    }

    #[test]
    fn replace_children_should_replace_first_two_children_with_one() {
        let old = build_internal_node();

        let new = Node::replace_children(&old, 0, 2, &[build_child_ref(40, "")]);

        assert_eq!(new.node_type(), NodeType::Internal);
        assert_eq!(new.key_count(), 2);
        assert_child(&new, 0, 40, "");
        assert_child(&new, 1, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_last_two_children_with_one() {
        let old = build_internal_node();

        let new = Node::replace_children(&old, 1, 2, &[build_child_ref(40, "f")]);

        assert_eq!(new.node_type(), NodeType::Internal);
        assert_eq!(new.key_count(), 2);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 40, "f");
    }

    #[test]
    fn set_entry_should_store_leaf_entries() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        node.set_entry(0, 0, b"a", b"1");
        node.set_entry(1, 0, b"bb", b"22");

        assert_eq!(node.ptr(0), 0);
        assert_eq!(node.ptr(1), 0);
        assert_entry(&node, 0, "a", "1");
        assert_entry(&node, 1, "bb", "22");
    }

    #[test]
    fn set_entry_should_store_internal_entries() {
        let mut node = Node::empty(NodeType::Internal, 2, PAGE_SIZE);

        node.set_entry(0, 5, b"", b"");
        node.set_entry(1, 9, b"f", b"");

        assert_child(&node, 0, 5, "");
        assert_child(&node, 1, 9, "f");
    }

    #[test]
    fn set_key_count_should_be_read_by_key_count() {
        let mut node = Node::empty(NodeType::Leaf, 0, PAGE_SIZE);

        node.set_key_count(0x0102);

        assert_eq!(node.key_count(), 0x0102);
    }

    #[test]
    fn set_key_count_should_write_little_endian_after_type() {
        let mut node = Node::empty(NodeType::Leaf, 0, PAGE_SIZE);

        node.set_key_count(0x0102);

        assert_eq!(node.data[2], 0x02);
        assert_eq!(node.data[3], 0x01);
    }

    #[test]
    fn set_key_count_should_keep_type() {
        let mut node = Node::empty(NodeType::Internal, 0, PAGE_SIZE);

        node.set_key_count(7);

        assert_eq!(node.node_type(), NodeType::Internal);
    }

    #[test]
    fn set_kv_should_be_read_by_key_and_val() {
        let mut node = Node::empty(NodeType::Leaf, 1, PAGE_SIZE);

        node.set_kv(0, b"k1", b"hello");

        assert_entry(&node, 0, "k1", "hello");
    }

    #[test]
    fn set_kv_should_store_empty_value() {
        let mut node = Node::empty(NodeType::Leaf, 1, PAGE_SIZE);

        node.set_kv(0, b"k", b"");

        assert_entry(&node, 0, "k", "");
    }

    #[test]
    fn set_kv_should_store_entries_in_sequence() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        node.set_kv(0, b"a", b"1");
        node.set_kv(1, b"bb", b"22");

        assert_entry(&node, 0, "a", "1");
        assert_entry(&node, 1, "bb", "22");
    }

    #[test]
    fn set_kv_should_set_next_offset() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        node.set_kv(0, b"a", b"1");
        node.set_kv(1, b"bb", b"22");

        assert_eq!(node.offset(1), 4 + 1 + 1);
        assert_eq!(node.offset(2), 6 + 4 + 2 + 2);
    }

    #[test]
    fn set_kv_should_write_sizes_before_data() {
        let mut node = Node::empty(NodeType::Leaf, 1, PAGE_SIZE);

        node.set_kv(0, b"ab", b"xyz");

        assert_eq!(node.data[14], 2);
        assert_eq!(node.data[16], 3);
    }

    #[test]
    fn set_kv_should_write_key_then_value() {
        let mut node = Node::empty(NodeType::Leaf, 1, PAGE_SIZE);

        node.set_kv(0, b"ab", b"xyz");

        assert_eq!(&node.data[18..23], b"abxyz");
    }

    #[test]
    fn set_offset_should_be_read_by_offset() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        node.set_offset(1, 12);
        node.set_offset(2, 30);

        assert_eq!(node.offset(1), 12);
        assert_eq!(node.offset(2), 30);
    }

    #[test]
    fn set_offset_should_write_after_ptrs() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);

        node.set_offset(1, 0x11);
        node.set_offset(2, 0x22);

        assert_eq!(node.data[20], 0x11);
        assert_eq!(node.data[22], 0x22);
    }

    #[test]
    fn set_offset_should_keep_ptrs() {
        let mut node = Node::empty(NodeType::Leaf, 2, PAGE_SIZE);
        node.set_ptr(0, u64::MAX);
        node.set_ptr(1, u64::MAX);

        node.set_offset(1, usize::from(u16::MAX));
        node.set_offset(2, usize::from(u16::MAX));

        assert_eq!(node.ptr(0), u64::MAX);
        assert_eq!(node.ptr(1), u64::MAX);
    }

    #[test]
    fn set_ptr_should_be_read_by_ptr() {
        let mut node = Node::empty(NodeType::Internal, 3, PAGE_SIZE);

        node.set_ptr(0, 5);
        node.set_ptr(2, 0x0102030405060708);

        assert_eq!(node.ptr(0), 5);
        assert_eq!(node.ptr(2), 0x0102030405060708);
    }

    #[test]
    fn set_ptr_should_keep_other_ptrs() {
        let mut node = Node::empty(NodeType::Internal, 3, PAGE_SIZE);

        node.set_ptr(0, 5);
        node.set_ptr(2, 0x0102030405060708);

        assert_eq!(node.ptr(1), 0);
    }

    #[test]
    fn set_ptr_should_write_after_header() {
        let mut node = Node::empty(NodeType::Internal, 2, PAGE_SIZE);

        node.set_ptr(0, 0x11);
        node.set_ptr(1, 0x22);

        assert_eq!(node.data[4], 0x11);
        assert_eq!(node.data[12], 0x22);
    }

    #[test]
    fn set_ptr_should_keep_header() {
        let mut node = Node::empty(NodeType::Internal, 1, PAGE_SIZE);

        node.set_ptr(0, u64::MAX);

        assert_eq!(node.node_type(), NodeType::Internal);
        assert_eq!(node.key_count(), 1);
    }

    #[test]
    fn set_type_should_be_read_by_node_type() {
        let mut node = Node::empty(NodeType::Internal, 0, PAGE_SIZE);

        node.set_type(NodeType::Leaf);

        assert_eq!(node.node_type(), NodeType::Leaf);
    }

    #[test]
    fn set_type_should_write_little_endian_at_start() {
        let mut node = Node::empty(NodeType::Internal, 0, PAGE_SIZE);

        node.set_type(NodeType::Leaf);

        assert_eq!(node.data[0], NodeType::Leaf as u8);
        assert_eq!(node.data[1], 0);
    }

    #[test]
    fn size_should_return_header_size_for_empty_node() {
        let node = Node::empty(NodeType::Leaf, 0, PAGE_SIZE);

        assert_eq!(node.size(), HEADER_SIZE);
    }

    #[test]
    fn size_should_count_header_ptrs_offsets_and_entries() {
        let node = Node::leaf(&[(b"a", b"1"), (b"bb", b"22")]);

        assert_eq!(
            node.size(),
            HEADER_SIZE
                + 2 * (POINTER_SIZE + OFFSET_SIZE)
                + (KV_SIZES_SIZE + 1 + 1)
                + (KV_SIZES_SIZE + 2 + 2)
        );
    }

    #[test]
    fn split_should_return_one_node_when_it_fits() {
        let old = build_old_node();

        let pieces = old.split();

        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].data[..old.size()], old.data[..old.size()]);
    }

    #[test]
    fn split_should_split_in_two() {
        let old = build_oversized_leaf(&[(b"a", 1500), (b"b", 1500), (b"c", 1500)]);

        let pieces = old.split();

        assert_eq!(pieces.len(), 2);
        assert_fits_in_page(&pieces[0]);
        assert_fits_in_page(&pieces[1]);
        assert_eq!(pieces[0].node_type(), NodeType::Leaf);
        assert_eq!(pieces[1].node_type(), NodeType::Leaf);
        assert_eq!(pieces[0].key_count() + pieces[1].key_count(), 3);
        assert_eq!(pieces[0].key(0), b"a");
        assert_eq!(pieces[1].key(pieces[1].key_count() - 1), b"c");
    }

    #[test]
    fn split_should_split_in_three() {
        let old = build_oversized_leaf(&[(b"a", 3000), (b"b", 3000), (b"c", 2000)]);

        let pieces = old.split();

        assert_eq!(pieces.len(), 3);
        assert_fits_in_page(&pieces[0]);
        assert_fits_in_page(&pieces[1]);
        assert_fits_in_page(&pieces[2]);
        assert_eq!(pieces[0].key(0), b"a");
        assert_eq!(pieces[1].key(0), b"b");
        assert_eq!(pieces[2].key(0), b"c");
    }

    #[test]
    fn split_should_keep_heavy_left_half_alone() {
        let old = build_oversized_leaf(&[(b"a", 3000), (b"b", 3000), (b"c", 1), (b"d", 1)]);

        let pieces = old.split();

        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].key_count(), 1);
        assert_eq!(pieces[1].key_count(), 3);
        assert_eq!(pieces[1].key(0), b"b");
    }

    fn build_old_node() -> Node<Vec<u8>> {
        let mut old = Node::empty(NodeType::Leaf, 3, PAGE_SIZE);

        old.set_entry(0, 1, b"a", b"1");
        old.set_entry(1, 2, b"b", b"22");
        old.set_entry(2, 3, b"c", b"333");

        old
    }

    fn build_internal_node() -> Node<Vec<u8>> {
        Node::internal(&[
            build_child_ref(5, ""),
            build_child_ref(9, "f"),
            build_child_ref(2, "p"),
        ])
    }

    fn build_oversized_leaf(entries: &[(&[u8], usize)]) -> Node<Vec<u8>> {
        let mut node = Node::empty(NodeType::Leaf, entries.len(), 2 * PAGE_SIZE);

        for (i, (key, val_len)) in entries.iter().enumerate() {
            node.set_entry(i, 0, key, build_val_of_size(*val_len));
        }

        node
    }

    fn build_child_ref(id: u64, key: &str) -> ChildRef<'_> {
        ChildRef {
            id: PageId::new(id),
            key: key.as_bytes(),
        }
    }

    fn assert_entry(node: &Node<impl AsRef<[u8]>>, i: usize, key: &str, val: &str) {
        assert_eq!(node.key(i), key.as_bytes());
        assert_eq!(node.val(i), val.as_bytes());
    }

    fn assert_child(node: &Node<impl AsRef<[u8]>>, i: usize, id: u64, key: &str) {
        assert_eq!(node.ptr(i), id);
        assert_eq!(node.key(i), key.as_bytes());
        assert!(node.val(i).is_empty());
    }

    fn assert_fits_in_page(node: &Node<impl AsRef<[u8]>>) {
        assert!(node.size() <= PAGE_SIZE);
    }
}
