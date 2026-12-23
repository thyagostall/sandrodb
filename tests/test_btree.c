#include "btree.h"

#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"
#include "node.h"
#include "pager_memory.h"

typedef struct {
    slice key;
    slice val;
} kv;

typedef struct {
    btree *tree;
    const kv *expected;
    size_t expected_count;
    size_t next;
    int leaf_depth;
    uint64_t reachable;
} tree_walk;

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

static void assert_get(btree *tree, const char *key, const char *val);
static void assert_tree_matches(btree *tree, const memory_pager *mem, const kv *expected, size_t count);
static void walk_node(tree_walk *walk, uint64_t id, slice low, const slice *high, int depth);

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





static void assert_get(btree *tree, const char *key, const char *val) {
    slice found;

    assert(btree_get(tree, str(key), &found) == BTREE_OK);
    assert(slice_compare(found, str(val)) == 0);
}

static void assert_tree_matches(btree *tree, const memory_pager *mem, const kv *expected, size_t count) {
    tree_walk walk = {.tree = tree, .expected = expected, .expected_count = count, .leaf_depth = -1};
    const uint8_t *root = pager_get(tree->pager, tree->root);

    assert(node_get_type(root) == NODE_LEAF || node_get_key_count(root) > 1);

    walk_node(&walk, tree->root, (slice){0}, NULL, 0);

    assert(walk.next == count);
    assert(walk.reachable == memory_pager_live_pages(mem));
}

static void walk_node(tree_walk *walk, uint64_t id, slice low, const slice *high, int depth) {
    const uint8_t *node = pager_get(walk->tree->pager, id);
    uint16_t count = node_get_key_count(node);
    walk->reachable++;

    assert(count > 0);
    assert(node_get_size(node) <= BTREE_PAGE_SIZE);
    assert(slice_compare(node_get_key(node, 0), low) == 0);

    for (uint16_t i = 0; i < count; i++) {
        slice key = node_get_key(node, i);

        assert(i == 0 || slice_compare(node_get_key(node, (uint16_t)(i - 1)), key) < 0);
        assert(high == NULL || slice_compare(key, *high) < 0);
    }

    if (node_get_type(node) == NODE_LEAF) {
        assert(walk->leaf_depth == -1 || walk->leaf_depth == depth);
        walk->leaf_depth = depth;

        for (uint16_t i = 0; i < count; i++) {
            slice key = node_get_key(node, i);
            assert(node_get_ptr(node, i) == 0);

            if (key.len == 0) {
                continue;
            }

            assert(walk->next < walk->expected_count);
            assert(slice_compare(key, walk->expected[walk->next].key) == 0);
            assert(slice_compare(node_get_val(node, i), walk->expected[walk->next].val) == 0);
            walk->next++;
        }

        return;
    }

    for (uint16_t i = 0; i < count; i++) {
        slice child_high = i + 1 < count ? node_get_key(node, (uint16_t)(i + 1)) : (slice){0};
        const slice *child_high_ref = i + 1 < count ? &child_high : high;

        assert(node_get_val(node, i).len == 0);
        walk_node(walk, node_get_ptr(node, i), node_get_key(node, i), child_high_ref, depth + 1);
    }
}
