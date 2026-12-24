#include "helpers.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "node.h"

static uint8_t zero_bytes[BTREE_MAX_VAL_SIZE];

typedef struct {
    btree *tree;
    const entry *expected;
    size_t expected_count;
    size_t next;
    int leaf_depth;
    uint64_t reachable;
} tree_walk;

static void walk_node(tree_walk *walk, uint64_t id, slice low, const slice *high, int depth);

slice str(const char *s) {
    return (slice){.data = (const uint8_t *)s, .len = (uint16_t)strlen(s)};
}

slice val_of_size(uint16_t len) {
    return (slice){.data = zero_bytes, .len = len};
}

slice long_key(char buf[BTREE_MAX_KEY_SIZE], int i) {
    memset(buf, 'x', BTREE_MAX_KEY_SIZE);

    char prefix[8];
    snprintf(prefix, sizeof prefix, "%05d", i);
    memcpy(buf, prefix, 5);

    return (slice){.data = (const uint8_t *)buf, .len = BTREE_MAX_KEY_SIZE};
}

void make_page(uint8_t *page, uint8_t marker) {
    memset(page, 0, BTREE_PAGE_SIZE);
    node_set_type(page, NODE_LEAF);
    page[BTREE_PAGE_SIZE - 1] = marker;
}

int tree_height(btree *tree) {
    const uint8_t *node = pager_get(tree->pager, tree->root);
    int height = 1;

    while (node_get_type(node) == NODE_INTERNAL) {
        node = pager_get(tree->pager, node_get_ptr(node, 0));
        height++;
    }

    return height;
}

void assert_get(btree *tree, const char *key, const char *val) {
    slice found;

    assert(btree_get(tree, str(key), &found) == BTREE_OK);
    assert(slice_compare(found, str(val)) == 0);
}

void assert_tree_empty(btree *tree) {
    const uint8_t *root = pager_get(tree->pager, tree->root);

    assert(node_get_type(root) == NODE_LEAF);
    assert(node_get_key_count(root) == 1);
    assert(node_get_key(root, 0).len == 0);
    assert(node_get_val(root, 0).len == 0);
}

void assert_tree_matches(btree *tree, const memory_pager *mem, const entry *expected, size_t count) {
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
