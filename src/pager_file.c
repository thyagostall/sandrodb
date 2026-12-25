#include "pager_file.h"

#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#include "node.h"

_Static_assert(FILE_PAGER_FIRST_CHUNK_SIZE % BTREE_PAGE_SIZE == 0,
               "a page must never be split across two chunks");

static const uint8_t *file_get(pager *p, uint64_t id);
static uint64_t file_new(pager *p, const uint8_t *node);
static uint8_t *file_set(pager *p, uint64_t id);
static void file_free(pager *p, uint64_t id);
static int write_page(file_pager *f, const pending_page *pending);
static int extend_mapping(file_pager *f, uint64_t size);
static uint8_t *find_pending(file_pager *f, uint64_t id);
static uint8_t *add_pending(file_pager *f, uint64_t id, const uint8_t *content);
static void grow_pending(file_pager *f);
static void free_pending_pages(file_pager *f);

static const pager_ops file_ops = {
    .get = file_get,
    .new = file_new,
    .set = file_set,
    .free = file_free,
};

int file_pager_init(file_pager *f, int fd, uint64_t flushed) {
    f->base.ops = &file_ops;
    f->fd = fd;
    f->chunks_count = 0;
    f->chunks_byte_size = 0;
    f->flushed = flushed;
    f->appended = 0;
    f->pending = NULL;
    f->pending_count = 0;
    f->pending_capacity = 0;

    return extend_mapping(f, flushed * BTREE_PAGE_SIZE);
}

void file_pager_destroy(file_pager *f) {
    for (uint64_t i = 0; i < f->chunks_count; i++) {
        munmap(f->chunks[i].data, f->chunks[i].size);
    }

    free_pending_pages(f);
    free(f->pending);
}

int file_pager_write(file_pager *f) {
    if (extend_mapping(f, (f->flushed + f->appended) * BTREE_PAGE_SIZE) != 0) {
        return -1;
    }

    for (uint64_t i = 0; i < f->pending_count; i++) {
        if (write_page(f, &f->pending[i]) != 0) {
            return -1;
        }
    }

    f->flushed += f->appended;
    free_pending_pages(f);
    return 0;
}

void file_pager_discard(file_pager *f, uint64_t flushed) {
    free_pending_pages(f);
    f->flushed = flushed;
}

static const uint8_t *file_get(pager *p, uint64_t id) {
    file_pager *f = (file_pager *)p;
    uint8_t *pending = find_pending(f, id);

    if (pending != NULL) {
        return pending;
    }

    assert(id < f->flushed);
    uint64_t start = 0;

    for (uint64_t i = 0; i < f->chunks_count; i++) {
        uint64_t end = start + f->chunks[i].size / BTREE_PAGE_SIZE;

        if (id < end) {
            return f->chunks[i].data + (id - start) * BTREE_PAGE_SIZE;
        }

        start = end;
    }

    assert(!"page is not mapped");
    return NULL;
}

static uint64_t file_new(pager *p, const uint8_t *node) {
    file_pager *f = (file_pager *)p;
    uint64_t id = f->flushed + f->appended++;

    add_pending(f, id, node);

    return id;
}

static uint8_t *file_set(pager *p, uint64_t id) {
    file_pager *f = (file_pager *)p;
    uint8_t *pending = find_pending(f, id);

    if (pending != NULL) {
        return pending;
    }

    return add_pending(f, id, file_get(p, id));
}

static void file_free(pager *p, uint64_t id) {
    (void)p;
    (void)id;
}

static int write_page(file_pager *f, const pending_page *pending) {
    off_t offset = (off_t)(pending->id * BTREE_PAGE_SIZE);
    size_t written = 0;

    while (written < BTREE_PAGE_SIZE) {
        ssize_t n = pwrite(f->fd, pending->page + written, BTREE_PAGE_SIZE - written, offset + (off_t)written);

        if (n <= 0) {
            return -1;
        }

        written += (size_t)n;
    }

    return 0;
}

static int extend_mapping(file_pager *f, uint64_t size) {
    if (size <= f->chunks_byte_size) {
        return 0;
    }

    assert(f->chunks_count < FILE_PAGER_MAX_CHUNKS);

    uint64_t alloc = f->chunks_byte_size > FILE_PAGER_FIRST_CHUNK_SIZE ? f->chunks_byte_size : FILE_PAGER_FIRST_CHUNK_SIZE;

    while (f->chunks_byte_size + alloc < size) {
        alloc *= 2;
    }

    void *data = mmap(NULL, alloc, PROT_READ, MAP_SHARED, f->fd, (off_t)f->chunks_byte_size);

    if (data == MAP_FAILED) {
        return -1;
    }

    f->chunks[f->chunks_count++] = (file_chunk){.data = data, .size = alloc};
    f->chunks_byte_size += alloc;
    return 0;
}

static uint8_t *find_pending(file_pager *f, uint64_t id) {
    for (uint64_t i = 0; i < f->pending_count; i++) {
        if (f->pending[i].id == id) {
            return f->pending[i].page;
        }
    }

    return NULL;
}

static uint8_t *add_pending(file_pager *f, uint64_t id, const uint8_t *content) {
    if (f->pending_count == f->pending_capacity) {
        grow_pending(f);
    }

    uint8_t *page = malloc(BTREE_PAGE_SIZE);

    if (page == NULL) {
        abort();
    }

    memcpy(page, content, BTREE_PAGE_SIZE);
    f->pending[f->pending_count++] = (pending_page){.id = id, .page = page};

    return page;
}

static void grow_pending(file_pager *f) {
    uint64_t capacity = f->pending_capacity == 0 ? 8 : 2 * f->pending_capacity;
    pending_page *pending = realloc(f->pending, capacity * sizeof *pending);

    if (pending == NULL) {
        abort();
    }

    f->pending = pending;
    f->pending_capacity = capacity;
}

static void free_pending_pages(file_pager *f) {
    for (uint64_t i = 0; i < f->pending_count; i++) {
        free(f->pending[i].page);
    }

    f->pending_count = 0;
    f->appended = 0;
}
