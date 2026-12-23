#include "btree.h"

#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"
#include "node.h"
#include "pager_memory.h"

static void test_init_creates_sentinel_leaf(void);
static void test_first_insert(void);
static void test_insert_several(void);
static void test_insert_existing_key_updates(void);
static void test_missing_key(void);
static void test_many_inserts_grow_the_tree(void);
static void test_large_values(void);

static void assert_lookup(btree *tree, const char *key, const char *val);
static bool lookup(btree *tree, slice key, slice *val);

int main(void) {
    test_init_creates_sentinel_leaf();
    test_first_insert();
    test_insert_several();
    test_insert_existing_key_updates();
    test_missing_key();

    test_many_inserts_grow_the_tree();
    test_large_values();

    printf("ok\n");
    return 0;
}

static void test_init_creates_sentinel_leaf(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);

    btree_init(&tree, &mem.base);

    const uint8_t *root = pager_get(tree.pager, tree.root);
    assert(node_get_type(root) == NODE_LEAF);
    assert(node_get_key_count(root) == 1);
    assert(node_get_key(root, 0).len == 0);

    memory_pager_destroy(&mem);
}

static void test_first_insert(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    btree_insert(&tree, str("a"), str("1"));

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);
    assert_lookup(&tree, "a", "1");

    memory_pager_destroy(&mem);
}

static void test_insert_several(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    btree_insert(&tree, str("b"), str("2"));
    btree_insert(&tree, str("a"), str("1"));
    btree_insert(&tree, str("c"), str("3"));

    assert_lookup(&tree, "a", "1");
    assert_lookup(&tree, "b", "2");
    assert_lookup(&tree, "c", "3");

    memory_pager_destroy(&mem);
}

static void test_insert_existing_key_updates(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    btree_insert(&tree, str("a"), str("1"));
    btree_insert(&tree, str("a"), str("updated"));

    assert_lookup(&tree, "a", "updated");
    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);

    memory_pager_destroy(&mem);
}

static void test_missing_key(void) {
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    btree_insert(&tree, str("b"), str("2"));

    assert(!lookup(&tree, str("a"), &found));
    assert(!lookup(&tree, str("c"), &found));

    memory_pager_destroy(&mem);
}

static void test_many_inserts_grow_the_tree(void) {
    memory_pager mem;
    btree tree;
    char key[16];
    char val[16];
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);
        btree_insert(&tree, str(key), str(val));
    }

    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_INTERNAL);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);
        assert_lookup(&tree, key, val);
    }

    memory_pager_destroy(&mem);
}

static void test_large_values(void) {
    static uint8_t big[BTREE_MAX_VAL_SIZE];
    memory_pager mem;
    btree tree;
    slice found;
    char key[16];
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    for (int i = 0; i < 20; i++) {
        snprintf(key, sizeof key, "big%02d", i);
        btree_insert(&tree, str(key), (slice){big, BTREE_MAX_VAL_SIZE});
    }

    for (int i = 0; i < 20; i++) {
        snprintf(key, sizeof key, "big%02d", i);
        assert(lookup(&tree, str(key), &found));
        assert(found.len == BTREE_MAX_VAL_SIZE);
    }

    memory_pager_destroy(&mem);
}

static void assert_lookup(btree *tree, const char *key, const char *val) {
    slice found;

    assert(lookup(tree, str(key), &found));
    assert(slice_compare(found, str(val)) == 0);
}

static bool lookup(btree *tree, slice key, slice *val) {
    const uint8_t *node = pager_get(tree->pager, tree->root);

    while (node_get_type(node) == NODE_INTERNAL) {
        position p = node_find_position(node, key);
        uint16_t child = p.found ? p.index : (uint16_t)(p.index - 1);
        node = pager_get(tree->pager, node_get_ptr(node, child));
    }

    position p = node_find_position(node, key);

    if (p.found) {
        *val = node_get_val(node, p.index);
    }

    return p.found;
}
