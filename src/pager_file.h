#ifndef PAGER_FILE_H
#define PAGER_FILE_H

#include <stdint.h>

#include "pager.h"

#define FILE_PAGER_FIRST_CHUNK_SIZE ((uint64_t)64 << 20)
#define FILE_PAGER_MAX_CHUNKS       40

typedef struct {
    uint8_t *data;
    uint64_t size;
} file_chunk;

typedef struct {
    uint64_t id;
    uint8_t *page;
} pending_page;

typedef struct {
    pager base;
    int fd;

    file_chunk chunks[FILE_PAGER_MAX_CHUNKS];
    uint64_t chunks_count;
    uint64_t chunks_byte_size;

    uint64_t flushed;
    uint64_t appended;

    pending_page *pending;
    uint64_t pending_count;
    uint64_t pending_capacity;
} file_pager;

int file_pager_init(file_pager *f, int fd, uint64_t flushed);
void file_pager_destroy(file_pager *f);
int file_pager_write(file_pager *f);
void file_pager_discard(file_pager *f, uint64_t flushed);

#endif
