#include "pager.h"

#include <assert.h>

#include "node.h"

const uint8_t *pager_get(pager *p, uint64_t id) {
    assert(id != 0);

    return p->ops->get(p, id);
}

uint64_t pager_new(pager *p, const uint8_t *node) {
    assert(node_get_size(node) <= BTREE_PAGE_SIZE);

    return p->ops->new(p, node);
}

uint8_t *pager_set(pager *p, uint64_t id) {
    assert(id != 0);

    return p->ops->set(p, id);
}

void pager_free(pager *p, uint64_t id) {
    assert(id != 0);

    p->ops->free(p, id);
}
