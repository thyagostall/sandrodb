#ifndef NODE_H
#define NODE_H

#include <assert.h>
#include <stdint.h>

#include "bytes.h"

#define BTREE_PAGE_SIZE    4096
#define BTREE_MAX_KEY_SIZE 1000
#define BTREE_MAX_VAL_SIZE 3000

#define NODE_TYPE_POS      0
#define NODE_KEY_COUNT_POS 2

#define NODE_KV_KEY_LEN_POS 0
#define NODE_KV_VAL_LEN_POS 2

#define NODE_HEADER_SIZE   4
#define NODE_POINTER_SIZE  8
#define NODE_OFFSET_SIZE   2
#define NODE_KV_SIZES_SIZE 4

_Static_assert(NODE_HEADER_SIZE + NODE_POINTER_SIZE + NODE_OFFSET_SIZE + NODE_KV_SIZES_SIZE
                   + BTREE_MAX_KEY_SIZE + BTREE_MAX_VAL_SIZE <= BTREE_PAGE_SIZE,
               "a node with one max-size key-value must fit in a page");

enum {
    NODE_INTERNAL = 1,
    NODE_LEAF     = 2,
};

static inline uint16_t node_get_type(const uint8_t *node) {
    return get_u16(node + NODE_TYPE_POS);
}

static inline void node_put_type(uint8_t *node, uint16_t type) {
    put_u16(node + NODE_TYPE_POS, type);
}

static inline uint16_t node_get_key_count(const uint8_t *node) {
    return get_u16(node + NODE_KEY_COUNT_POS);
}

static inline void node_put_key_count(uint8_t *node, uint16_t count) {
    put_u16(node + NODE_KEY_COUNT_POS, count);
}

static inline uint64_t node_get_ptr(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    return get_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i);
}

static inline void node_put_ptr(uint8_t *node, uint16_t i, uint64_t page) {
    assert(i < node_get_key_count(node));

    put_u64(node + NODE_HEADER_SIZE + NODE_POINTER_SIZE * i, page);
}

static inline int node_offset_pos(const uint8_t *node, uint16_t i) {
    assert(1 <= i && i <= node_get_key_count(node));

    return NODE_HEADER_SIZE
         + NODE_POINTER_SIZE * node_get_key_count(node)
         + NODE_OFFSET_SIZE * (i - 1);
}

static inline uint16_t node_get_offset(const uint8_t *node, uint16_t i) {
    if (i == 0) {
        return 0;
    }

    return get_u16(node + node_offset_pos(node, i));
}

static inline void node_put_offset(uint8_t *node, uint16_t i, uint16_t offset) {
    put_u16(node + node_offset_pos(node, i), offset);
}

static inline int node_kv_pos(const uint8_t *node, uint16_t i) {
    return NODE_HEADER_SIZE
         + (NODE_POINTER_SIZE + NODE_OFFSET_SIZE) * node_get_key_count(node)
         + node_get_offset(node, i);
}

static inline slice node_get_key(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    const uint8_t *kv = node + node_kv_pos(node, i);
    uint16_t key_len = get_u16(kv + NODE_KV_KEY_LEN_POS);

    return (slice){.data = kv + NODE_KV_SIZES_SIZE, .len = key_len};
}

static inline slice node_get_val(const uint8_t *node, uint16_t i) {
    assert(i < node_get_key_count(node));

    const uint8_t *kv = node + node_kv_pos(node, i);
    uint16_t key_len = get_u16(kv + NODE_KV_KEY_LEN_POS);
    uint16_t val_len = get_u16(kv + NODE_KV_VAL_LEN_POS);

    return (slice){.data = kv + NODE_KV_SIZES_SIZE + key_len, .len = val_len};
}

static inline void node_put_kv(uint8_t *node, uint16_t i, slice key, slice val) {
    assert(i < node_get_key_count(node));

    uint8_t *kv = node + node_kv_pos(node, i);

    put_u16(kv + NODE_KV_KEY_LEN_POS, key.len);
    put_u16(kv + NODE_KV_VAL_LEN_POS, val.len);
    put_bytes(kv + NODE_KV_SIZES_SIZE, key);
    put_bytes(kv + NODE_KV_SIZES_SIZE + key.len, val);

    uint16_t kv_size = (uint16_t)(NODE_KV_SIZES_SIZE + key.len + val.len);
    node_put_offset(node, i + 1, (uint16_t)(node_get_offset(node, i) + kv_size));
}

#endif
