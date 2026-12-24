#ifndef HELPERS_H
#define HELPERS_H

#include <stddef.h>
#include <stdint.h>

#include "btree.h"
#include "node.h"
#include "pager_memory.h"
#include "slice.h"

typedef struct {
    slice key;
    slice val;
} entry;

slice str(const char *s);
slice val_of_size(uint16_t len);
slice long_key(char buf[BTREE_MAX_KEY_SIZE], int i);
void make_page(uint8_t *page, uint8_t marker);
int tree_height(btree *tree);
void assert_get(btree *tree, const char *key, const char *val);
void assert_tree_empty(btree *tree);
void assert_tree_matches(btree *tree, const memory_pager *mem, const entry *expected, size_t count);

#endif
