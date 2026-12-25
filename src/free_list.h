#ifndef FREE_LIST_H
#define FREE_LIST_H

#include <stdint.h>

#include "node.h"
#include "pager.h"

#define FREE_LIST_HEADER 8
#define FREE_LIST_CAP    ((BTREE_PAGE_SIZE - FREE_LIST_HEADER) / 8)

typedef struct {
    pager *pager;

    uint64_t head_page;
    uint64_t head_seq;
    uint64_t tail_page;
    uint64_t tail_seq;

    uint64_t max_seq;
} free_list;

void free_list_create(free_list *fl, pager *pager);
uint64_t free_list_pop(free_list *fl);
void free_list_push(free_list *fl, uint64_t id);
void free_list_set_max_seq(free_list *fl);

#endif
