#include "node.h"

#include <assert.h>
#include <string.h>

#include "bytes.h"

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

uint64_t node_get_ptr(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    return get_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i);
}

void node_set_ptr(uint8_t *node, uint16_t i, uint64_t page) {
    assert(i < node_get_key_count(node));

    set_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i, page);
}

static int node_offset_pos(const uint8_t *node, uint16_t i) {
    assert(1 <= i && i <= node_get_key_count(node));

    return NODE_HEADER_SIZE
         + NODE_POINTER_SIZE * node_get_key_count(node)
         + NODE_OFFSET_SIZE * (i - 1);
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

static int node_kv_pos(const uint8_t *node, uint16_t i) {
    return NODE_HEADER_SIZE
         + (NODE_POINTER_SIZE + NODE_OFFSET_SIZE) * node_get_key_count(node)
         + node_get_offset(node, i);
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

void node_set_entry(uint8_t *node, uint16_t i, uint64_t ptr, slice key, slice val) {
    node_set_ptr(node, i, ptr);
    node_set_kv(node, i, key, val);
}

uint16_t node_get_size(const uint8_t *node) {
    return (uint16_t)node_kv_pos(node, node_get_key_count(node));
}

void node_copy_entries(uint8_t *new, uint16_t dst, const uint8_t *old, uint16_t src, uint16_t n) {
    for (uint16_t i = 0; i < n; i++) {
        uint16_t from = (uint16_t)(src + i);
        uint16_t to = (uint16_t)(dst + i);

        node_set_entry(new, to, node_get_ptr(old, from), node_get_key(old, from), node_get_val(old, from));
    }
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

static int left_half_size(const uint8_t *old, uint16_t left_count) {
    return NODE_HEADER_SIZE
         + (NODE_POINTER_SIZE + NODE_OFFSET_SIZE) * left_count
         + node_get_offset(old, left_count);
}

static int right_half_size(const uint8_t *old, uint16_t left_count) {
    return node_get_size(old) - left_half_size(old, left_count) + NODE_HEADER_SIZE;
}

static void split_in_two(uint8_t *left, uint8_t *right, const uint8_t *old) {
    uint16_t count = node_get_key_count(old);
    uint16_t left_count = count / 2;

    while (left_half_size(old, left_count) > BTREE_PAGE_SIZE) {
        left_count--;
    }
    assert(left_count >= 1);

    while (right_half_size(old, left_count) > BTREE_PAGE_SIZE) {
        left_count++;
    }
    assert(left_count < count);

    uint16_t right_count = (uint16_t)(count - left_count);

    node_set_type(left, node_get_type(old));
    node_set_key_count(left, left_count);
    node_copy_entries(left, 0, old, 0, left_count);

    node_set_type(right, node_get_type(old));
    node_set_key_count(right, right_count);
    node_copy_entries(right, 0, old, left_count, right_count);

    assert(node_get_size(right) <= BTREE_PAGE_SIZE);
}

uint16_t node_split(const uint8_t *old, uint8_t out[3][BTREE_PAGE_SIZE]) {
    if (node_get_size(old) <= BTREE_PAGE_SIZE) {
        memcpy(out[0], old, BTREE_PAGE_SIZE);
        return 1;
    }

    uint8_t left[2 * BTREE_PAGE_SIZE];
    uint8_t right[BTREE_PAGE_SIZE];
    split_in_two(left, right, old);

    if (node_get_size(left) <= BTREE_PAGE_SIZE) {
        memcpy(out[0], left, BTREE_PAGE_SIZE);
        memcpy(out[1], right, BTREE_PAGE_SIZE);
        return 2;
    }

    split_in_two(out[0], out[1], left);
    memcpy(out[2], right, BTREE_PAGE_SIZE);
    assert(node_get_size(out[0]) <= BTREE_PAGE_SIZE);

    return 3;
}
