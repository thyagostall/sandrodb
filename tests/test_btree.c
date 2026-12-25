#include "btree.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"
#include "node.h"
#include "pager_memory.h"

enum { MANY = 2000 };

static void test_create_should_make_empty_tree(void);
static void test_get_should_reject_empty_key(void);
static void test_get_should_reject_too_long_key(void);
static void test_get_should_return_not_found_for_key_before_all(void);
static void test_get_should_return_not_found_for_key_after_all(void);
static void test_insert_should_reject_empty_key(void);
static void test_insert_should_reject_too_long_key(void);
static void test_insert_should_reject_too_long_value(void);
static void test_insert_should_store_first_key(void);
static void test_insert_should_store_keys_in_any_order(void);
static void test_insert_should_update_existing_key(void);
static void test_insert_should_not_duplicate_existing_key(void);
static void test_insert_should_store_max_size_key_and_value(void);
static void test_insert_should_store_large_values(void);
static void test_insert_should_split_when_update_grows_value(void);
static void test_insert_should_split_leaf_in_three(void);
static void test_insert_should_grow_root_into_internal_node(void);
static void test_insert_should_keep_all_keys_after_growing(void);
static void test_insert_should_grow_tree_to_height_three(void);

static void insert_many_keys(btree *tree);

int main(void) {
    test_create_should_make_empty_tree();

    test_get_should_reject_empty_key();
    test_get_should_reject_too_long_key();
    test_get_should_return_not_found_for_key_before_all();
    test_get_should_return_not_found_for_key_after_all();

    test_insert_should_reject_empty_key();
    test_insert_should_reject_too_long_key();
    test_insert_should_reject_too_long_value();
    test_insert_should_store_first_key();
    test_insert_should_store_keys_in_any_order();
    test_insert_should_update_existing_key();
    test_insert_should_not_duplicate_existing_key();
    test_insert_should_store_max_size_key_and_value();
    test_insert_should_store_large_values();
    test_insert_should_split_when_update_grows_value();
    test_insert_should_split_leaf_in_three();
    test_insert_should_grow_root_into_internal_node();
    test_insert_should_keep_all_keys_after_growing();
    test_insert_should_grow_tree_to_height_three();

    printf("ok\n");
    return 0;
}

static void test_create_should_make_empty_tree(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);

    btree_create(&tree, &mem.base);

    assert_tree_empty(&tree);

    memory_pager_destroy(&mem);
}

static void test_get_should_reject_empty_key(void) {
    memory_pager mem;
    btree tree;
    slice found;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_get(&tree, str(""), &found) == BTREE_KEY_INVALID);

    memory_pager_destroy(&mem);
}

static void test_get_should_reject_too_long_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;
    slice found;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_get(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}, &found) == BTREE_KEY_INVALID);

    memory_pager_destroy(&mem);
}

static void test_get_should_return_not_found_for_key_before_all(void) {
    memory_pager mem;
    btree tree;
    slice found;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);

    assert(btree_get(&tree, str("a"), &found) == BTREE_NOT_FOUND);

    memory_pager_destroy(&mem);
}

static void test_get_should_return_not_found_for_key_after_all(void) {
    memory_pager mem;
    btree tree;
    slice found;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);

    assert(btree_get(&tree, str("c"), &found) == BTREE_NOT_FOUND);

    memory_pager_destroy(&mem);
}

static void test_insert_should_reject_empty_key(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_insert(&tree, str(""), str("1")) == BTREE_KEY_INVALID);

    assert_tree_empty(&tree);

    memory_pager_destroy(&mem);
}

static void test_insert_should_reject_too_long_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_insert(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}, str("1")) == BTREE_KEY_INVALID);

    assert_tree_empty(&tree);

    memory_pager_destroy(&mem);
}

static void test_insert_should_reject_too_long_value(void) {
    static uint8_t long_val[BTREE_MAX_VAL_SIZE + 1];
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_insert(&tree, str("a"), (slice){long_val, BTREE_MAX_VAL_SIZE + 1}) == BTREE_VAL_INVALID);

    assert_tree_empty(&tree);

    memory_pager_destroy(&mem);
}

static void test_insert_should_store_first_key(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert_get(&tree, "a", "1");

    memory_pager_destroy(&mem);
}

static void test_insert_should_store_keys_in_any_order(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);
    assert(btree_insert(&tree, str("c"), str("3")) == BTREE_OK);

    assert_get(&tree, "a", "1");
    assert_get(&tree, "b", "2");
    assert_get(&tree, "c", "3");

    memory_pager_destroy(&mem);
}

static void test_insert_should_update_existing_key(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert(btree_insert(&tree, str("a"), str("updated")) == BTREE_OK);

    assert_get(&tree, "a", "updated");

    memory_pager_destroy(&mem);
}

static void test_insert_should_not_duplicate_existing_key(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert(btree_insert(&tree, str("a"), str("updated")) == BTREE_OK);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);

    memory_pager_destroy(&mem);
}

static void test_insert_should_store_max_size_key_and_value(void) {
    static char key[BTREE_MAX_KEY_SIZE];
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    entry entry = {long_key(key, 1), val_of_size(BTREE_MAX_VAL_SIZE)};

    assert(btree_insert(&tree, entry.key, entry.val) == BTREE_OK);

    assert_tree_matches(&tree, &mem, &entry, 1);

    memory_pager_destroy(&mem);
}

static void test_insert_should_store_large_values(void) {
    static uint8_t big[BTREE_MAX_VAL_SIZE];
    memory_pager mem;
    btree tree;
    slice found;
    char key[16];

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    for (int i = 0; i < 20; i++) {
        snprintf(key, sizeof key, "big%02d", i);
        assert(btree_insert(&tree, str(key), (slice){big, BTREE_MAX_VAL_SIZE}) == BTREE_OK);
    }

    for (int i = 0; i < 20; i++) {
        snprintf(key, sizeof key, "big%02d", i);
        assert(btree_get(&tree, str(key), &found) == BTREE_OK);
        assert(found.len == BTREE_MAX_VAL_SIZE);
    }

    memory_pager_destroy(&mem);
}

static void test_insert_should_split_when_update_grows_value(void) {
    entry expected[] = {
        {str("a"), val_of_size(2000)},
        {str("b"), val_of_size(3000)},
    };
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), val_of_size(2000)) == BTREE_OK);
    assert(btree_insert(&tree, str("b"), val_of_size(10)) == BTREE_OK);
    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_LEAF);

    assert(btree_insert(&tree, str("b"), val_of_size(3000)) == BTREE_OK);

    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_INTERNAL);
    assert_tree_matches(&tree, &mem, expected, 2);

    memory_pager_destroy(&mem);
}

static void test_insert_should_split_leaf_in_three(void) {
    entry expected[] = {
        {str("a"), val_of_size(2000)},
        {str("b"), val_of_size(3000)},
        {str("c"), val_of_size(2000)},
    };
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), val_of_size(2000)) == BTREE_OK);
    assert(btree_insert(&tree, str("c"), val_of_size(2000)) == BTREE_OK);

    assert(btree_insert(&tree, str("b"), val_of_size(3000)) == BTREE_OK);

    const uint8_t *root = pager_get(tree.pager, tree.root);
    assert(node_get_type(root) == NODE_INTERNAL);
    assert(node_get_key_count(root) == 3);
    assert_tree_matches(&tree, &mem, expected, 3);

    memory_pager_destroy(&mem);
}

static void test_insert_should_grow_root_into_internal_node(void) {
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_many_keys(&tree);

    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_INTERNAL);

    memory_pager_destroy(&mem);
}

static void test_insert_should_keep_all_keys_after_growing(void) {
    memory_pager mem;
    btree tree;
    char key[16];
    char val[16];

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    insert_many_keys(&tree);

    for (int i = 0; i < MANY; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);
        assert_get(&tree, key, val);
    }

    memory_pager_destroy(&mem);
}

static void test_insert_should_grow_tree_to_height_three(void) {
    static char keys[60][BTREE_MAX_KEY_SIZE];
    static entry expected[60];
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_create(&tree, &mem.base);

    for (int i = 0; i < 60; i++) {
        expected[i] = (entry){long_key(keys[i], i), str("")};

        assert(btree_insert(&tree, expected[i].key, expected[i].val) == BTREE_OK);
    }

    assert(tree_height(&tree) >= 3);
    assert_tree_matches(&tree, &mem, expected, 60);

    memory_pager_destroy(&mem);
}

static void insert_many_keys(btree *tree) {
    char key[16];
    char val[16];

    for (int i = 0; i < MANY; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);

        assert(btree_insert(tree, str(key), str(val)) == BTREE_OK);
    }
}
