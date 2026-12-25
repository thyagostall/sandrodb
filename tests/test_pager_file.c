#include "pager_file.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#include "helpers.h"
#include "node.h"

static void test_reads_pages_already_in_file(void);
static void test_new_pages_come_after_flushed_ones(void);
static void test_reads_new_pages_from_memory(void);
static void test_new_copies_page(void);
static void test_maps_file_larger_than_first_chunk(void);
static void test_init_fails_on_bad_file(void);
static void test_write_appends_pages_to_file(void);
static void test_reads_written_pages_through_mapping(void);
static void test_reopened_pager_reads_written_pages(void);
static void test_write_without_new_pages_does_nothing(void);
static void test_write_past_first_chunk_adds_chunk(void);
static void test_write_fails_on_closed_file(void);
static void test_reads_set_page_before_write(void);
static void test_set_leaves_file_unchanged_until_write(void);
static void test_write_puts_set_page_at_its_offset(void);

static int open_temp_file(void);
static void write_page(int fd, uint64_t id, uint8_t marker);

int main(void) {
    test_reads_pages_already_in_file();
    test_new_pages_come_after_flushed_ones();
    test_reads_new_pages_from_memory();
    test_new_copies_page();
    test_maps_file_larger_than_first_chunk();
    test_init_fails_on_bad_file();
    test_write_appends_pages_to_file();
    test_reads_written_pages_through_mapping();
    test_reopened_pager_reads_written_pages();
    test_write_without_new_pages_does_nothing();
    test_write_past_first_chunk_adds_chunk();
    test_write_fails_on_closed_file();
    test_reads_set_page_before_write();
    test_set_leaves_file_unchanged_until_write();
    test_write_puts_set_page_at_its_offset();

    printf("ok\n");
    return 0;
}

static void test_reads_pages_already_in_file(void) {
    int fd = open_temp_file();
    file_pager file;

    write_page(fd, 1, 0xAA);
    write_page(fd, 2, 0xBB);
    write_page(fd, 3, 0xCC);

    assert(file_pager_init(&file, fd, 4) == 0);

    assert(pager_get(&file.base, 1)[BTREE_PAGE_SIZE - 1] == 0xAA);
    assert(pager_get(&file.base, 2)[BTREE_PAGE_SIZE - 1] == 0xBB);
    assert(pager_get(&file.base, 3)[BTREE_PAGE_SIZE - 1] == 0xCC);

    file_pager_destroy(&file);
    close(fd);
}

static void test_new_pages_come_after_flushed_ones(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    write_page(fd, 1, 0xAA);
    assert(file_pager_init(&file, fd, 2) == 0);
    make_page(page, 0xBB);

    uint64_t first = pager_new(&file.base, page);
    uint64_t second = pager_new(&file.base, page);

    assert(first == 2);
    assert(second == 3);

    file_pager_destroy(&file);
    close(fd);
}

static void test_reads_new_pages_from_memory(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);

    uint64_t id = pager_new(&file.base, page);

    assert(pager_get(&file.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_new_copies_page(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);

    uint64_t id = pager_new(&file.base, page);
    make_page(page, 0xBB);

    assert(pager_get(&file.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_maps_file_larger_than_first_chunk(void) {
    uint64_t last = FILE_PAGER_FIRST_CHUNK_SIZE / BTREE_PAGE_SIZE + 1;
    int fd = open_temp_file();
    file_pager file;

    write_page(fd, 1, 0xAA);
    write_page(fd, last, 0xBB);

    assert(file_pager_init(&file, fd, last + 1) == 0);

    assert(pager_get(&file.base, 1)[BTREE_PAGE_SIZE - 1] == 0xAA);
    assert(pager_get(&file.base, last)[BTREE_PAGE_SIZE - 1] == 0xBB);

    file_pager_destroy(&file);
    close(fd);
}

static void test_init_fails_on_bad_file(void) {
    file_pager file;

    assert(file_pager_init(&file, -1, 1) == -1);

    file_pager_destroy(&file);
}

static void test_write_appends_pages_to_file(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    uint8_t on_disk[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);
    pager_new(&file.base, page);
    make_page(page, 0xBB);
    pager_new(&file.base, page);

    assert(file_pager_write(&file) == 0);

    assert(file.flushed == 3);
    assert(file.pending_count == 0);
    assert(pread(fd, on_disk, BTREE_PAGE_SIZE, 1 * BTREE_PAGE_SIZE) == BTREE_PAGE_SIZE);
    assert(on_disk[BTREE_PAGE_SIZE - 1] == 0xAA);
    assert(pread(fd, on_disk, BTREE_PAGE_SIZE, 2 * BTREE_PAGE_SIZE) == BTREE_PAGE_SIZE);
    assert(on_disk[BTREE_PAGE_SIZE - 1] == 0xBB);

    file_pager_destroy(&file);
    close(fd);
}

static void test_reads_written_pages_through_mapping(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);
    uint64_t id = pager_new(&file.base, page);

    assert(file_pager_write(&file) == 0);

    assert(pager_get(&file.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_reopened_pager_reads_written_pages(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);
    uint64_t id = pager_new(&file.base, page);
    assert(file_pager_write(&file) == 0);
    file_pager_destroy(&file);

    assert(file_pager_init(&file, fd, 2) == 0);

    assert(pager_get(&file.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_write_without_new_pages_does_nothing(void) {
    int fd = open_temp_file();
    file_pager file;

    write_page(fd, 1, 0xAA);
    assert(file_pager_init(&file, fd, 2) == 0);

    assert(file_pager_write(&file) == 0);

    assert(file.flushed == 2);
    assert(pager_get(&file.base, 1)[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_write_past_first_chunk_adds_chunk(void) {
    uint64_t count = FILE_PAGER_FIRST_CHUNK_SIZE / BTREE_PAGE_SIZE;
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);

    for (uint64_t i = 0; i < count; i++) {
        pager_new(&file.base, page);
    }

    make_page(page, 0xBB);
    uint64_t last = pager_new(&file.base, page);

    assert(file_pager_write(&file) == 0);

    assert(file.chunks_count == 2);
    assert(pager_get(&file.base, 1)[BTREE_PAGE_SIZE - 1] == 0xAA);
    assert(pager_get(&file.base, last)[BTREE_PAGE_SIZE - 1] == 0xBB);

    file_pager_destroy(&file);
    close(fd);
}

static void test_write_fails_on_closed_file(void) {
    int fd = open_temp_file();
    uint8_t page[BTREE_PAGE_SIZE];
    file_pager file;

    assert(file_pager_init(&file, fd, 1) == 0);
    make_page(page, 0xAA);
    pager_new(&file.base, page);
    close(fd);

    assert(file_pager_write(&file) == -1);

    assert(file.flushed == 1);
    assert(file.pending_count == 1);

    file_pager_destroy(&file);
}

static void test_reads_set_page_before_write(void) {
    int fd = open_temp_file();
    file_pager file;
    write_page(fd, 1, 0xAA);
    assert(file_pager_init(&file, fd, 2) == 0);

    pager_set(&file.base, 1)[BTREE_PAGE_SIZE - 1] = 0xBB;

    assert(pager_get(&file.base, 1)[BTREE_PAGE_SIZE - 1] == 0xBB);
    assert(pager_set(&file.base, 1) == pager_get(&file.base, 1));

    file_pager_destroy(&file);
    close(fd);
}

static void test_set_leaves_file_unchanged_until_write(void) {
    int fd = open_temp_file();
    uint8_t on_disk[BTREE_PAGE_SIZE];
    file_pager file;
    write_page(fd, 1, 0xAA);
    assert(file_pager_init(&file, fd, 2) == 0);

    pager_set(&file.base, 1)[BTREE_PAGE_SIZE - 1] = 0xBB;

    assert(pread(fd, on_disk, BTREE_PAGE_SIZE, 1 * BTREE_PAGE_SIZE) == BTREE_PAGE_SIZE);
    assert(on_disk[BTREE_PAGE_SIZE - 1] == 0xAA);

    file_pager_destroy(&file);
    close(fd);
}

static void test_write_puts_set_page_at_its_offset(void) {
    int fd = open_temp_file();
    uint8_t on_disk[BTREE_PAGE_SIZE];
    file_pager file;
    write_page(fd, 1, 0xAA);
    assert(file_pager_init(&file, fd, 2) == 0);
    pager_set(&file.base, 1)[BTREE_PAGE_SIZE - 1] = 0xBB;

    assert(file_pager_write(&file) == 0);

    assert(file.flushed == 2);
    assert(pread(fd, on_disk, BTREE_PAGE_SIZE, 1 * BTREE_PAGE_SIZE) == BTREE_PAGE_SIZE);
    assert(on_disk[BTREE_PAGE_SIZE - 1] == 0xBB);

    file_pager_destroy(&file);
    close(fd);
}

static int open_temp_file(void) {
    char path[] = "/tmp/sandrodb-test-XXXXXX";
    int fd = mkstemp(path);

    assert(fd >= 0);
    unlink(path);

    return fd;
}

static void write_page(int fd, uint64_t id, uint8_t marker) {
    uint8_t page[BTREE_PAGE_SIZE];

    make_page(page, marker);

    assert(pwrite(fd, page, BTREE_PAGE_SIZE, (off_t)(id * BTREE_PAGE_SIZE)) == BTREE_PAGE_SIZE);
}
