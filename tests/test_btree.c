#include "btree.h"

#include <assert.h>
#include <stddef.h>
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
static void test_get_invalid_key(void);
static void test_insert_invalid_key(void);
static void test_insert_invalid_val(void);
static void test_many_inserts_grow_the_tree(void);
static void test_large_values(void);
static void test_delete_existing_key(void);
static void test_delete_missing_key(void);
static void test_delete_invalid_key(void);
static void test_delete_all_keys_shrinks_the_tree(void);
static void test_should_merge_skips_big_node(void);
static void test_should_merge_with_left(void);
static void test_should_merge_with_right_when_left_is_full(void);
static void test_should_merge_first_child_with_right(void);
static void test_should_merge_last_child_with_left(void);
static void test_should_merge_nothing_fits(void);

static void assert_get(btree *tree, const char *key, const char *val);
static void build_leaf(uint8_t *node, uint16_t count, uint16_t val_len);
static uint64_t store_leaf(btree *tree, uint16_t count, uint16_t val_len);
static void build_parent(uint8_t *parent, uint64_t first, uint64_t middle, uint64_t last);

int main(void) {
    test_init_creates_sentinel_leaf();
    test_first_insert();
    test_insert_several();
    test_insert_existing_key_updates();
    test_missing_key();
    test_get_invalid_key();
    test_insert_invalid_key();
    test_insert_invalid_val();

    test_many_inserts_grow_the_tree();
    test_large_values();

    test_delete_existing_key();
    test_delete_missing_key();
    test_delete_invalid_key();
    test_delete_all_keys_shrinks_the_tree();

    test_should_merge_skips_big_node();
    test_should_merge_with_left();
    test_should_merge_with_right_when_left_is_full();
    test_should_merge_first_child_with_right();
    test_should_merge_last_child_with_left();
    test_should_merge_nothing_fits();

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

    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);
    assert_get(&tree, "a", "1");

    memory_pager_destroy(&mem);
}

static void test_insert_several(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);
    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);
    assert(btree_insert(&tree, str("c"), str("3")) == BTREE_OK);

    assert_get(&tree, "a", "1");
    assert_get(&tree, "b", "2");
    assert_get(&tree, "c", "3");

    memory_pager_destroy(&mem);
}

static void test_insert_existing_key_updates(void) {
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_insert(&tree, str("a"), str("1")) == BTREE_OK);
    assert(btree_insert(&tree, str("a"), str("updated")) == BTREE_OK);

    assert_get(&tree, "a", "updated");
    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 2);

    memory_pager_destroy(&mem);
}

static void test_missing_key(void) {
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_insert(&tree, str("b"), str("2")) == BTREE_OK);

    assert(btree_get(&tree, str("a"), &found) == BTREE_NOT_FOUND);
    assert(btree_get(&tree, str("c"), &found) == BTREE_NOT_FOUND);

    memory_pager_destroy(&mem);
}

static void test_get_invalid_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_get(&tree, str(""), &found) == BTREE_KEY_INVALID);
    assert(btree_get(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}, &found) == BTREE_KEY_INVALID);

    memory_pager_destroy(&mem);
}

static void test_insert_invalid_key(void) {
    static uint8_t long_key[BTREE_MAX_KEY_SIZE + 1];
    memory_pager mem;
    btree tree;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_insert(&tree, str(""), str("1")) == BTREE_KEY_INVALID);
    assert(btree_insert(&tree, (slice){long_key, BTREE_MAX_KEY_SIZE + 1}, str("1")) == BTREE_KEY_INVALID);

    assert(node_get_key_count(pager_get(tree.pager, tree.root)) == 1);
    assert(node_get_val(pager_get(tree.pager, tree.root), 0).len == 0);

    memory_pager_destroy(&mem);
}

static void test_insert_invalid_val(void) {
    static uint8_t long_val[BTREE_MAX_VAL_SIZE + 1];
    memory_pager mem;
    btree tree;
    slice found;
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    assert(btree_insert(&tree, str("a"), (slice){long_val, BTREE_MAX_VAL_SIZE + 1}) == BTREE_VAL_INVALID);

    assert(btree_get(&tree, str("a"), &found) == BTREE_NOT_FOUND);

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
        assert(btree_insert(&tree, str(key), str(val)) == BTREE_OK);
    }

    assert(node_get_type(pager_get(tree.pager, tree.root)) == NODE_INTERNAL);

    for (int i = 0; i < 2000; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);
        assert_get(&tree, key, val);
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
        assert(btree_insert(&tree, str(key), (slice){big, BTREE_MAX_VAL_SIZE}) == BTREE_OK);
    }

    for (int i = 0; i < 20; i++) {
        snprintf(key, sizeof key, "big%02d", i);
        assert(btree_get(&tree, str(key), &found) == BTREE_OK);
        assert(found.len == BTREE_MAX_VAL_SIZE);
    }

    memory_pager_destroy(&mem);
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

    memory_pager_destroy(&mem);
}

static void test_should_merge_skips_big_node(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 1, 10);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 1, 10);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1100);
    assert(node_get_size(updated) > BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 1, updated);

    assert(m.side == 0);
    assert(m.sibling == NULL);

    memory_pager_destroy(&mem);
}

static void test_should_merge_with_left(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 1, 10);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 1, 10);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1000);
    assert(node_get_size(updated) <= BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 1, updated);

    assert(m.side == -1);
    assert(m.sibling == pager_get(tree.pager, left));

    memory_pager_destroy(&mem);
}

static void test_should_merge_with_right_when_left_is_full(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 2, 2000);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 1, 10);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1000);
    assert(node_get_size(updated) <= BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 1, updated);

    assert(m.side == +1);
    assert(m.sibling == pager_get(tree.pager, right));

    memory_pager_destroy(&mem);
}

static void test_should_merge_first_child_with_right(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 1, 10);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 1, 10);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1000);
    assert(node_get_size(updated) <= BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 0, updated);

    assert(m.side == +1);
    assert(m.sibling == pager_get(tree.pager, middle));

    memory_pager_destroy(&mem);
}

static void test_should_merge_last_child_with_left(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 1, 10);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 1, 10);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1000);
    assert(node_get_size(updated) <= BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 2, updated);

    assert(m.side == -1);
    assert(m.sibling == pager_get(tree.pager, middle));

    memory_pager_destroy(&mem);
}

static void test_should_merge_nothing_fits(void) {
    memory_pager mem;
    btree tree;
    uint8_t parent[BTREE_PAGE_SIZE] = {0};
    uint8_t updated[BTREE_PAGE_SIZE] = {0};
    memory_pager_init(&mem);
    btree_init(&tree, &mem.base);

    uint64_t left = store_leaf(&tree, 2, 2000);
    uint64_t middle = store_leaf(&tree, 1, 10);
    uint64_t right = store_leaf(&tree, 2, 2000);
    build_parent(parent, left, middle, right);
    build_leaf(updated, 1, 1000);
    assert(node_get_size(updated) <= BTREE_PAGE_SIZE / 4);

    merge m = should_merge(&tree, parent, 1, updated);

    assert(m.side == 0);
    assert(m.sibling == NULL);

    memory_pager_destroy(&mem);
}

static void assert_get(btree *tree, const char *key, const char *val) {
    slice found;

    assert(btree_get(tree, str(key), &found) == BTREE_OK);
    assert(slice_compare(found, str(val)) == 0);
}

static void build_leaf(uint8_t *node, uint16_t count, uint16_t val_len) {
    char key[8];

    node_set_type(node, NODE_LEAF);
    node_set_key_count(node, count);

    for (uint16_t i = 0; i < count; i++) {
        snprintf(key, sizeof key, "k%u", i);
        node_set_entry(node, i, 0, str(key), val_of_size(val_len));
    }
}

static uint64_t store_leaf(btree *tree, uint16_t count, uint16_t val_len) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    build_leaf(node, count, val_len);
    return pager_new(tree->pager, node);
}

static void build_parent(uint8_t *parent, uint64_t first, uint64_t middle, uint64_t last) {
    node_set_type(parent, NODE_INTERNAL);
    node_set_key_count(parent, 3);

    node_set_entry(parent, 0, first, str(""), str(""));
    node_set_entry(parent, 1, middle, str("m"), str(""));
    node_set_entry(parent, 2, last, str("t"), str(""));
}
