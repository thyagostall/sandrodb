#define _DEFAULT_SOURCE
#define _XOPEN_SOURCE 700

#include "pager_file.h"

#include <assert.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/uio.h>

#include "node.h"

_Static_assert(FILE_PAGER_FIRST_CHUNK_SIZE % BTREE_PAGE_SIZE == 0,
               "a page must never be split across two chunks");

static const uint8_t *file_get(pager *p, uint64_t id);
static uint64_t file_new(pager *p, const uint8_t *node);
static void file_free(pager *p, uint64_t id);
static int write_batch(file_pager *f, uint64_t first, uint64_t count);
static int extend_mapping(file_pager *f, uint64_t size);
static void grow_temp(file_pager *f);
static void free_temp_pages(file_pager *f);

static const pager_ops file_ops = {
    .get = file_get,
    .new = file_new,
    .free = file_free,
};

int file_pager_init(file_pager *f, int fd, uint64_t flushed) {
    f->base.ops = &file_ops;
    f->fd = fd;
    f->chunks_count = 0;
    f->chunks_byte_size = 0;
    f->flushed = flushed;
    f->temp = NULL;
    f->temp_count = 0;
    f->temp_capacity = 0;

    return extend_mapping(f, flushed * BTREE_PAGE_SIZE);
}

void file_pager_destroy(file_pager *f) {
    for (uint64_t i = 0; i < f->chunks_count; i++) {
        munmap(f->chunks[i].data, f->chunks[i].size);
    }

    free_temp_pages(f);
    free(f->temp);
}

int file_pager_write(file_pager *f) {
    if (extend_mapping(f, (f->flushed + f->temp_count) * BTREE_PAGE_SIZE) != 0) {
        return -1;
    }

    for (uint64_t first = 0; first < f->temp_count; first += IOV_MAX) {
        uint64_t count = f->temp_count - first < IOV_MAX ? f->temp_count - first : IOV_MAX;

        if (write_batch(f, first, count) != 0) {
            return -1;
        }
    }

    f->flushed += f->temp_count;
    free_temp_pages(f);
    return 0;
}

void file_pager_discard(file_pager *f, uint64_t flushed) {
    free_temp_pages(f);
    f->flushed = flushed;
}

static const uint8_t *file_get(pager *p, uint64_t id) {
    file_pager *f = (file_pager *)p;

    if (id >= f->flushed) {
        assert(id - f->flushed < f->temp_count);
        return f->temp[id - f->flushed];
    }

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

    if (f->temp_count == f->temp_capacity) {
        grow_temp(f);
    }

    uint8_t *page = malloc(BTREE_PAGE_SIZE);

    if (page == NULL) {
        abort();
    }

    memcpy(page, node, BTREE_PAGE_SIZE);
    f->temp[f->temp_count] = page;

    return f->flushed + f->temp_count++;
}

static void file_free(pager *p, uint64_t id) {
    (void)p;
    (void)id;
}

static int write_batch(file_pager *f, uint64_t first, uint64_t count) {
    struct iovec iov[IOV_MAX];
    struct iovec *next = iov;
    off_t offset = (off_t)((f->flushed + first) * BTREE_PAGE_SIZE);

    for (uint64_t i = 0; i < count; i++) {
        iov[i] = (struct iovec){.iov_base = f->temp[first + i], .iov_len = BTREE_PAGE_SIZE};
    }

    while (count > 0) {
        ssize_t written = pwritev(f->fd, next, (int)count, offset);

        if (written <= 0) {
            return -1;
        }

        offset += written;

        size_t left = (size_t)written;

        while (left > 0 && left >= next->iov_len) {
            left -= next->iov_len;
            next++;
            count--;
        }

        if (left > 0) {
            next->iov_base = (uint8_t *)next->iov_base + left;
            next->iov_len -= left;
        }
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

static void grow_temp(file_pager *f) {
    uint64_t capacity = f->temp_capacity == 0 ? 8 : 2 * f->temp_capacity;
    uint8_t **temp = realloc(f->temp, capacity * sizeof *temp);

    if (temp == NULL) {
        abort();
    }

    f->temp = temp;
    f->temp_capacity = capacity;
}

static void free_temp_pages(file_pager *f) {
    for (uint64_t i = 0; i < f->temp_count; i++) {
        free(f->temp[i]);
    }

    f->temp_count = 0;
}
