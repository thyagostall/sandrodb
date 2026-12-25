#include "node.h"

#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "helpers.h"

static void test_copy_entries_should_do_nothing_for_zero_entries(void);
static void test_copy_entries_should_copy_whole_node(void);
static void test_copy_entries_should_append_after_existing_entries(void);
static void test_find_position_should_return_start_for_empty_node(void);
static void test_find_position_should_return_start_for_key_before_all(void);
static void test_find_position_should_return_next_index_for_key_between_keys(void);
static void test_find_position_should_return_end_for_key_after_all(void);
static void test_find_position_should_find_existing_keys(void);
static void test_get_key_should_point_into_node(void);
static void test_get_offset_should_return_zero_for_first_entry(void);
static void test_get_size_should_return_header_size_for_empty_node(void);
static void test_get_size_should_count_header_ptrs_offsets_and_entries(void);
static void test_leaf_delete_should_delete_first_entry(void);
static void test_leaf_delete_should_delete_middle_entry(void);
static void test_leaf_delete_should_delete_last_entry(void);
static void test_leaf_insert_should_insert_at_start(void);
static void test_leaf_insert_should_insert_in_middle(void);
static void test_leaf_insert_should_insert_at_end(void);
static void test_leaf_insert_should_keep_old_node(void);
static void test_leaf_update_should_replace_value(void);
static void test_leaf_update_should_keep_old_node(void);
static void test_merge_should_merge_leaves(void);
static void test_merge_should_merge_internal_nodes(void);
static void test_merge_should_keep_old_nodes(void);
static void test_replace_children_should_replace_child_with_one(void);
static void test_replace_children_should_replace_child_with_two(void);
static void test_replace_children_should_replace_child_with_three(void);
static void test_replace_children_should_replace_first_child(void);
static void test_replace_children_should_replace_last_child(void);
static void test_replace_children_should_replace_first_two_children_with_one(void);
static void test_replace_children_should_replace_last_two_children_with_one(void);
static void test_replace_children_should_keep_old_node(void);
static void test_set_entry_should_store_leaf_entries(void);
static void test_set_entry_should_store_internal_entries(void);
static void test_set_key_count_should_be_read_by_get_key_count(void);
static void test_set_key_count_should_write_little_endian_after_type(void);
static void test_set_key_count_should_keep_type(void);
static void test_set_kv_should_be_read_by_get_key_and_get_val(void);
static void test_set_kv_should_store_empty_value(void);
static void test_set_kv_should_store_entries_in_sequence(void);
static void test_set_kv_should_set_next_offset(void);
static void test_set_kv_should_write_sizes_before_data(void);
static void test_set_kv_should_write_key_then_value(void);
static void test_set_offset_should_be_read_by_get_offset(void);
static void test_set_offset_should_write_after_ptrs(void);
static void test_set_offset_should_keep_ptrs(void);
static void test_set_ptr_should_be_read_by_get_ptr(void);
static void test_set_ptr_should_keep_other_ptrs(void);
static void test_set_ptr_should_write_after_header(void);
static void test_set_ptr_should_keep_header(void);
static void test_set_type_should_be_read_by_get_type(void);
static void test_set_type_should_write_little_endian_at_start(void);
static void test_split_should_return_one_node_when_it_fits(void);
static void test_split_should_split_in_two(void);
static void test_split_should_split_in_three(void);
static void test_split_should_keep_heavy_left_half_alone(void);

static void build_old_node(uint8_t *old);
static void assert_entry(const uint8_t *node, uint16_t i, const char *key, const char *val);
static void assert_position(position p, uint16_t index, bool found);
static void assert_fits_in_page(const uint8_t *node);
static void build_internal_node(uint8_t *node);
static void assert_child(const uint8_t *node, uint16_t i, uint64_t id, const char *key);

int main(void) {
    test_copy_entries_should_do_nothing_for_zero_entries();
    test_copy_entries_should_copy_whole_node();
    test_copy_entries_should_append_after_existing_entries();

    test_find_position_should_return_start_for_empty_node();
    test_find_position_should_return_start_for_key_before_all();
    test_find_position_should_return_next_index_for_key_between_keys();
    test_find_position_should_return_end_for_key_after_all();
    test_find_position_should_find_existing_keys();

    test_get_key_should_point_into_node();

    test_get_offset_should_return_zero_for_first_entry();

    test_get_size_should_return_header_size_for_empty_node();
    test_get_size_should_count_header_ptrs_offsets_and_entries();

    test_leaf_delete_should_delete_first_entry();
    test_leaf_delete_should_delete_middle_entry();
    test_leaf_delete_should_delete_last_entry();

    test_leaf_insert_should_insert_at_start();
    test_leaf_insert_should_insert_in_middle();
    test_leaf_insert_should_insert_at_end();
    test_leaf_insert_should_keep_old_node();

    test_leaf_update_should_replace_value();
    test_leaf_update_should_keep_old_node();

    test_merge_should_merge_leaves();
    test_merge_should_merge_internal_nodes();
    test_merge_should_keep_old_nodes();

    test_replace_children_should_replace_child_with_one();
    test_replace_children_should_replace_child_with_two();
    test_replace_children_should_replace_child_with_three();
    test_replace_children_should_replace_first_child();
    test_replace_children_should_replace_last_child();
    test_replace_children_should_replace_first_two_children_with_one();
    test_replace_children_should_replace_last_two_children_with_one();
    test_replace_children_should_keep_old_node();

    test_set_entry_should_store_leaf_entries();
    test_set_entry_should_store_internal_entries();

    test_set_key_count_should_be_read_by_get_key_count();
    test_set_key_count_should_write_little_endian_after_type();
    test_set_key_count_should_keep_type();

    test_set_kv_should_be_read_by_get_key_and_get_val();
    test_set_kv_should_store_empty_value();
    test_set_kv_should_store_entries_in_sequence();
    test_set_kv_should_set_next_offset();
    test_set_kv_should_write_sizes_before_data();
    test_set_kv_should_write_key_then_value();

    test_set_offset_should_be_read_by_get_offset();
    test_set_offset_should_write_after_ptrs();
    test_set_offset_should_keep_ptrs();

    test_set_ptr_should_be_read_by_get_ptr();
    test_set_ptr_should_keep_other_ptrs();
    test_set_ptr_should_write_after_header();
    test_set_ptr_should_keep_header();

    test_set_type_should_be_read_by_get_type();
    test_set_type_should_write_little_endian_at_start();

    test_split_should_return_one_node_when_it_fits();
    test_split_should_split_in_two();
    test_split_should_split_in_three();
    test_split_should_keep_heavy_left_half_alone();

    printf("ok\n");
    return 0;
}

static void test_copy_entries_should_do_nothing_for_zero_entries(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};
    uint8_t untouched[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    node_copy_entries(new, 0, old, 0, 0);

    assert(memcmp(new, untouched, BTREE_PAGE_SIZE) == 0);
}

static void test_copy_entries_should_copy_whole_node(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);
    node_set_type(new, NODE_LEAF);
    node_set_key_count(new, 3);

    node_copy_entries(new, 0, old, 0, 3);

    assert(node_get_size(new) == node_get_size(old));
    assert(memcmp(new, old, node_get_size(old)) == 0);
}

static void test_copy_entries_should_append_after_existing_entries(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);
    node_set_key_count(new, 3);
    node_set_entry(new, 0, 9, str("x"), str("xxxx"));

    node_copy_entries(new, 1, old, 1, 2);

    assert(slice_compare(node_get_key(new, 0), str("x")) == 0);
    assert(node_get_ptr(new, 1) == 2);
    assert(slice_compare(node_get_key(new, 1), str("b")) == 0);
    assert(slice_compare(node_get_val(new, 1), str("22")) == 0);
    assert(node_get_ptr(new, 2) == 3);
    assert(slice_compare(node_get_key(new, 2), str("c")) == 0);
    assert(slice_compare(node_get_val(new, 2), str("333")) == 0);
}

static void test_find_position_should_return_start_for_empty_node(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 0);

    assert_position(node_find_position(node, str("a")), 0, false);
}

static void test_find_position_should_return_start_for_key_before_all(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    build_old_node(node);

    assert_position(node_find_position(node, str("0")), 0, false);
}

static void test_find_position_should_return_next_index_for_key_between_keys(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    build_old_node(node);

    assert_position(node_find_position(node, str("aa")), 1, false);
    assert_position(node_find_position(node, str("bb")), 2, false);
}

static void test_find_position_should_return_end_for_key_after_all(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    build_old_node(node);

    assert_position(node_find_position(node, str("d")), 3, false);
}

static void test_find_position_should_find_existing_keys(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    build_old_node(node);

    assert_position(node_find_position(node, str("a")), 0, true);
    assert_position(node_find_position(node, str("b")), 1, true);
    assert_position(node_find_position(node, str("c")), 2, true);
}

static void test_get_key_should_point_into_node(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 1);
    node_set_kv(node, 0, str("ab"), str("xyz"));

    assert(node_get_key(node, 0).data == node + 18);
}

static void test_get_offset_should_return_zero_for_first_entry(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    assert(node_get_offset(node, 0) == 0);
}

static void test_get_size_should_return_header_size_for_empty_node(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 0);

    assert(node_get_size(node) == NODE_HEADER_SIZE);
}

static void test_get_size_should_count_header_ptrs_offsets_and_entries(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_entry(node, 0, 0, str("a"), str("1"));
    node_set_entry(node, 1, 0, str("bb"), str("22"));

    assert(node_get_size(node) == NODE_HEADER_SIZE
                                + 2 * (NODE_POINTER_SIZE + NODE_OFFSET_SIZE)
                                + (NODE_KV_SIZES_SIZE + 1 + 1)
                                + (NODE_KV_SIZES_SIZE + 2 + 2));
}

static void test_leaf_delete_should_delete_first_entry(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_delete(new, old, 0);

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 2);
    assert_entry(new, 0, "b", "22");
    assert_entry(new, 1, "c", "333");
}

static void test_leaf_delete_should_delete_middle_entry(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_delete(new, old, 1);

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 2);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "c", "333");
}

static void test_leaf_delete_should_delete_last_entry(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_delete(new, old, 2);

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 2);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "b", "22");
}

static void test_leaf_insert_should_insert_at_start(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_insert(new, old, 0, str("0"), str("new"));

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 4);
    assert_entry(new, 0, "0", "new");
    assert_entry(new, 1, "a", "1");
    assert_entry(new, 2, "b", "22");
    assert_entry(new, 3, "c", "333");
}

static void test_leaf_insert_should_insert_in_middle(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_insert(new, old, 2, str("bb"), str("new"));

    assert(node_get_key_count(new) == 4);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "b", "22");
    assert_entry(new, 2, "bb", "new");
    assert_entry(new, 3, "c", "333");
}

static void test_leaf_insert_should_insert_at_end(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_insert(new, old, 3, str("d"), str("new"));

    assert(node_get_key_count(new) == 4);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "b", "22");
    assert_entry(new, 2, "c", "333");
    assert_entry(new, 3, "d", "new");
}

static void test_leaf_insert_should_keep_old_node(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t before[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);
    memcpy(before, old, BTREE_PAGE_SIZE);

    leaf_insert(new, old, 1, str("aa"), str("new"));

    assert(memcmp(old, before, BTREE_PAGE_SIZE) == 0);
}

static void test_leaf_update_should_replace_value(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);

    leaf_update(new, old, 1, str("b"), str("updated"));

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 3);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "b", "updated");
    assert_entry(new, 2, "c", "333");
}

static void test_leaf_update_should_keep_old_node(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t before[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_old_node(old);
    memcpy(before, old, BTREE_PAGE_SIZE);

    leaf_update(new, old, 1, str("b"), str("updated"));

    assert(memcmp(old, before, BTREE_PAGE_SIZE) == 0);
}

static void test_merge_should_merge_leaves(void) {
    uint8_t left[BTREE_PAGE_SIZE] = {0};
    uint8_t right[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    node_set_type(left, NODE_LEAF);
    node_set_key_count(left, 2);
    node_set_entry(left, 0, 0, str("a"), str("1"));
    node_set_entry(left, 1, 0, str("b"), str("22"));

    node_set_type(right, NODE_LEAF);
    node_set_key_count(right, 1);
    node_set_entry(right, 0, 0, str("c"), str("333"));

    node_merge(new, left, right);

    assert(node_get_type(new) == NODE_LEAF);
    assert(node_get_key_count(new) == 3);
    assert_entry(new, 0, "a", "1");
    assert_entry(new, 1, "b", "22");
    assert_entry(new, 2, "c", "333");
}

static void test_merge_should_merge_internal_nodes(void) {
    uint8_t left[BTREE_PAGE_SIZE] = {0};
    uint8_t right[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    node_set_type(left, NODE_INTERNAL);
    node_set_key_count(left, 2);
    node_set_entry(left, 0, 5, str(""), (slice){0});
    node_set_entry(left, 1, 9, str("f"), (slice){0});

    node_set_type(right, NODE_INTERNAL);
    node_set_key_count(right, 1);
    node_set_entry(right, 0, 2, str("p"), (slice){0});

    node_merge(new, left, right);

    assert(node_get_type(new) == NODE_INTERNAL);
    assert(node_get_key_count(new) == 3);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 9, "f");
    assert_child(new, 2, 2, "p");
}

static void test_merge_should_keep_old_nodes(void) {
    uint8_t left[BTREE_PAGE_SIZE] = {0};
    uint8_t right[BTREE_PAGE_SIZE] = {0};
    uint8_t left_before[BTREE_PAGE_SIZE] = {0};
    uint8_t right_before[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    node_set_type(left, NODE_LEAF);
    node_set_key_count(left, 1);
    node_set_entry(left, 0, 0, str("a"), str("1"));

    node_set_type(right, NODE_LEAF);
    node_set_key_count(right, 1);
    node_set_entry(right, 0, 0, str("b"), str("2"));

    memcpy(left_before, left, BTREE_PAGE_SIZE);
    memcpy(right_before, right, BTREE_PAGE_SIZE);

    node_merge(new, left, right);

    assert(memcmp(left, left_before, BTREE_PAGE_SIZE) == 0);
    assert(memcmp(right, right_before, BTREE_PAGE_SIZE) == 0);
}

static void test_replace_children_should_replace_child_with_one(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 1, 1, (child_ref[]){{12, str("f")}}, 1);

    assert(node_get_type(new) == NODE_INTERNAL);
    assert(node_get_key_count(new) == 3);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 12, "f");
    assert_child(new, 2, 2, "p");
}

static void test_replace_children_should_replace_child_with_two(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 1, 1, (child_ref[]){{12, str("f")}, {13, str("k")}}, 2);

    assert(node_get_key_count(new) == 4);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 12, "f");
    assert_child(new, 2, 13, "k");
    assert_child(new, 3, 2, "p");
}

static void test_replace_children_should_replace_child_with_three(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 1, 1, (child_ref[]){{12, str("f")}, {13, str("h")}, {14, str("k")}}, 3);

    assert(node_get_key_count(new) == 5);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 12, "f");
    assert_child(new, 2, 13, "h");
    assert_child(new, 3, 14, "k");
    assert_child(new, 4, 2, "p");
}

static void test_replace_children_should_replace_first_child(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 0, 1, (child_ref[]){{20, str("")}, {21, str("c")}}, 2);

    assert(node_get_key_count(new) == 4);
    assert_child(new, 0, 20, "");
    assert_child(new, 1, 21, "c");
    assert_child(new, 2, 9, "f");
    assert_child(new, 3, 2, "p");
}

static void test_replace_children_should_replace_last_child(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 2, 1, (child_ref[]){{30, str("p")}, {31, str("t")}}, 2);

    assert(node_get_key_count(new) == 4);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 9, "f");
    assert_child(new, 2, 30, "p");
    assert_child(new, 3, 31, "t");
}

static void test_replace_children_should_replace_first_two_children_with_one(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 0, 2, (child_ref[]){{40, str("")}}, 1);

    assert(node_get_type(new) == NODE_INTERNAL);
    assert(node_get_key_count(new) == 2);
    assert_child(new, 0, 40, "");
    assert_child(new, 1, 2, "p");
}

static void test_replace_children_should_replace_last_two_children_with_one(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t new[BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);

    node_replace_children(new, old, 1, 2, (child_ref[]){{40, str("f")}}, 1);

    assert(node_get_type(new) == NODE_INTERNAL);
    assert(node_get_key_count(new) == 2);
    assert_child(new, 0, 5, "");
    assert_child(new, 1, 40, "f");
}

static void test_replace_children_should_keep_old_node(void) {
    uint8_t old[BTREE_PAGE_SIZE] = {0};
    uint8_t before[BTREE_PAGE_SIZE] = {0};
    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    build_internal_node(old);
    memcpy(before, old, BTREE_PAGE_SIZE);

    node_replace_children(new, old, 1, 1, (child_ref[]){{12, str("f")}, {13, str("k")}}, 2);

    assert(memcmp(old, before, BTREE_PAGE_SIZE) == 0);
}

static void test_set_entry_should_store_leaf_entries(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_LEAF);
    node_set_key_count(node, 2);

    node_set_entry(node, 0, 0, str("a"), str("1"));
    node_set_entry(node, 1, 0, str("bb"), str("22"));

    assert(node_get_ptr(node, 0) == 0);
    assert(node_get_ptr(node, 1) == 0);
    assert(slice_compare(node_get_key(node, 0), str("a")) == 0);
    assert(slice_compare(node_get_val(node, 0), str("1")) == 0);
    assert(slice_compare(node_get_key(node, 1), str("bb")) == 0);
    assert(slice_compare(node_get_val(node, 1), str("22")) == 0);
}

static void test_set_entry_should_store_internal_entries(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_INTERNAL);
    node_set_key_count(node, 2);

    node_set_entry(node, 0, 5, str(""), (slice){0});
    node_set_entry(node, 1, 9, str("f"), (slice){0});

    assert(node_get_ptr(node, 0) == 5);
    assert(node_get_ptr(node, 1) == 9);
    assert(slice_compare(node_get_key(node, 0), str("")) == 0);
    assert(slice_compare(node_get_key(node, 1), str("f")) == 0);
    assert(node_get_val(node, 0).len == 0);
    assert(node_get_val(node, 1).len == 0);
}

static void test_set_key_count_should_be_read_by_get_key_count(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 0x0102);

    assert(node_get_key_count(node) == 0x0102);
}

static void test_set_key_count_should_write_little_endian_after_type(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 0x0102);

    assert(node[2] == 0x02);
    assert(node[3] == 0x01);
}

static void test_set_key_count_should_keep_type(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_INTERNAL);

    node_set_key_count(node, 7);

    assert(node_get_type(node) == NODE_INTERNAL);
}

static void test_set_kv_should_be_read_by_get_key_and_get_val(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 1);

    node_set_kv(node, 0, str("k1"), str("hello"));

    assert(slice_compare(node_get_key(node, 0), str("k1")) == 0);
    assert(slice_compare(node_get_val(node, 0), str("hello")) == 0);
}

static void test_set_kv_should_store_empty_value(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 1);

    node_set_kv(node, 0, str("k"), (slice){0});

    assert(slice_compare(node_get_key(node, 0), str("k")) == 0);
    assert(node_get_val(node, 0).len == 0);
}

static void test_set_kv_should_store_entries_in_sequence(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_kv(node, 0, str("a"), str("1"));
    node_set_kv(node, 1, str("bb"), str("22"));

    assert(slice_compare(node_get_key(node, 0), str("a")) == 0);
    assert(slice_compare(node_get_val(node, 0), str("1")) == 0);
    assert(slice_compare(node_get_key(node, 1), str("bb")) == 0);
    assert(slice_compare(node_get_val(node, 1), str("22")) == 0);
}

static void test_set_kv_should_set_next_offset(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_kv(node, 0, str("a"), str("1"));
    node_set_kv(node, 1, str("bb"), str("22"));

    assert(node_get_offset(node, 1) == 4 + 1 + 1);
    assert(node_get_offset(node, 2) == 6 + 4 + 2 + 2);
}

static void test_set_kv_should_write_sizes_before_data(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 1);

    node_set_kv(node, 0, str("ab"), str("xyz"));

    assert(node[14] == 2);
    assert(node[16] == 3);
}

static void test_set_kv_should_write_key_then_value(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 1);

    node_set_kv(node, 0, str("ab"), str("xyz"));

    assert(memcmp(node + 18, "abxyz", 5) == 0);
}

static void test_set_offset_should_be_read_by_get_offset(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_offset(node, 1, 12);
    node_set_offset(node, 2, 30);

    assert(node_get_offset(node, 1) == 12);
    assert(node_get_offset(node, 2) == 30);
}

static void test_set_offset_should_write_after_ptrs(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_offset(node, 1, 0x11);
    node_set_offset(node, 2, 0x22);

    assert(node[20] == 0x11);
    assert(node[22] == 0x22);
}

static void test_set_offset_should_keep_ptrs(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);
    node_set_ptr(node, 0, UINT64_MAX);
    node_set_ptr(node, 1, UINT64_MAX);

    node_set_offset(node, 1, UINT16_MAX);
    node_set_offset(node, 2, UINT16_MAX);

    assert(node_get_ptr(node, 0) == UINT64_MAX);
    assert(node_get_ptr(node, 1) == UINT64_MAX);
}

static void test_set_ptr_should_be_read_by_get_ptr(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 3);

    node_set_ptr(node, 0, 5);
    node_set_ptr(node, 2, 0x0102030405060708);

    assert(node_get_ptr(node, 0) == 5);
    assert(node_get_ptr(node, 2) == 0x0102030405060708);
}

static void test_set_ptr_should_keep_other_ptrs(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 3);

    node_set_ptr(node, 0, 5);
    node_set_ptr(node, 2, 0x0102030405060708);

    assert(node_get_ptr(node, 1) == 0);
}

static void test_set_ptr_should_write_after_header(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_key_count(node, 2);

    node_set_ptr(node, 0, 0x11);
    node_set_ptr(node, 1, 0x22);

    assert(node[4] == 0x11);
    assert(node[12] == 0x22);
}

static void test_set_ptr_should_keep_header(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_INTERNAL);
    node_set_key_count(node, 1);

    node_set_ptr(node, 0, UINT64_MAX);

    assert(node_get_type(node) == NODE_INTERNAL);
    assert(node_get_key_count(node) == 1);
}

static void test_set_type_should_be_read_by_get_type(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_LEAF);

    assert(node_get_type(node) == NODE_LEAF);
}

static void test_set_type_should_write_little_endian_at_start(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_LEAF);

    assert(node[0] == NODE_LEAF);
    assert(node[1] == 0);
}

static void test_split_should_return_one_node_when_it_fits(void) {
    uint8_t old[2 * BTREE_PAGE_SIZE] = {0};
    uint8_t out[3][BTREE_PAGE_SIZE];

    build_old_node(old);

    uint16_t count = node_split(old, out);

    assert(count == 1);
    assert(memcmp(out[0], old, node_get_size(old)) == 0);
}

static void test_split_should_split_in_two(void) {
    uint8_t old[2 * BTREE_PAGE_SIZE] = {0};
    uint8_t out[3][BTREE_PAGE_SIZE];

    node_set_type(old, NODE_LEAF);
    node_set_key_count(old, 3);
    node_set_entry(old, 0, 0, str("a"), val_of_size(1500));
    node_set_entry(old, 1, 0, str("b"), val_of_size(1500));
    node_set_entry(old, 2, 0, str("c"), val_of_size(1500));

    uint16_t count = node_split(old, out);

    assert(count == 2);
    assert_fits_in_page(out[0]);
    assert_fits_in_page(out[1]);
    assert(node_get_type(out[0]) == NODE_LEAF);
    assert(node_get_type(out[1]) == NODE_LEAF);
    assert(node_get_key_count(out[0]) + node_get_key_count(out[1]) == 3);
    assert(slice_compare(node_get_key(out[0], 0), str("a")) == 0);
    assert(slice_compare(node_get_key(out[1], node_get_key_count(out[1]) - 1), str("c")) == 0);
}

static void test_split_should_split_in_three(void) {
    uint8_t old[2 * BTREE_PAGE_SIZE] = {0};
    uint8_t out[3][BTREE_PAGE_SIZE];

    node_set_type(old, NODE_LEAF);
    node_set_key_count(old, 3);
    node_set_entry(old, 0, 0, str("a"), val_of_size(3000));
    node_set_entry(old, 1, 0, str("b"), val_of_size(3000));
    node_set_entry(old, 2, 0, str("c"), val_of_size(2000));

    uint16_t count = node_split(old, out);

    assert(count == 3);
    assert_fits_in_page(out[0]);
    assert_fits_in_page(out[1]);
    assert_fits_in_page(out[2]);
    assert(slice_compare(node_get_key(out[0], 0), str("a")) == 0);
    assert(slice_compare(node_get_key(out[1], 0), str("b")) == 0);
    assert(slice_compare(node_get_key(out[2], 0), str("c")) == 0);
}

static void test_split_should_keep_heavy_left_half_alone(void) {
    uint8_t old[2 * BTREE_PAGE_SIZE] = {0};
    uint8_t out[3][BTREE_PAGE_SIZE];

    node_set_type(old, NODE_LEAF);
    node_set_key_count(old, 4);
    node_set_entry(old, 0, 0, str("a"), val_of_size(3000));
    node_set_entry(old, 1, 0, str("b"), val_of_size(3000));
    node_set_entry(old, 2, 0, str("c"), val_of_size(1));
    node_set_entry(old, 3, 0, str("d"), val_of_size(1));

    uint16_t count = node_split(old, out);

    assert(count == 2);
    assert(node_get_key_count(out[0]) == 1);
    assert(node_get_key_count(out[1]) == 3);
    assert(slice_compare(node_get_key(out[1], 0), str("b")) == 0);
}

static void build_old_node(uint8_t *old) {
    node_set_type(old, NODE_LEAF);
    node_set_key_count(old, 3);

    node_set_entry(old, 0, 1, str("a"), str("1"));
    node_set_entry(old, 1, 2, str("b"), str("22"));
    node_set_entry(old, 2, 3, str("c"), str("333"));
}

static void assert_entry(const uint8_t *node, uint16_t i, const char *key, const char *val) {
    assert(slice_compare(node_get_key(node, i), str(key)) == 0);
    assert(slice_compare(node_get_val(node, i), str(val)) == 0);
}

static void assert_position(position p, uint16_t index, bool found) {
    assert(p.index == index);
    assert(p.found == found);
}

static void assert_fits_in_page(const uint8_t *node) {
    assert(node_get_size(node) <= BTREE_PAGE_SIZE);
}

static void build_internal_node(uint8_t *node) {
    node_set_type(node, NODE_INTERNAL);
    node_set_key_count(node, 3);

    node_set_entry(node, 0, 5, str(""), (slice){0});
    node_set_entry(node, 1, 9, str("f"), (slice){0});
    node_set_entry(node, 2, 2, str("p"), (slice){0});
}

static void assert_child(const uint8_t *node, uint16_t i, uint64_t id, const char *key) {
    assert(node_get_ptr(node, i) == id);
    assert(slice_compare(node_get_key(node, i), str(key)) == 0);
    assert(node_get_val(node, i).len == 0);
}
