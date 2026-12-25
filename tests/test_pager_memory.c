#include "pager_memory.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "helpers.h"
#include "node.h"

static void test_free_should_keep_other_pages(void);
static void test_get_should_return_stored_page(void);
static void test_new_should_start_ids_at_one(void);
static void test_new_should_grow_past_initial_capacity(void);
static void test_new_should_copy_page(void);
static void test_set_should_change_stored_page(void);

int main(void) {
    test_free_should_keep_other_pages();

    test_get_should_return_stored_page();

    test_new_should_start_ids_at_one();
    test_new_should_grow_past_initial_capacity();
    test_new_should_copy_page();

    test_set_should_change_stored_page();

    printf("ok\n");
    return 0;
}

static void test_free_should_keep_other_pages(void) {
    memory_pager mem;
    uint8_t first_page[BTREE_PAGE_SIZE];
    uint8_t second_page[BTREE_PAGE_SIZE];

    memory_pager_init(&mem);
    make_page(first_page, 0xAA);
    make_page(second_page, 0xBB);
    uint64_t first = pager_new(&mem.base, first_page);
    uint64_t second = pager_new(&mem.base, second_page);

    pager_free(&mem.base, first);

    assert(pager_get(&mem.base, second)[BTREE_PAGE_SIZE - 1] == 0xBB);

    memory_pager_destroy(&mem);
}

static void test_get_should_return_stored_page(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];

    memory_pager_init(&mem);
    make_page(page, 0xAA);

    uint64_t id = pager_new(&mem.base, page);

    assert(memcmp(pager_get(&mem.base, id), page, BTREE_PAGE_SIZE) == 0);

    memory_pager_destroy(&mem);
}

static void test_new_should_start_ids_at_one(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];

    memory_pager_init(&mem);
    make_page(page, 0xAA);

    uint64_t first = pager_new(&mem.base, page);
    uint64_t second = pager_new(&mem.base, page);

    assert(first == 1);
    assert(second == 2);

    memory_pager_destroy(&mem);
}

static void test_new_should_grow_past_initial_capacity(void) {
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

static void test_new_should_copy_page(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];

    memory_pager_init(&mem);
    make_page(page, 0xAA);

    uint64_t id = pager_new(&mem.base, page);
    make_page(page, 0xBB);

    assert(pager_get(&mem.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    memory_pager_destroy(&mem);
}

static void test_set_should_change_stored_page(void) {
    memory_pager mem;
    uint8_t page[BTREE_PAGE_SIZE];

    memory_pager_init(&mem);
    make_page(page, 0xAA);
    uint64_t id = pager_new(&mem.base, page);

    pager_set(&mem.base, id)[BTREE_PAGE_SIZE - 1] = 0xBB;

    assert(pager_get(&mem.base, id)[BTREE_PAGE_SIZE - 1] == 0xBB);

    memory_pager_destroy(&mem);
}
