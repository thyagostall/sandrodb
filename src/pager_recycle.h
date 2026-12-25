#ifndef PAGER_RECYCLE_H
#define PAGER_RECYCLE_H

#include "free_list.h"
#include "pager.h"

typedef struct {
    pager base;
    pager *inner;
    free_list *free;
} recycle_pager;

void recycle_pager_init(recycle_pager *r, pager *inner, free_list *free);

#endif
