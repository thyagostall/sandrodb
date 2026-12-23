#ifndef BTREE_H
#define BTREE_H

#include <stdint.h>

#include "pager.h"
#include "slice.h"

typedef struct {
    pager *pager;
    uint64_t root;
} btree;

void btree_init(btree *tree, pager *pager);
void btree_insert(btree *tree, slice key, slice val);

#endif
