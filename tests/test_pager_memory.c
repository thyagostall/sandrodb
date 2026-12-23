#include "pager_memory.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "node.h"

static void test_ids_start_at_one(void);
static void test_get_returns_stored_page(void);
static void test_new_copies_the_page(void);
static void test_free_keeps_other_pages(void);
static void test_many_pages(void);

static void make_page(uint8_t *page, uint8_t marker);

int main(void) {
    test_ids_start_at_one();
    test_get_returns_stored_page();
    test_new_copies_the_page();
    test_free_keeps_other_pages();
    test_many_pages();

    printf("ok\n");
    return 0;
}

static void test_ids_start_at_one(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager_init(&mem);
    make_page(page, 1);

    uint64_t first = pager_new(&mem.base, page);
    uint64_t second = pager_new(&mem.base, page);

    assert(first == 1);
    assert(second == 2);

    memory_pager_destroy(&mem);
}

static void test_get_returns_stored_page(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager_init(&mem);
    make_page(page, 42);

    uint64_t id = pager_new(&mem.base, page);

    assert(memcmp(pager_get(&mem.base, id), page, BTREE_PAGE_SIZE) == 0);

    memory_pager_destroy(&mem);
}

static void test_new_copies_the_page(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager_init(&mem);
    make_page(page, 1);

    uint64_t id = pager_new(&mem.base, page);
    make_page(page, 2);

    assert(pager_get(&mem.base, id)[BTREE_PAGE_SIZE - 1] == 1);

    memory_pager_destroy(&mem);
}

static void test_free_keeps_other_pages(void) {
    memory_pager mem;
    uint8_t first_page[BTREE_PAGE_SIZE];
    uint8_t second_page[BTREE_PAGE_SIZE];
    memory_pager_init(&mem);
    make_page(first_page, 1);
    make_page(second_page, 2);

    uint64_t first = pager_new(&mem.base, first_page);
    uint64_t second = pager_new(&mem.base, second_page);
    pager_free(&mem.base, first);

    assert(pager_get(&mem.base, second)[BTREE_PAGE_SIZE - 1] == 2);

    memory_pager_destroy(&mem);
}

static void test_many_pages(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager_init(&mem);

    for (uint8_t i = 1; i <= 100; i++) {
        make_page(page, i);
        assert(pager_new(&mem.base, page) == i);
    }

    for (uint8_t i = 1; i <= 100; i++) {
        assert(pager_get(&mem.base, i)[BTREE_PAGE_SIZE - 1] == i);
    }

    memory_pager_destroy(&mem);
}

static void make_page(uint8_t *page, uint8_t marker) {
    memset(page, 0, BTREE_PAGE_SIZE);
    node_set_type(page, NODE_LEAF);
    page[BTREE_PAGE_SIZE - 1] = marker;
}
