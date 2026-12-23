#ifndef HELPERS_H
#define HELPERS_H

#include <stddef.h>
#include <stdint.h>

#include "btree.h"
#include "pager_memory.h"
#include "slice.h"

typedef struct {
    slice key;
    slice val;
} kv;

slice str(const char *s);
slice val_of_size(uint16_t len);
void assert_get(btree *tree, const char *key, const char *val);
void assert_tree_matches(btree *tree, const memory_pager *mem, const kv *expected, size_t count);

#endif
