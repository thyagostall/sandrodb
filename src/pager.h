#ifndef PAGER_H
#define PAGER_H

#include <stdint.h>

typedef struct pager pager;

typedef struct {
    const uint8_t *(*get)(pager *p, uint64_t id);
    uint64_t (*new)(pager *p, const uint8_t *node);
    uint8_t *(*set)(pager *p, uint64_t id);
    void (*free)(pager *p, uint64_t id);
} pager_ops;

struct pager {
    const pager_ops *ops;
};

const uint8_t *pager_get(pager *p, uint64_t id);
uint64_t pager_new(pager *p, const uint8_t *node);
uint8_t *pager_set(pager *p, uint64_t id);
void pager_free(pager *p, uint64_t id);

#endif
