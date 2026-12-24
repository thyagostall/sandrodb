#include "btree.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "helpers.h"
#include "node.h"
#include "pager_memory.h"

enum { NUMBERED = 2000, LONG = 60 };

static char numbered_keys[NUMBERED][16];
static char numbered_vals[NUMBERED][16];
static entry numbered[NUMBERED];
static char long_keys[LONG][BTREE_MAX_KEY_SIZE];
static entry long_kvs[LONG];
static char growing_keys[5][BTREE_MAX_KEY_SIZE];
static entry growing_kvs[5];

static void test_delete_existing_key(void);
static void test_delete_missing_key(void);
static void test_delete_invalid_key(void);
static void test_delete_all_keys_shrinks_tree(void);
static void test_delete_missing_key_in_deep_tree(void);
static void test_delete_descending_merges_left(void);
static void test_delete_first_key_of_leaf(void);
static void test_delete_then_reinsert(void);
static void test_delete_long_keys_ascending(void);
static void test_delete_long_keys_descending(void);
static void test_delete_empties_only_child_and_shrinks_two_levels(void);
static void test_delete_keeps_middle_child_between_full_siblings(void);
static void test_delete_keeps_last_child_next_to_full_left_sibling(void);
static void test_delete_with_longer_parent_key_splits_root(void);
static void test_delete_with_longer_parent_key_splits_internal_node(void);

static void insert_numbered(btree *tree);
static void insert_long_keys(btree *tree);
static void store_growing_key_leaves(memory_pager *mem, uint64_t leaves[5]);
static uint64_t store_sentinel_leaf(memory_pager *mem);
static uint64_t store_leaf(memory_pager *mem, const entry *kvs, uint16_t count);
static uint64_t store_internal(memory_pager *mem, const uint64_t *children, uint16_t count);

int main(void) {
    test_delete_existing_key();
    test_delete_missing_key();
    test_delete_invalid_key();
    test_delete_all_keys_shrinks_tree();
    test_delete_missing_key_in_deep_tree();
    test_delete_descending_merges_left();
    test_delete_first_key_of_leaf();
    test_delete_then_reinsert();
    test_delete_long_keys_ascending();
    test_delete_long_keys_descending();
    test_delete_empties_only_child_and_shrinks_two_levels();
    test_delete_keeps_middle_child_between_full_siblings();
    test_delete_keeps_last_child_next_to_full_left_sibling();
    test_delete_with_longer_parent_key_splits_root();
    test_delete_with_longer_parent_key_splits_internal_node();

    printf("ok\n");
    return 0;
}

static void test_delete_existing_key(void) {
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);
    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);
    assert(btree_insert(&tree, str("c"), str("3")) == BTREE_OK);

    assert(btree_delete(&tree, str("b")) == BTREE_OK);

    assert(btree_get(&tree, str("b"), &found) == BTREE_NOT_FOUND);
    assert_get(&tree, "a", "1");
    assert_get(&tree, "c", "3");
    assert_tree_matches(&tree, &mem, (entry[]){{str("a"), str("1")}, {str("c"), str("3")}}, 2);

    memory_pager_destroy(&mem);
}

static void test_delete_missing_key(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert(btree_delete(&tree, str("z")) == BTREE_NOT_FOUND);

    assert_get(&tree, "a", "1");
    assert_tree_matches(&tree, &mem, (entry[]){{str("a"), str("1")}}, 1);

    memory_pager_destroy(&mem);
}

static void test_delete_invalid_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_delete(&tree, str("")) == BTREE_KEY_INVALID);
    assert(btree_delete(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}) == BTREE_KEY_INVALID);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 1);

    memory_pager_destroy(&mem);
}

static void test_delete_all_keys_shrinks_tree(void) {
    memory_pager mem;
    btree tree;
    slice found;
    char key[16];
    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        assert(btree_insert(&tree, str(key), str("v")) == BTREE_OK);
    }

    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_INTERNAL);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        assert(btree_delete(&tree, str(key)) == BTREE_OK);
    }

    const uint8_t *root = pager_get(tree.pager, tree.root);
    assert(node_get_type(root) == NODE_LEAF);
    assert(node_get_key_count(root) == 1);
    assert(node_get_key(root, 0).len == 0);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        assert(btree_get(&tree, str(key), &found) == BTREE_NOT_FOUND);
    }

    assert_tree_matches(&tree, &mem, NULL, 0);

    memory_pager_destroy(&mem);
}

static void test_delete_missing_key_in_deep_tree(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_numbered(&tree);

    assert(tree_height(&tree) >= 2);

    assert(btree_delete(&tree, str("key00500x")) == BTREE_NOT_FOUND);
    assert(btree_delete(&tree, str("zzz")) == BTREE_NOT_FOUND);

    assert_tree_matches(&tree, &mem, numbered, NUMBERED);

    memory_pager_destroy(&mem);
}

static void test_delete_descending_merges_left(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_numbered(&tree);

    for (int i = NUMBERED - 1; i >= NUMBERED / 2; i--) {
        assert(btree_delete(&tree, numbered[i].key) == BTREE_OK);
    }

    assert_tree_matches(&tree, &mem, numbered, NUMBERED / 2);

    for (int i = NUMBERED / 2 - 1; i >= 0; i--) {
        assert(btree_delete(&tree, numbered[i].key) == BTREE_OK);
    }

    assert(tree_height(&tree) == 1);
    assert_tree_matches(&tree, &mem, NULL, 0);

    memory_pager_destroy(&mem);
}

static void test_delete_first_key_of_leaf(void) {
    static entry expected[NUMBERED - 1];
    char first[16] = {0};
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_numbered(&tree);

    const uint8_t *root = pager_get(tree.pager, tree.root);
    slice first_key = node_get_key(pager_get(tree.pager, node_get_ptr(root, 1)), 0);
    memcpy(first, first_key.data, first_key.len);
    int index = atoi(first + 3);

    memcpy(expected, numbered, (size_t)index * sizeof *expected);
    memcpy(expected + index, numbered + index + 1, (size_t)(NUMBERED - index - 1) * sizeof *expected);

    assert(btree_delete(&tree, str(first)) == BTREE_OK);

    assert_tree_matches(&tree, &mem, expected, NUMBERED - 1);

    memory_pager_destroy(&mem);
}

static void test_delete_then_reinsert(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_numbered(&tree);

    assert(btree_delete(&tree, numbered[1000].key) == BTREE_OK);
    assert(btree_insert(&tree, numbered[1000].key, numbered[1000].val) == BTREE_OK);

    assert_tree_matches(&tree, &mem, numbered, NUMBERED);

    memory_pager_destroy(&mem);
}

static void test_delete_long_keys_ascending(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_long_keys(&tree);

    for (int i = 0; i < LONG / 2; i++) {
        assert(btree_delete(&tree, long_kvs[i].key) == BTREE_OK);
    }

    assert_tree_matches(&tree, &mem, long_kvs + LONG / 2, LONG / 2);

    for (int i = LONG / 2; i < LONG; i++) {
        assert(btree_delete(&tree, long_kvs[i].key) == BTREE_OK);
    }

    assert(tree_height(&tree) == 1);
    assert_tree_matches(&tree, &mem, NULL, 0);

    memory_pager_destroy(&mem);
}

static void test_delete_long_keys_descending(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_long_keys(&tree);

    for (int i = LONG - 1; i >= LONG / 2; i--) {
        assert(btree_delete(&tree, long_kvs[i].key) == BTREE_OK);
    }

    assert_tree_matches(&tree, &mem, long_kvs, LONG / 2);

    for (int i = LONG / 2 - 1; i >= 0; i--) {
        assert(btree_delete(&tree, long_kvs[i].key) == BTREE_OK);
    }

    assert(tree_height(&tree) == 1);
    assert_tree_matches(&tree, &mem, NULL, 0);

    memory_pager_destroy(&mem);
}

static void test_delete_empties_only_child_and_shrinks_two_levels(void) {
    memory_pager mem;

    memory_pager_init(&mem);

    uint64_t left = store_internal(&mem, (uint64_t[]){store_sentinel_leaf(&mem)}, 1);
    uint64_t only_child = store_leaf(&mem, (entry[]){{str("m"), str("1")}}, 1);
    uint64_t right = store_internal(&mem, (uint64_t[]){only_child}, 1);
    btree tree = {.pager = &mem.base, .root = store_internal(&mem, (uint64_t[]){left, right}, 2)};

    assert(btree_delete(&tree, str("m")) == BTREE_OK);

    assert(tree_height(&tree) == 1);
    assert_tree_matches(&tree, &mem, NULL, 0);

    memory_pager_destroy(&mem);
}

static void test_delete_keeps_middle_child_between_full_siblings(void) {
    entry left[] = {{str(""), str("")}, {str("a"), val_of_size(3000)}, {str("a2"), val_of_size(200)}};
    entry middle[] = {{str("b"), val_of_size(900)}, {str("b2"), val_of_size(10)}};
    entry right[] = {{str("c"), val_of_size(3000)}, {str("c2"), val_of_size(200)}};
    entry expected[] = {left[1], left[2], middle[0], right[0], right[1]};
    memory_pager mem;

    memory_pager_init(&mem);

    uint64_t leaves[] = {store_leaf(&mem, left, 3), store_leaf(&mem, middle, 2), store_leaf(&mem, right, 2)};
    btree tree = {.pager = &mem.base, .root = store_internal(&mem, leaves, 3)};

    assert(btree_delete(&tree, str("b2")) == BTREE_OK);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 3);
    assert_tree_matches(&tree, &mem, expected, 5);

    memory_pager_destroy(&mem);
}

static void test_delete_keeps_last_child_next_to_full_left_sibling(void) {
    entry left[] = {{str(""), str("")}, {str("a"), val_of_size(3000)}, {str("a2"), val_of_size(200)}};
    entry last[] = {{str("b"), val_of_size(900)}, {str("b2"), val_of_size(10)}};
    entry expected[] = {left[1], left[2], last[0]};
    memory_pager mem;

    memory_pager_init(&mem);

    uint64_t leaves[] = {store_leaf(&mem, left, 3), store_leaf(&mem, last, 2)};
    btree tree = {.pager = &mem.base, .root = store_internal(&mem, leaves, 2)};

    assert(btree_delete(&tree, str("b2")) == BTREE_OK);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);
    assert_tree_matches(&tree, &mem, expected, 3);

    memory_pager_destroy(&mem);
}

static void test_delete_with_longer_parent_key_splits_root(void) {
    uint64_t leaves[6];
    memory_pager mem;

    memory_pager_init(&mem);

    leaves[0] = store_sentinel_leaf(&mem);
    store_growing_key_leaves(&mem, leaves + 1);
    btree tree = {.pager = &mem.base, .root = store_internal(&mem, leaves, 6)};

    assert(tree_height(&tree) == 2);

    assert(btree_delete(&tree, str("00001")) == BTREE_OK);

    assert(tree_height(&tree) == 3);
    assert_tree_matches(&tree, &mem, growing_kvs, 5);

    memory_pager_destroy(&mem);
}

static void test_delete_with_longer_parent_key_splits_internal_node(void) {
    uint64_t leaves[5];
    memory_pager mem;

    memory_pager_init(&mem);

    uint64_t left = store_internal(&mem, (uint64_t[]){store_sentinel_leaf(&mem)}, 1);
    store_growing_key_leaves(&mem, leaves);
    uint64_t right = store_internal(&mem, leaves, 5);
    btree tree = {.pager = &mem.base, .root = store_internal(&mem, (uint64_t[]){left, right}, 2)};

    assert(btree_delete(&tree, str("00001")) == BTREE_OK);

    assert(tree_height(&tree) == 3);
    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 3);
    assert_tree_matches(&tree, &mem, growing_kvs, 5);

    memory_pager_destroy(&mem);
}

static void insert_numbered(btree *tree) {
    for (int i = 0; i < NUMBERED; i++) {
        snprintf(numbered_keys[i], sizeof numbered_keys[i], "key%05d", i);
        snprintf(numbered_vals[i], sizeof numbered_vals[i], "val%05d", i);
        numbered[i] = (entry){str(numbered_keys[i]), str(numbered_vals[i])};

        assert(btree_insert(tree, numbered[i].key, numbered[i].val) == BTREE_OK);
    }
}

static void insert_long_keys(btree *tree) {
    for (int i = 0; i < LONG; i++) {
        long_kvs[i] = (entry){long_key(long_keys[i], i), str("")};

        assert(btree_insert(tree, long_kvs[i].key, long_kvs[i].val) == BTREE_OK);
    }

    assert(tree_height(tree) >= 3);
}

static void store_growing_key_leaves(memory_pager *mem, uint64_t leaves[5]) {
    for (int i = 0; i < 5; i++) {
        growing_kvs[i] = (entry){long_key(growing_keys[i], i + 1), str("")};
    }

    growing_kvs[0].val = val_of_size(100);
    leaves[0] = store_leaf(mem, (entry[]){{str("00001"), str("1")}, growing_kvs[0]}, 2);

    for (int i = 1; i < 5; i++) {
        leaves[i] = store_leaf(mem, &growing_kvs[i], 1);
    }
}

static uint64_t store_sentinel_leaf(memory_pager *mem) {
    return store_leaf(mem, (entry[]){{str(""), str("")}}, 1);
}

static uint64_t store_leaf(memory_pager *mem, const entry *kvs, uint16_t count) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_LEAF);
    node_set_key_count(node, count);

    for (uint16_t i = 0; i < count; i++) {
        node_set_entry(node, i, 0, kvs[i].key, kvs[i].val);
    }

    return pager_new(&mem->base, node);
}

static uint64_t store_internal(memory_pager *mem, const uint64_t *children, uint16_t count) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_set_type(node, NODE_INTERNAL);
    node_set_key_count(node, count);

    for (uint16_t i = 0; i < count; i++) {
        slice first_key = node_get_key(pager_get(&mem->base, children[i]), 0);
        node_set_entry(node, i, children[i], first_key, str(""));
    }

    return pager_new(&mem->base, node);
}
