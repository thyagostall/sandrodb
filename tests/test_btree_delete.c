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
static kv numbered[NUMBERED];
static char long_keys[LONG][BTREE_MAX_KEY_SIZE];
static kv long_kvs[LONG];

static void test_delete_existing_key(void);
static void test_delete_missing_key(void);
static void test_delete_invalid_key(void);
static void test_delete_all_keys_shrinks_the_tree(void);
static void test_delete_missing_key_in_deep_tree(void);
static void test_delete_descending_merges_left(void);
static void test_delete_first_key_of_a_leaf(void);
static void test_delete_then_reinsert(void);
static void test_delete_long_keys_ascending(void);
static void test_delete_long_keys_descending(void);

static void insert_numbered(btree *tree);
static void insert_long_keys(btree *tree);

int main(void) {
    test_delete_existing_key();
    test_delete_missing_key();
    test_delete_invalid_key();
    test_delete_all_keys_shrinks_the_tree();
    test_delete_missing_key_in_deep_tree();
    test_delete_descending_merges_left();
    test_delete_first_key_of_a_leaf();
    test_delete_then_reinsert();
    test_delete_long_keys_ascending();
    test_delete_long_keys_descending();

    printf("ok\n");
    return 0;
}

static void test_delete_existing_key(void) {
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);
    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);
    assert(btree_insert(&tree, str("c"), str("3")) == BTREE_OK);

    assert(btree_delete(&tree, str("b")) == BTREE_OK);

    assert(btree_get(&tree, str("b"), &found) == BTREE_NOT_FOUND);
    assert_get(&tree, "a", "1");
    assert_get(&tree, "c", "3");
    assert_tree_matches(&tree, &mem, (kv[]){{str("a"), str("1")}, {str("c"), str("3")}}, 2);

    memory_pager_destroy(&mem);
}

static void test_delete_missing_key(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert(btree_delete(&tree, str("z")) == BTREE_NOT_FOUND);

    assert_get(&tree, "a", "1");
    assert_tree_matches(&tree, &mem, (kv[]){{str("a"), str("1")}}, 1);

    memory_pager_destroy(&mem);
}

static void test_delete_invalid_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_delete(&tree, str("")) == BTREE_KEY_INVALID);
    assert(btree_delete(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}) == BTREE_KEY_INVALID);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 1);

    memory_pager_destroy(&mem);
}

static void test_delete_all_keys_shrinks_the_tree(void) {
    memory_pager mem;
    btree tree;
    slice found;
    char key[16];
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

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
    btree_init(&tree, &mem.base);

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
    btree_init(&tree, &mem.base);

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

static void test_delete_first_key_of_a_leaf(void) {
    static kv expected[NUMBERED - 1];
    char first[16] = {0};
    memory_pager mem;
    btree tree;

    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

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
    btree_init(&tree, &mem.base);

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
    btree_init(&tree, &mem.base);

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
    btree_init(&tree, &mem.base);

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

static void insert_numbered(btree *tree) {
    for (int i = 0; i < NUMBERED; i++) {
        snprintf(numbered_keys[i], sizeof numbered_keys[i], "key%05d", i);
        snprintf(numbered_vals[i], sizeof numbered_vals[i], "val%05d", i);
        numbered[i] = (kv){str(numbered_keys[i]), str(numbered_vals[i])};

        assert(btree_insert(tree, numbered[i].key, numbered[i].val) == BTREE_OK);
    }
}

static void insert_long_keys(btree *tree) {
    for (int i = 0; i < LONG; i++) {
        long_kvs[i] = (kv){long_key(long_keys[i], i), str("")};

        assert(btree_insert(tree, long_kvs[i].key, long_kvs[i].val) == BTREE_OK);
    }

    assert(tree_height(tree) >= 3);
}
