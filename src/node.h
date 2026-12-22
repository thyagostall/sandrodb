#ifndef NODE_H
#define NODE_H

#include <stdint.h>

#include "bytes.h"

#define BTREE_PAGE_SIZE    4096
#define BTREE_MAX_KEY_SIZE 1000
#define BTREE_MAX_VAL_SIZE 3000

#define NODE_TYPE_POS      0
#define NODE_KEY_COUNT_POS 2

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

#endif
