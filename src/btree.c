#include "btree.h"

#include <assert.h>
#include <stdbool.h>
#include <stddef.h>

#include "node.h"

typedef struct {
    int side;
    const uint8_t *sibling;
} merge;

static bool key_is_valid(slice key);
static bool val_is_valid(slice val);
static uint16_t find_child(const uint8_t *node, slice key);
static void insert_into(btree *tree, uint8_t *new, const uint8_t *node, slice key, slice val);
static void store_new_root(btree *tree, const uint8_t *new);
static uint16_t store_split(btree *tree, uint64_t old_id, const uint8_t *node,
                            uint8_t pieces[3][BTREE_PAGE_SIZE], child_ref *children);
static uint64_t store_root(btree *tree, const child_ref *children, uint16_t count);
static bool delete_from(btree *tree, uint8_t *new, const uint8_t *node, slice key);
static merge should_merge(btree *tree, const uint8_t *parent, uint16_t idx, const uint8_t *updated);
static void store_merged(btree *tree, uint8_t *new, const uint8_t *node, uint16_t index,
                         const uint8_t *left, const uint8_t *right);
static void shrink_root(btree *tree);
static bool fits_merged(const uint8_t *a, const uint8_t *b);

void btree_create(btree *tree, pager *pager) {
    uint8_t leaf[BTREE_PAGE_SIZE] = {0};

    node_set_type(leaf, NODE_LEAF);
    node_set_key_count(leaf, 1);
    node_set_entry(leaf, 0, 0, (slice){0}, (slice){0});

    tree->pager = pager;
    tree->root = pager_new(pager, leaf);
}

int btree_get(btree *tree, slice key, slice *val) {
    if (!key_is_valid(key)) {
        return BTREE_KEY_INVALID;
    }

    const uint8_t *node = pager_get(tree->pager, tree->root);

    while (node_get_type(node) == NODE_INTERNAL) {
        node = pager_get(tree->pager, node_get_ptr(node, find_child(node, key)));
    }

    position p = node_find_position(node, key);

    if (!p.found) {
        return BTREE_NOT_FOUND;
    }

    *val = node_get_val(node, p.index);
    return BTREE_OK;
}

int btree_insert(btree *tree, slice key, slice val) {
    if (!key_is_valid(key)) {
        return BTREE_KEY_INVALID;
    }

    if (!val_is_valid(val)) {
        return BTREE_VAL_INVALID;
    }

    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};
    insert_into(tree, new, pager_get(tree->pager, tree->root), key, val);

    store_new_root(tree, new);
    return BTREE_OK;
}

int btree_delete(btree *tree, slice key) {
    if (!key_is_valid(key)) {
        return BTREE_KEY_INVALID;
    }

    uint8_t new[2 * BTREE_PAGE_SIZE] = {0};

    if (!delete_from(tree, new, pager_get(tree->pager, tree->root), key)) {
        return BTREE_NOT_FOUND;
    }

    store_new_root(tree, new);
    shrink_root(tree);
    return BTREE_OK;
}

static bool key_is_valid(slice key) {
    return key.len > 0 && key.len <= BTREE_MAX_KEY_SIZE;
}

static bool val_is_valid(slice val) {
    return val.len <= BTREE_MAX_VAL_SIZE;
}

static uint16_t find_child(const uint8_t *node, slice key) {
    position p = node_find_position(node, key);

    assert(p.found || p.index > 0);
    return p.found ? p.index : (uint16_t)(p.index - 1);
}

static void insert_into(btree *tree, uint8_t *new, const uint8_t *node, slice key, slice val) {
    if (node_get_type(node) == NODE_LEAF) {
        position p = node_find_position(node, key);

        if (p.found) {
            leaf_update(new, node, p.index, key, val);
        } else {
            leaf_insert(new, node, p.index, key, val);
        }

        return;
    }

    uint16_t child_index = find_child(node, key);
    uint64_t child_id = node_get_ptr(node, child_index);

    uint8_t child[2 * BTREE_PAGE_SIZE] = {0};
    insert_into(tree, child, pager_get(tree->pager, child_id), key, val);

    uint8_t pieces[3][BTREE_PAGE_SIZE] = {{0}};
    child_ref children[3];
    uint16_t count = store_split(tree, child_id, child, pieces, children);

    node_replace_children(new, node, child_index, 1, children, count);
}

static void store_new_root(btree *tree, const uint8_t *new) {
    uint8_t pieces[3][BTREE_PAGE_SIZE] = {{0}};
    child_ref children[3];
    uint16_t count = store_split(tree, tree->root, new, pieces, children);

    tree->root = count == 1 ? children[0].id : store_root(tree, children, count);
}

static uint16_t store_split(btree *tree, uint64_t old_id, const uint8_t *node,
                            uint8_t pieces[3][BTREE_PAGE_SIZE], child_ref *children) {
    uint16_t count = node_split(node, pieces);

    pager_free(tree->pager, old_id);

    for (uint16_t k = 0; k < count; k++) {
        children[k].id = pager_new(tree->pager, pieces[k]);
        children[k].key = node_get_key(pieces[k], 0);
    }

    return count;
}

static uint64_t store_root(btree *tree, const child_ref *children, uint16_t count) {
    uint8_t root[BTREE_PAGE_SIZE] = {0};

    node_set_type(root, NODE_INTERNAL);
    node_set_key_count(root, count);

    for (uint16_t k = 0; k < count; k++) {
        node_set_entry(root, k, children[k].id, children[k].key, (slice){0});
    }

    return pager_new(tree->pager, root);
}

static bool delete_from(btree *tree, uint8_t *new, const uint8_t *node, slice key) {
    if (node_get_type(node) == NODE_LEAF) {
        position p = node_find_position(node, key);

        if (!p.found) {
            return false;
        }

        leaf_delete(new, node, p.index);
        return true;
    }

    uint16_t child_index = find_child(node, key);
    uint64_t child_id = node_get_ptr(node, child_index);

    uint8_t child[2 * BTREE_PAGE_SIZE] = {0};

    if (!delete_from(tree, child, pager_get(tree->pager, child_id), key)) {
        return false;
    }

    merge m = should_merge(tree, node, child_index, child);

    if (m.side == -1) {
        store_merged(tree, new, node, (uint16_t)(child_index - 1), m.sibling, child);
        return true;
    }

    if (m.side == +1) {
        store_merged(tree, new, node, child_index, child, m.sibling);
        return true;
    }

    if (node_get_key_count(child) == 0) {
        assert(node_get_key_count(node) == 1 && child_index == 0);

        pager_free(tree->pager, child_id);
        node_set_type(new, NODE_INTERNAL);
        node_set_key_count(new, 0);
        return true;
    }

    uint8_t pieces[3][BTREE_PAGE_SIZE] = {{0}};
    child_ref children[3];
    uint16_t count = store_split(tree, child_id, child, pieces, children);

    node_replace_children(new, node, child_index, 1, children, count);
    return true;
}

static merge should_merge(btree *tree, const uint8_t *parent, uint16_t idx, const uint8_t *updated) {
    if (node_get_size(updated) > BTREE_PAGE_SIZE / 4) {
        return (merge){.side = 0, .sibling = NULL};
    }

    if (idx > 0) {
        const uint8_t *left = pager_get(tree->pager, node_get_ptr(parent, (uint16_t)(idx - 1)));

        if (fits_merged(left, updated)) {
            return (merge){.side = -1, .sibling = left};
        }
    }

    if (idx + 1 < node_get_key_count(parent)) {
        const uint8_t *right = pager_get(tree->pager, node_get_ptr(parent, (uint16_t)(idx + 1)));

        if (fits_merged(updated, right)) {
            return (merge){.side = +1, .sibling = right};
        }
    }

    return (merge){.side = 0, .sibling = NULL};
}

static void store_merged(btree *tree, uint8_t *new, const uint8_t *node, uint16_t index,
                         const uint8_t *left, const uint8_t *right) {
    uint8_t merged[BTREE_PAGE_SIZE] = {0};
    node_merge(merged, left, right);

    pager_free(tree->pager, node_get_ptr(node, index));
    pager_free(tree->pager, node_get_ptr(node, (uint16_t)(index + 1)));

    child_ref child = {.id = pager_new(tree->pager, merged), .key = node_get_key(merged, 0)};
    node_replace_children(new, node, index, 2, &child, 1);
}

static void shrink_root(btree *tree) {
    const uint8_t *root = pager_get(tree->pager, tree->root);

    while (node_get_type(root) == NODE_INTERNAL && node_get_key_count(root) == 1) {
        uint64_t child_id = node_get_ptr(root, 0);

        pager_free(tree->pager, tree->root);
        tree->root = child_id;
        root = pager_get(tree->pager, child_id);
    }
}

static bool fits_merged(const uint8_t *a, const uint8_t *b) {
    return node_get_size(a) + node_get_size(b) - NODE_HEADER_SIZE <= BTREE_PAGE_SIZE;
}
