#include "pager_recycle.h"

#include <string.h>

#include "node.h"

static const uint8_t *recycle_get(pager *p, uint64_t id);
static uint64_t recycle_new(pager *p, const uint8_t *node);
static uint8_t *recycle_set(pager *p, uint64_t id);
static void recycle_free(pager *p, uint64_t id);

static const pager_ops recycle_ops = {
    .get = recycle_get,
    .new = recycle_new,
    .set = recycle_set,
    .free = recycle_free,
};

void recycle_pager_init(recycle_pager *r, pager *inner, free_list *free) {
    r->base.ops = &recycle_ops;
    r->inner = inner;
    r->free = free;
}

static const uint8_t *recycle_get(pager *p, uint64_t id) {
    recycle_pager *r = (recycle_pager *)p;

    return pager_get(r->inner, id);
}

static uint64_t recycle_new(pager *p, const uint8_t *node) {
    recycle_pager *r = (recycle_pager *)p;
    uint64_t id = free_list_pop(r->free);

    if (id == 0) {
        return pager_new(r->inner, node);
    }

    memcpy(pager_set(r->inner, id), node, BTREE_PAGE_SIZE);
    return id;
}

static uint8_t *recycle_set(pager *p, uint64_t id) {
    recycle_pager *r = (recycle_pager *)p;

    return pager_set(r->inner, id);
}

static void recycle_free(pager *p, uint64_t id) {
    recycle_pager *r = (recycle_pager *)p;

    free_list_push(r->free, id);
}
