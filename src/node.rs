use crate::bytes::{get_u16, get_u64, set_u16, set_u64};

pub const PAGE_SIZE: usize = 4096;
pub const MAX_KEY_SIZE: usize = 1000;
pub const MAX_VAL_SIZE: usize = 3000;

pub const TYPE_POS: usize = 0;
pub const KEY_COUNT_POS: usize = 2;

pub const KV_KEY_LEN_POS: usize = 0;
pub const KV_VAL_LEN_POS: usize = 2;

pub const HEADER_SIZE: usize = 4;
pub const POINTER_SIZE: usize = 8;
pub const OFFSET_SIZE: usize = 2;
pub const KV_SIZES_SIZE: usize = 4;

const _: () = assert!(
    HEADER_SIZE + POINTER_SIZE + OFFSET_SIZE + KV_SIZES_SIZE + MAX_KEY_SIZE + MAX_VAL_SIZE <= PAGE_SIZE,
    "a node with one max-size key-value must fit in a page"
);

pub const INTERNAL: u16 = 1;
pub const LEAF: u16 = 2;

#[derive(Debug, PartialEq)]
pub struct Position {
    pub index: u16,
    pub found: bool,
}

pub struct ChildRef {
    pub id: u64,
    pub key: Vec<u8>,
}

pub fn split(old: &[u8]) -> Vec<Vec<u8>> {
    let count = get_key_count(old);

    if range_size(old, 0, count) <= PAGE_SIZE {
        return vec![build_from_range(old, 0, count)];
    }

    let right_start = find_split_point(old, 0, count);

    if range_size(old, 0, right_start) <= PAGE_SIZE {
        return vec![build_from_range(old, 0, right_start), build_from_range(old, right_start, count)];
    }

    let middle_start = find_split_point(old, 0, right_start);

    vec![
        build_from_range(old, 0, middle_start),
        build_from_range(old, middle_start, right_start),
        build_from_range(old, right_start, count),
    ]
}

fn find_split_point(node: &[u8], from: u16, to: u16) -> u16 {
    let mut split = from + (to - from) / 2;

    while range_size(node, from, split) > PAGE_SIZE {
        split -= 1;
    }
    assert!(split > from);

    while range_size(node, split, to) > PAGE_SIZE {
        split += 1;
    }
    assert!(split < to);

    split
}

fn build_from_range(old: &[u8], from: u16, to: u16) -> Vec<u8> {
    assert!(range_size(old, from, to) <= PAGE_SIZE);

    let mut new = vec![0; PAGE_SIZE];
    let count = to - from;

    set_type(&mut new, get_type(old));
    set_key_count(&mut new, count);
    copy_entries(&mut new, 0, old, from, count);

    new
}

fn range_size(node: &[u8], from: u16, to: u16) -> usize {
    HEADER_SIZE + (POINTER_SIZE + OFFSET_SIZE) * usize::from(to - from) + usize::from(get_offset(node, to))
        - usize::from(get_offset(node, from))
}

pub fn leaf_insert(new: &mut [u8], old: &[u8], i: u16, key: &[u8], val: &[u8]) {
    let old_count = get_key_count(old);
    assert!(i <= old_count);

    set_type(new, LEAF);
    set_key_count(new, old_count + 1);

    copy_entries(new, 0, old, 0, i);
    set_entry(new, i, 0, key, val);
    copy_entries(new, i + 1, old, i, old_count - i);
}

pub fn leaf_update(new: &mut [u8], old: &[u8], i: u16, key: &[u8], val: &[u8]) {
    let old_count = get_key_count(old);
    assert!(i < old_count);

    set_type(new, LEAF);
    set_key_count(new, old_count);

    copy_entries(new, 0, old, 0, i);
    set_entry(new, i, 0, key, val);
    copy_entries(new, i + 1, old, i + 1, old_count - i - 1);
}

pub fn leaf_remove(new: &mut [u8], old: &[u8], i: u16) {
    let old_count = get_key_count(old);
    assert!(i < old_count);

    set_type(new, LEAF);
    set_key_count(new, old_count - 1);

    copy_entries(new, 0, old, 0, i);
    copy_entries(new, i, old, i + 1, old_count - i - 1);
}

pub fn replace_children(new: &mut [u8], old: &[u8], index: u16, replaced: u16, children: &[ChildRef]) {
    let old_count = get_key_count(old);
    assert!(replaced > 0);
    assert!(index + replaced <= old_count);

    let count = children.len() as u16;
    let after = index + replaced;
    let after_count = old_count - after;

    set_type(new, INTERNAL);
    set_key_count(new, old_count - replaced + count);

    copy_entries(new, 0, old, 0, index);

    for (k, child) in children.iter().enumerate() {
        set_entry(new, index + k as u16, child.id, &child.key, &[]);
    }

    copy_entries(new, index + count, old, after, after_count);
}

pub fn merge(new: &mut [u8], left: &[u8], right: &[u8]) {
    let left_count = get_key_count(left);
    let right_count = get_key_count(right);

    assert_eq!(get_type(left), get_type(right));

    set_type(new, get_type(left));
    set_key_count(new, left_count + right_count);

    copy_entries(new, 0, left, 0, left_count);
    copy_entries(new, left_count, right, 0, right_count);

    assert!(get_size(new) <= PAGE_SIZE);
}

pub fn find_position(node: &[u8], key: &[u8]) -> Position {
    let count = get_key_count(node);

    for i in 0..count {
        let existing = get_key(node, i);

        if existing == key {
            return Position { index: i, found: true };
        }

        if existing > key {
            return Position { index: i, found: false };
        }
    }

    Position { index: count, found: false }
}

pub fn copy_entries(new: &mut [u8], dst: u16, old: &[u8], src: u16, n: u16) {
    for i in 0..n {
        let from = src + i;
        let to = dst + i;

        set_entry(new, to, get_ptr(old, from), get_key(old, from), get_val(old, from));
    }
}

pub fn set_entry(node: &mut [u8], i: u16, ptr: u64, key: &[u8], val: &[u8]) {
    set_ptr(node, i, ptr);
    set_kv(node, i, key, val);
}

pub fn get_size(node: &[u8]) -> usize {
    kv_pos(node, get_key_count(node))
}

pub fn get_key(node: &[u8], i: u16) -> &[u8] {
    assert!(i < get_key_count(node));

    let kv = kv_pos(node, i);
    let key_len = usize::from(get_u16(&node[kv + KV_KEY_LEN_POS..]));
    let key_start = kv + KV_SIZES_SIZE;

    &node[key_start..key_start + key_len]
}

pub fn get_val(node: &[u8], i: u16) -> &[u8] {
    assert!(i < get_key_count(node));

    let kv = kv_pos(node, i);
    let key_len = usize::from(get_u16(&node[kv + KV_KEY_LEN_POS..]));
    let val_len = usize::from(get_u16(&node[kv + KV_VAL_LEN_POS..]));
    let val_start = kv + KV_SIZES_SIZE + key_len;

    &node[val_start..val_start + val_len]
}

pub fn set_kv(node: &mut [u8], i: u16, key: &[u8], val: &[u8]) {
    assert!(i < get_key_count(node));

    let kv = kv_pos(node, i);
    let key_start = kv + KV_SIZES_SIZE;
    let val_start = key_start + key.len();

    set_u16(&mut node[kv + KV_KEY_LEN_POS..], key.len() as u16);
    set_u16(&mut node[kv + KV_VAL_LEN_POS..], val.len() as u16);
    node[key_start..val_start].copy_from_slice(key);
    node[val_start..val_start + val.len()].copy_from_slice(val);

    let kv_size = (KV_SIZES_SIZE + key.len() + val.len()) as u16;
    let next_offset = get_offset(node, i) + kv_size;
    set_offset(node, i + 1, next_offset);
}

fn kv_pos(node: &[u8], i: u16) -> usize {
    HEADER_SIZE + (POINTER_SIZE + OFFSET_SIZE) * usize::from(get_key_count(node)) + usize::from(get_offset(node, i))
}

pub fn get_offset(node: &[u8], i: u16) -> u16 {
    if i == 0 {
        return 0;
    }

    get_u16(&node[offset_pos(node, i)..])
}

pub fn set_offset(node: &mut [u8], i: u16, offset: u16) {
    let pos = offset_pos(node, i);

    set_u16(&mut node[pos..], offset);
}

fn offset_pos(node: &[u8], i: u16) -> usize {
    assert!(1 <= i && i <= get_key_count(node));

    HEADER_SIZE + POINTER_SIZE * usize::from(get_key_count(node)) + OFFSET_SIZE * usize::from(i - 1)
}

pub fn get_ptr(node: &[u8], i: u16) -> u64 {
    assert!(i < get_key_count(node));

    get_u64(&node[HEADER_SIZE + POINTER_SIZE * usize::from(i)..])
}

pub fn set_ptr(node: &mut [u8], i: u16, page: u64) {
    assert!(i < get_key_count(node));

    set_u64(&mut node[HEADER_SIZE + POINTER_SIZE * usize::from(i)..], page);
}

pub fn get_type(node: &[u8]) -> u16 {
    get_u16(&node[TYPE_POS..])
}

pub fn set_type(node: &mut [u8], node_type: u16) {
    set_u16(&mut node[TYPE_POS..], node_type);
}

pub fn get_key_count(node: &[u8]) -> u16 {
    get_u16(&node[KEY_COUNT_POS..])
}

pub fn set_key_count(node: &mut [u8], count: u16) {
    set_u16(&mut node[KEY_COUNT_POS..], count);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::val_of_size;

    #[test]
    fn copy_entries_should_do_nothing_for_zero_entries() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        copy_entries(&mut new, 0, &old, 0, 0);

        assert_eq!(new, vec![0; PAGE_SIZE]);
    }

    #[test]
    fn copy_entries_should_copy_whole_node() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        set_type(&mut new, LEAF);
        set_key_count(&mut new, 3);

        copy_entries(&mut new, 0, &old, 0, 3);

        assert_eq!(get_size(&new), get_size(&old));
        assert_eq!(new[..get_size(&old)], old[..get_size(&old)]);
    }

    #[test]
    fn copy_entries_should_append_after_existing_entries() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        set_key_count(&mut new, 3);
        set_entry(&mut new, 0, 9, b"x", b"xxxx");

        copy_entries(&mut new, 1, &old, 1, 2);

        assert_eq!(get_key(&new, 0), b"x");
        assert_eq!(get_ptr(&new, 1), 2);
        assert_entry(&new, 1, "b", "22");
        assert_eq!(get_ptr(&new, 2), 3);
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn find_position_should_return_start_for_empty_node() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 0);

        assert_position(find_position(&node, b"a"), 0, false);
    }

    #[test]
    fn find_position_should_return_start_for_key_before_all() {
        let node = build_old_node();

        assert_position(find_position(&node, b"0"), 0, false);
    }

    #[test]
    fn find_position_should_return_next_index_for_key_between_keys() {
        let node = build_old_node();

        assert_position(find_position(&node, b"aa"), 1, false);
        assert_position(find_position(&node, b"bb"), 2, false);
    }

    #[test]
    fn find_position_should_return_end_for_key_after_all() {
        let node = build_old_node();

        assert_position(find_position(&node, b"d"), 3, false);
    }

    #[test]
    fn find_position_should_find_existing_keys() {
        let node = build_old_node();

        assert_position(find_position(&node, b"a"), 0, true);
        assert_position(find_position(&node, b"b"), 1, true);
        assert_position(find_position(&node, b"c"), 2, true);
    }

    #[test]
    fn find_position_should_compare_bytes_unsigned() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);
        set_kv(&mut node, 0, &[0xFF], b"");

        assert_position(find_position(&node, &[0x01]), 0, false);
    }

    #[test]
    fn get_key_should_point_into_node() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);
        set_kv(&mut node, 0, b"ab", b"xyz");

        assert_eq!(get_key(&node, 0).as_ptr(), node[18..].as_ptr());
    }

    #[test]
    fn get_offset_should_return_zero_for_first_entry() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        assert_eq!(get_offset(&node, 0), 0);
    }

    #[test]
    fn get_size_should_return_header_size_for_empty_node() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 0);

        assert_eq!(get_size(&node), HEADER_SIZE);
    }

    #[test]
    fn get_size_should_count_header_ptrs_offsets_and_entries() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_entry(&mut node, 0, 0, b"a", b"1");
        set_entry(&mut node, 1, 0, b"bb", b"22");

        assert_eq!(
            get_size(&node),
            HEADER_SIZE + 2 * (POINTER_SIZE + OFFSET_SIZE) + (KV_SIZES_SIZE + 1 + 1) + (KV_SIZES_SIZE + 2 + 2)
        );
    }

    #[test]
    fn leaf_insert_should_insert_at_start() {
        let old = build_old_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        leaf_insert(&mut new, &old, 0, b"0", b"new");

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 4);
        assert_entry(&new, 0, "0", "new");
        assert_entry(&new, 1, "a", "1");
        assert_entry(&new, 2, "b", "22");
        assert_entry(&new, 3, "c", "333");
    }

    #[test]
    fn leaf_insert_should_insert_in_middle() {
        let old = build_old_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        leaf_insert(&mut new, &old, 2, b"bb", b"new");

        assert_eq!(get_key_count(&new), 4);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "bb", "new");
        assert_entry(&new, 3, "c", "333");
    }

    #[test]
    fn leaf_insert_should_insert_at_end() {
        let old = build_old_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        leaf_insert(&mut new, &old, 3, b"d", b"new");

        assert_eq!(get_key_count(&new), 4);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "c", "333");
        assert_entry(&new, 3, "d", "new");
    }

    #[test]
    fn leaf_remove_should_remove_first_entry() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        leaf_remove(&mut new, &old, 0);

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 2);
        assert_entry(&new, 0, "b", "22");
        assert_entry(&new, 1, "c", "333");
    }

    #[test]
    fn leaf_remove_should_remove_middle_entry() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        leaf_remove(&mut new, &old, 1);

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 2);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "c", "333");
    }

    #[test]
    fn leaf_remove_should_remove_last_entry() {
        let old = build_old_node();
        let mut new = vec![0; PAGE_SIZE];

        leaf_remove(&mut new, &old, 2);

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 2);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
    }

    #[test]
    fn leaf_update_should_replace_value() {
        let old = build_old_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        leaf_update(&mut new, &old, 1, b"b", b"updated");

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 3);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "updated");
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn merge_should_merge_leaves() {
        let mut left = vec![0; PAGE_SIZE];
        let mut right = vec![0; PAGE_SIZE];
        let mut new = vec![0; PAGE_SIZE];

        set_type(&mut left, LEAF);
        set_key_count(&mut left, 2);
        set_entry(&mut left, 0, 0, b"a", b"1");
        set_entry(&mut left, 1, 0, b"b", b"22");

        set_type(&mut right, LEAF);
        set_key_count(&mut right, 1);
        set_entry(&mut right, 0, 0, b"c", b"333");

        merge(&mut new, &left, &right);

        assert_eq!(get_type(&new), LEAF);
        assert_eq!(get_key_count(&new), 3);
        assert_entry(&new, 0, "a", "1");
        assert_entry(&new, 1, "b", "22");
        assert_entry(&new, 2, "c", "333");
    }

    #[test]
    fn merge_should_merge_internal_nodes() {
        let mut left = vec![0; PAGE_SIZE];
        let mut right = vec![0; PAGE_SIZE];
        let mut new = vec![0; PAGE_SIZE];

        set_type(&mut left, INTERNAL);
        set_key_count(&mut left, 2);
        set_entry(&mut left, 0, 5, b"", b"");
        set_entry(&mut left, 1, 9, b"f", b"");

        set_type(&mut right, INTERNAL);
        set_key_count(&mut right, 1);
        set_entry(&mut right, 0, 2, b"p", b"");

        merge(&mut new, &left, &right);

        assert_eq!(get_type(&new), INTERNAL);
        assert_eq!(get_key_count(&new), 3);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 9, "f");
        assert_child(&new, 2, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_child_with_one() {
        let old = build_internal_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        replace_children(&mut new, &old, 1, 1, &[child(12, "f")]);

        assert_eq!(get_type(&new), INTERNAL);
        assert_eq!(get_key_count(&new), 3);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_child_with_two() {
        let old = build_internal_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        replace_children(&mut new, &old, 1, 1, &[child(12, "f"), child(13, "k")]);

        assert_eq!(get_key_count(&new), 4);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 13, "k");
        assert_child(&new, 3, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_child_with_three() {
        let old = build_internal_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        replace_children(&mut new, &old, 1, 1, &[child(12, "f"), child(13, "h"), child(14, "k")]);

        assert_eq!(get_key_count(&new), 5);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 12, "f");
        assert_child(&new, 2, 13, "h");
        assert_child(&new, 3, 14, "k");
        assert_child(&new, 4, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_first_child() {
        let old = build_internal_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        replace_children(&mut new, &old, 0, 1, &[child(20, ""), child(21, "c")]);

        assert_eq!(get_key_count(&new), 4);
        assert_child(&new, 0, 20, "");
        assert_child(&new, 1, 21, "c");
        assert_child(&new, 2, 9, "f");
        assert_child(&new, 3, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_last_child() {
        let old = build_internal_node();
        let mut new = vec![0; 2 * PAGE_SIZE];

        replace_children(&mut new, &old, 2, 1, &[child(30, "p"), child(31, "t")]);

        assert_eq!(get_key_count(&new), 4);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 9, "f");
        assert_child(&new, 2, 30, "p");
        assert_child(&new, 3, 31, "t");
    }

    #[test]
    fn replace_children_should_replace_first_two_children_with_one() {
        let old = build_internal_node();
        let mut new = vec![0; PAGE_SIZE];

        replace_children(&mut new, &old, 0, 2, &[child(40, "")]);

        assert_eq!(get_type(&new), INTERNAL);
        assert_eq!(get_key_count(&new), 2);
        assert_child(&new, 0, 40, "");
        assert_child(&new, 1, 2, "p");
    }

    #[test]
    fn replace_children_should_replace_last_two_children_with_one() {
        let old = build_internal_node();
        let mut new = vec![0; PAGE_SIZE];

        replace_children(&mut new, &old, 1, 2, &[child(40, "f")]);

        assert_eq!(get_type(&new), INTERNAL);
        assert_eq!(get_key_count(&new), 2);
        assert_child(&new, 0, 5, "");
        assert_child(&new, 1, 40, "f");
    }

    #[test]
    fn set_entry_should_store_leaf_entries() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, LEAF);
        set_key_count(&mut node, 2);

        set_entry(&mut node, 0, 0, b"a", b"1");
        set_entry(&mut node, 1, 0, b"bb", b"22");

        assert_eq!(get_ptr(&node, 0), 0);
        assert_eq!(get_ptr(&node, 1), 0);
        assert_entry(&node, 0, "a", "1");
        assert_entry(&node, 1, "bb", "22");
    }

    #[test]
    fn set_entry_should_store_internal_entries() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, INTERNAL);
        set_key_count(&mut node, 2);

        set_entry(&mut node, 0, 5, b"", b"");
        set_entry(&mut node, 1, 9, b"f", b"");

        assert_child(&node, 0, 5, "");
        assert_child(&node, 1, 9, "f");
    }

    #[test]
    fn set_key_count_should_be_read_by_get_key_count() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 0x0102);

        assert_eq!(get_key_count(&node), 0x0102);
    }

    #[test]
    fn set_key_count_should_write_little_endian_after_type() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 0x0102);

        assert_eq!(node[2], 0x02);
        assert_eq!(node[3], 0x01);
    }

    #[test]
    fn set_key_count_should_keep_type() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, INTERNAL);

        set_key_count(&mut node, 7);

        assert_eq!(get_type(&node), INTERNAL);
    }

    #[test]
    fn set_kv_should_be_read_by_get_key_and_get_val() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);

        set_kv(&mut node, 0, b"k1", b"hello");

        assert_entry(&node, 0, "k1", "hello");
    }

    #[test]
    fn set_kv_should_store_empty_value() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);

        set_kv(&mut node, 0, b"k", b"");

        assert_entry(&node, 0, "k", "");
    }

    #[test]
    fn set_kv_should_store_entries_in_sequence() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_kv(&mut node, 0, b"a", b"1");
        set_kv(&mut node, 1, b"bb", b"22");

        assert_entry(&node, 0, "a", "1");
        assert_entry(&node, 1, "bb", "22");
    }

    #[test]
    fn set_kv_should_set_next_offset() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_kv(&mut node, 0, b"a", b"1");
        set_kv(&mut node, 1, b"bb", b"22");

        assert_eq!(get_offset(&node, 1), 4 + 1 + 1);
        assert_eq!(get_offset(&node, 2), 6 + 4 + 2 + 2);
    }

    #[test]
    fn set_kv_should_write_sizes_before_data() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);

        set_kv(&mut node, 0, b"ab", b"xyz");

        assert_eq!(node[14], 2);
        assert_eq!(node[16], 3);
    }

    #[test]
    fn set_kv_should_write_key_then_value() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 1);

        set_kv(&mut node, 0, b"ab", b"xyz");

        assert_eq!(&node[18..23], b"abxyz");
    }

    #[test]
    fn set_offset_should_be_read_by_get_offset() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_offset(&mut node, 1, 12);
        set_offset(&mut node, 2, 30);

        assert_eq!(get_offset(&node, 1), 12);
        assert_eq!(get_offset(&node, 2), 30);
    }

    #[test]
    fn set_offset_should_write_after_ptrs() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_offset(&mut node, 1, 0x11);
        set_offset(&mut node, 2, 0x22);

        assert_eq!(node[20], 0x11);
        assert_eq!(node[22], 0x22);
    }

    #[test]
    fn set_offset_should_keep_ptrs() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);
        set_ptr(&mut node, 0, u64::MAX);
        set_ptr(&mut node, 1, u64::MAX);

        set_offset(&mut node, 1, u16::MAX);
        set_offset(&mut node, 2, u16::MAX);

        assert_eq!(get_ptr(&node, 0), u64::MAX);
        assert_eq!(get_ptr(&node, 1), u64::MAX);
    }

    #[test]
    fn set_ptr_should_be_read_by_get_ptr() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 3);

        set_ptr(&mut node, 0, 5);
        set_ptr(&mut node, 2, 0x0102030405060708);

        assert_eq!(get_ptr(&node, 0), 5);
        assert_eq!(get_ptr(&node, 2), 0x0102030405060708);
    }

    #[test]
    fn set_ptr_should_keep_other_ptrs() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 3);

        set_ptr(&mut node, 0, 5);
        set_ptr(&mut node, 2, 0x0102030405060708);

        assert_eq!(get_ptr(&node, 1), 0);
    }

    #[test]
    fn set_ptr_should_write_after_header() {
        let mut node = vec![0; PAGE_SIZE];

        set_key_count(&mut node, 2);

        set_ptr(&mut node, 0, 0x11);
        set_ptr(&mut node, 1, 0x22);

        assert_eq!(node[4], 0x11);
        assert_eq!(node[12], 0x22);
    }

    #[test]
    fn set_ptr_should_keep_header() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, INTERNAL);
        set_key_count(&mut node, 1);

        set_ptr(&mut node, 0, u64::MAX);

        assert_eq!(get_type(&node), INTERNAL);
        assert_eq!(get_key_count(&node), 1);
    }

    #[test]
    fn set_type_should_be_read_by_get_type() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, LEAF);

        assert_eq!(get_type(&node), LEAF);
    }

    #[test]
    fn set_type_should_write_little_endian_at_start() {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, LEAF);

        assert_eq!(node[0], LEAF as u8);
        assert_eq!(node[1], 0);
    }

    #[test]
    fn split_should_return_one_node_when_it_fits() {
        let mut old = vec![0; 2 * PAGE_SIZE];

        old[..PAGE_SIZE].copy_from_slice(&build_old_node());

        let out = split(&old);

        assert_eq!(out.len(), 1);
        assert_eq!(out[0][..get_size(&old)], old[..get_size(&old)]);
    }

    #[test]
    fn split_should_split_in_two() {
        let mut old = vec![0; 2 * PAGE_SIZE];

        set_type(&mut old, LEAF);
        set_key_count(&mut old, 3);
        set_entry(&mut old, 0, 0, b"a", val_of_size(1500));
        set_entry(&mut old, 1, 0, b"b", val_of_size(1500));
        set_entry(&mut old, 2, 0, b"c", val_of_size(1500));

        let out = split(&old);

        assert_eq!(out.len(), 2);
        assert_fits_in_page(&out[0]);
        assert_fits_in_page(&out[1]);
        assert_eq!(get_type(&out[0]), LEAF);
        assert_eq!(get_type(&out[1]), LEAF);
        assert_eq!(get_key_count(&out[0]) + get_key_count(&out[1]), 3);
        assert_eq!(get_key(&out[0], 0), b"a");
        assert_eq!(get_key(&out[1], get_key_count(&out[1]) - 1), b"c");
    }

    #[test]
    fn split_should_split_in_three() {
        let mut old = vec![0; 2 * PAGE_SIZE];

        set_type(&mut old, LEAF);
        set_key_count(&mut old, 3);
        set_entry(&mut old, 0, 0, b"a", val_of_size(3000));
        set_entry(&mut old, 1, 0, b"b", val_of_size(3000));
        set_entry(&mut old, 2, 0, b"c", val_of_size(2000));

        let out = split(&old);

        assert_eq!(out.len(), 3);
        assert_fits_in_page(&out[0]);
        assert_fits_in_page(&out[1]);
        assert_fits_in_page(&out[2]);
        assert_eq!(get_key(&out[0], 0), b"a");
        assert_eq!(get_key(&out[1], 0), b"b");
        assert_eq!(get_key(&out[2], 0), b"c");
    }

    #[test]
    fn split_should_keep_heavy_left_half_alone() {
        let mut old = vec![0; 2 * PAGE_SIZE];

        set_type(&mut old, LEAF);
        set_key_count(&mut old, 4);
        set_entry(&mut old, 0, 0, b"a", val_of_size(3000));
        set_entry(&mut old, 1, 0, b"b", val_of_size(3000));
        set_entry(&mut old, 2, 0, b"c", val_of_size(1));
        set_entry(&mut old, 3, 0, b"d", val_of_size(1));

        let out = split(&old);

        assert_eq!(out.len(), 2);
        assert_eq!(get_key_count(&out[0]), 1);
        assert_eq!(get_key_count(&out[1]), 3);
        assert_eq!(get_key(&out[1], 0), b"b");
    }

    fn build_old_node() -> Vec<u8> {
        let mut old = vec![0; PAGE_SIZE];

        set_type(&mut old, LEAF);
        set_key_count(&mut old, 3);

        set_entry(&mut old, 0, 1, b"a", b"1");
        set_entry(&mut old, 1, 2, b"b", b"22");
        set_entry(&mut old, 2, 3, b"c", b"333");

        old
    }

    fn build_internal_node() -> Vec<u8> {
        let mut node = vec![0; PAGE_SIZE];

        set_type(&mut node, INTERNAL);
        set_key_count(&mut node, 3);

        set_entry(&mut node, 0, 5, b"", b"");
        set_entry(&mut node, 1, 9, b"f", b"");
        set_entry(&mut node, 2, 2, b"p", b"");

        node
    }

    fn child(id: u64, key: &str) -> ChildRef {
        ChildRef { id, key: key.as_bytes().to_vec() }
    }

    fn assert_entry(node: &[u8], i: u16, key: &str, val: &str) {
        assert_eq!(get_key(node, i), key.as_bytes());
        assert_eq!(get_val(node, i), val.as_bytes());
    }

    fn assert_child(node: &[u8], i: u16, id: u64, key: &str) {
        assert_eq!(get_ptr(node, i), id);
        assert_eq!(get_key(node, i), key.as_bytes());
        assert!(get_val(node, i).is_empty());
    }

    fn assert_position(position: Position, index: u16, found: bool) {
        assert_eq!(position, Position { index, found });
    }

    fn assert_fits_in_page(node: &[u8]) {
        assert!(get_size(node) <= PAGE_SIZE);
    }
}
