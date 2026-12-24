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

static int open_temp_file(void);
static void write_page(int fd, uint64_t id, uint8_t marker);

int main(void) {
    test_reads_pages_already_in_file();
    test_new_pages_come_after_flushed_ones();
    test_reads_new_pages_from_memory();
    test_new_copies_page();
    test_maps_file_larger_than_first_chunk();
    test_init_fails_on_bad_file();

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
