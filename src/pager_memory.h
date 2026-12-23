#ifndef PAGER_MEMORY_H
#define PAGER_MEMORY_H

#include <stdint.h>

#include "pager.h"

typedef struct {
    pager base;
    uint8_t **pages;
    uint64_t next_id;
    uint64_t capacity;
} memory_pager;

void memory_pager_init(memory_pager *m);
void memory_pager_destroy(memory_pager *m);
uint64_t memory_pager_live_pages(const memory_pager *m);

#endif
