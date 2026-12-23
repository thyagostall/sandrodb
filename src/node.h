#ifndef NODE_H
#define NODE_H

#include <stdbool.h>
#include <stdint.h>

#include "slice.h"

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

typedef struct {
    uint16_t index;
    bool found;
} position;

typedef struct {
    uint64_t id;
    slice key;
} child_ref;

uint16_t node_get_type(const uint8_t *node);
void node_set_type(uint8_t *node, uint16_t type);

uint16_t node_get_key_count(const uint8_t *node);
void node_set_key_count(uint8_t *node, uint16_t count);

uint64_t node_get_ptr(const uint8_t *node, uint16_t i);
void node_set_ptr(uint8_t *node, uint16_t i, uint64_t page);

uint16_t node_get_offset(const uint8_t *node, uint16_t i);
void node_set_offset(uint8_t *node, uint16_t i, uint16_t offset);

slice node_get_key(const uint8_t *node, uint16_t i);
slice node_get_val(const uint8_t *node, uint16_t i);
void node_set_kv(uint8_t *node, uint16_t i, slice key, slice val);

void node_set_entry(uint8_t *node, uint16_t i, uint64_t ptr, slice key, slice val);
uint16_t node_get_size(const uint8_t *node);

void node_copy_entries(uint8_t *new, uint16_t dst, const uint8_t *old, uint16_t src, uint16_t n);

void leaf_insert(uint8_t *new, const uint8_t *old, uint16_t i, slice key, slice val);
void leaf_update(uint8_t *new, const uint8_t *old, uint16_t i, slice key, slice val);
void leaf_delete(uint8_t *new, const uint8_t *old, uint16_t i);

void node_replace_children(uint8_t *new, const uint8_t *old, uint16_t index, uint16_t replaced,
                           const child_ref *children, uint16_t count);

void node_merge(uint8_t *new, const uint8_t *left, const uint8_t *right);

position node_find_position(const uint8_t *node, slice key);

uint16_t node_split(const uint8_t *old, uint8_t out[3][BTREE_PAGE_SIZE]);

#endif
