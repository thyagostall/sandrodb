#include "pager_memory.h"

#include <assert.h>
#include <stdlib.h>
#include <string.h>

#include "node.h"

static uint64_t memory_new(pager *p, const uint8_t *node);
static const uint8_t *memory_get(pager *p, uint64_t id);
static uint8_t *memory_set(pager *p, uint64_t id);
static void memory_free(pager *p, uint64_t id);
static void grow(memory_pager *m);
static void *allocate(size_t size);

static const pager_ops memory_ops = {
    .get = memory_get,
    .new = memory_new,
    .set = memory_set,
    .free = memory_free,
};

void memory_pager_init(memory_pager *m) {
    m->base.ops = &memory_ops;
    m->pages = NULL;
    m->next_id = 1;
    m->capacity = 0;
}

void memory_pager_destroy(memory_pager *m) {
    for (uint64_t id = 1; id < m->next_id; id++) {
        free(m->pages[id]);
    }

    free(m->pages);
}

uint64_t memory_pager_live_pages(const memory_pager *m) {
    uint64_t live = 0;

    for (uint64_t id = 1; id < m->next_id; id++) {
        if (m->pages[id] != NULL) {
            live++;
        }
    }

    return live;
}

static uint64_t memory_new(pager *p, const uint8_t *node) {
    memory_pager *m = (memory_pager *)p;

    if (m->next_id >= m->capacity) {
        grow(m);
    }

    uint64_t id = m->next_id++;
    m->pages[id] = allocate(BTREE_PAGE_SIZE);
    memcpy(m->pages[id], node, BTREE_PAGE_SIZE);

    return id;
}

static const uint8_t *memory_get(pager *p, uint64_t id) {
    memory_pager *m = (memory_pager *)p;
    assert(id < m->next_id && m->pages[id] != NULL);

    return m->pages[id];
}

static uint8_t *memory_set(pager *p, uint64_t id) {
    memory_pager *m = (memory_pager *)p;
    assert(id < m->next_id && m->pages[id] != NULL);

    return m->pages[id];
}

static void memory_free(pager *p, uint64_t id) {
    memory_pager *m = (memory_pager *)p;
    assert(id < m->next_id && m->pages[id] != NULL);

    free(m->pages[id]);
    m->pages[id] = NULL;
}

static void grow(memory_pager *m) {
    uint64_t capacity = m->capacity == 0 ? 8 : 2 * m->capacity;
    uint8_t **pages = realloc(m->pages, capacity * sizeof *pages);

    if (pages == NULL) {
        abort();
    }

    memset(pages + m->capacity, 0, (capacity - m->capacity) * sizeof *pages);
    m->pages = pages;
    m->capacity = capacity;
}

static void *allocate(size_t size) {
    void *memory = malloc(size);

    if (memory == NULL) {
        abort();
    }

    return memory;
}
