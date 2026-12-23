#include "node.h"

#include <assert.h>

#include "bytes.h"

static uint16_t find_split_point(const uint8_t *node, uint16_t from, uint16_t to);
static void build_from_range(uint8_t *new, const uint8_t *old, uint16_t from, uint16_t to);
static uint16_t range_size(const uint8_t *node, uint16_t from, uint16_t to);
static int node_kv_pos(const uint8_t *node, uint16_t i);
static int node_offset_pos(const uint8_t *node, uint16_t i);

uint16_t node_split(const uint8_t *old, uint8_t out[3][BTREE_PAGE_SIZE]) {
    uint16_t count = node_get_key_count(old);

    if (range_size(old, 0, count) <= BTREE_PAGE_SIZE) {
        build_from_range(out[0], old, 0, count);
        return 1;
    }

    uint16_t right_start = find_split_point(old, 0, count);

    if (range_size(old, 0, right_start) <= BTREE_PAGE_SIZE) {
        build_from_range(out[0], old, 0, right_start);
        build_from_range(out[1], old, right_start, count);
        return 2;
    }

    uint16_t middle_start = find_split_point(old, 0, right_start);

    build_from_range(out[0], old, 0, middle_start);
    build_from_range(out[1], old, middle_start, right_start);
    build_from_range(out[2], old, right_start, count);
    return 3;
}

static uint16_t find_split_point(const uint8_t *node, uint16_t from, uint16_t to) {
    uint16_t split = (uint16_t)(from + (to - from) / 2);

    while (range_size(node, from, split) > BTREE_PAGE_SIZE) {
        split--;
    }
    assert(split > from);

    while (range_size(node, split, to) > BTREE_PAGE_SIZE) {
        split++;
    }
    assert(split < to);

    return split;
}

static void build_from_range(uint8_t *new, const uint8_t *old, uint16_t from, uint16_t to) {
    assert(range_size(old, from, to) <= BTREE_PAGE_SIZE);

    uint16_t count = (uint16_t)(to - from);

    node_set_type(new, node_get_type(old));
    node_set_key_count(new, count);
    node_copy_entries(new, 0, old, from, count);
}

static uint16_t range_size(const uint8_t *node, uint16_t from, uint16_t to) {
    return (uint16_t)(NODE_HEADER_SIZE
                      + (NODE_POINTER_SIZE + NODE_OFFSET_SIZE) * (to - from)
                      + node_get_offset(node, to)
                      - node_get_offset(node, from));
}

void leaf_insert(uint8_t *new, const uint8_t *old, uint16_t i, slice key, slice val) {
    uint16_t old_count = node_get_key_count(old);
    assert(i <= old_count);

    node_set_type(new, NODE_LEAF);
    node_set_key_count(new, (uint16_t)(old_count + 1));

    node_copy_entries(new, 0, old, 0, i);
    node_set_entry(new, i, 0, key, val);
    node_copy_entries(new, (uint16_t)(i + 1), old, i, (uint16_t)(old_count - i));
}

void leaf_update(uint8_t *new, const uint8_t *old, uint16_t i, slice key, slice val) {
    uint16_t old_count = node_get_key_count(old);
    assert(i < old_count);

    node_set_type(new, NODE_LEAF);
    node_set_key_count(new, old_count);

    node_copy_entries(new, 0, old, 0, i);
    node_set_entry(new, i, 0, key, val);
    node_copy_entries(new, (uint16_t)(i + 1), old, (uint16_t)(i + 1), (uint16_t)(old_count - i - 1));
}

void leaf_delete(uint8_t *new, const uint8_t *old, uint16_t i) {
    uint16_t old_count = node_get_key_count(old);
    assert(i < old_count);

    node_set_type(new, NODE_LEAF);
    node_set_key_count(new, (uint16_t)(old_count - 1));

    node_copy_entries(new, 0, old, 0, i);
    node_copy_entries(new, i, old, (uint16_t)(i + 1), (uint16_t)(old_count - i - 1));
}

void node_replace_children(uint8_t *new, const uint8_t *old, uint16_t index, uint16_t replaced,
                           const child_ref *children, uint16_t count) {
    uint16_t old_count = node_get_key_count(old);
    assert(replaced > 0);
    assert(index + replaced <= old_count);

    uint16_t after = (uint16_t)(index + replaced);
    uint16_t after_count = (uint16_t)(old_count - after);

    node_set_type(new, NODE_INTERNAL);
    node_set_key_count(new, (uint16_t)(old_count - replaced + count));

    node_copy_entries(new, 0, old, 0, index);

    for (uint16_t k = 0; k < count; k++) {
        node_set_entry(new, (uint16_t)(index + k), children[k].id, children[k].key, (slice){0});
    }

    node_copy_entries(new, (uint16_t)(index + count), old, after, after_count);
}

void node_merge(uint8_t *new, const uint8_t *left, const uint8_t *right) {
    uint16_t left_count = node_get_key_count(left);
    uint16_t right_count = node_get_key_count(right);

    assert(node_get_type(left) == node_get_type(right));

    node_set_type(new, node_get_type(left));
    node_set_key_count(new, (uint16_t)(left_count + right_count));

    node_copy_entries(new, 0, left, 0, left_count);
    node_copy_entries(new, left_count, right, 0, right_count);

    assert(node_get_size(new) <= BTREE_PAGE_SIZE);
}

position node_find_position(const uint8_t *node, slice key) {
    uint16_t count = node_get_key_count(node);

    for (uint16_t i = 0; i < count; i++) {
        int cmp = slice_compare(node_get_key(node, i), key);

        if (cmp == 0) {
            return (position){.index = i, .found = true};
        }

        if (cmp > 0) {
            return (position){.index = i, .found = false};
        }
    }

    return (position){.index = count, .found = false};
}

void node_copy_entries(uint8_t *new, uint16_t dst, const uint8_t *old, uint16_t src, uint16_t n) {
    for (uint16_t i = 0; i < n; i++) {
        uint16_t from = (uint16_t)(src + i);
        uint16_t to = (uint16_t)(dst + i);

        node_set_entry(new, to, node_get_ptr(old, from), node_get_key(old, from), node_get_val(old, from));
    }
}

void node_set_entry(uint8_t *node, uint16_t i, uint64_t ptr, slice key, slice val) {
    node_set_ptr(node, i, ptr);
    node_set_kv(node, i, key, val);
}

uint16_t node_get_size(const uint8_t *node) {
    return (uint16_t)node_kv_pos(node, node_get_key_count(node));
}

slice node_get_key(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    const uint8_t *kv = node + node_kv_pos(node, i);
    uint16_t key_len = get_u16(kv + NODE_KV_KEY_LEN_POS);

    return (slice){.data = kv + NODE_KV_SIZES_SIZE, .len = key_len};
}

slice node_get_val(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    const uint8_t *kv = node + node_kv_pos(node, i);
    uint16_t key_len = get_u16(kv + NODE_KV_KEY_LEN_POS);
    uint16_t val_len = get_u16(kv + NODE_KV_VAL_LEN_POS);

    return (slice){.data = kv + NODE_KV_SIZES_SIZE + key_len, .len = val_len};
}

void node_set_kv(uint8_t *node, uint16_t i, slice key, slice val) {
    assert(i < node_get_key_count(node));

    uint8_t *kv = node + node_kv_pos(node, i);

    set_u16(kv + NODE_KV_KEY_LEN_POS, key.len);
    set_u16(kv + NODE_KV_VAL_LEN_POS, val.len);
    set_bytes(kv + NODE_KV_SIZES_SIZE, key);
    set_bytes(kv + NODE_KV_SIZES_SIZE + key.len, val);

    uint16_t kv_size = (uint16_t)(NODE_KV_SIZES_SIZE + key.len + val.len);
    node_set_offset(node, i + 1, (uint16_t)(node_get_offset(node, i) + kv_size));
}

static int node_kv_pos(const uint8_t *node, uint16_t i) {
    return NODE_HEADER_SIZE
         + (NODE_POINTER_SIZE + NODE_OFFSET_SIZE) * node_get_key_count(node)
         + node_get_offset(node, i);
}

uint16_t node_get_offset(const uint8_t *node, uint16_t i) {
    if (i == 0) {
        return 0;
    }

    return get_u16(node + node_offset_pos(node, i));
}

void node_set_offset(uint8_t *node, uint16_t i, uint16_t offset) {
    set_u16(node + node_offset_pos(node, i), offset);
}

static int node_offset_pos(const uint8_t *node, uint16_t i) {
    assert(1 <= i && i <= node_get_key_count(node));

    return NODE_HEADER_SIZE
         + NODE_POINTER_SIZE * node_get_key_count(node)
         + NODE_OFFSET_SIZE * (i - 1);
}

uint64_t node_get_ptr(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    return get_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i);
}

void node_set_ptr(uint8_t *node, uint16_t i, uint64_t page) {
    assert(i < node_get_key_count(node));

    set_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i, page);
}

uint16_t node_get_type(const uint8_t *node) {
    return get_u16(node + NODE_TYPE_POS);
}

void node_set_type(uint8_t *node, uint16_t type) {
    set_u16(node + NODE_TYPE_POS, type);
}

uint16_t node_get_key_count(const uint8_t *node) {
    return get_u16(node + NODE_KEY_COUNT_POS);
}

void node_set_key_count(uint8_t *node, uint16_t count) {
    set_u16(node + NODE_KEY_COUNT_POS, count);
}
