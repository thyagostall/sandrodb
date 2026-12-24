#ifndef BTREE_H
#define BTREE_H

#include <stdint.h>

#include "pager.h"
#include "slice.h"

typedef struct {
    pager *pager;
    uint64_t root;
} btree;

enum { BTREE_OK = 0, BTREE_NOT_FOUND, BTREE_KEY_INVALID, BTREE_VAL_INVALID };

void btree_create(btree *tree, pager *pager);
int btree_get(btree *tree, slice key, slice *val);
int btree_insert(btree *tree, slice key, slice val);
int btree_delete(btree *tree, slice key);

#endif
