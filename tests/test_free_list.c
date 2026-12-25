#include "free_list.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "pager_memory.h"

enum { FIRST_ITEM = 1000 };

static void test_pop_returns_items_in_push_order(void);
static void test_pop_on_empty_list_returns_zero(void);
static void test_pop_skips_items_pushed_after_max_seq(void);
static void test_push_past_page_capacity_adds_tail_page(void);
static void test_consumed_head_page_is_recycled(void);
static void test_new_tail_page_reuses_free_page(void);

int main(void) {
    test_pop_returns_items_in_push_order();
    test_pop_on_empty_list_returns_zero();
    test_pop_skips_items_pushed_after_max_seq();
    test_push_past_page_capacity_adds_tail_page();
    test_consumed_head_page_is_recycled();
    test_new_tail_page_reuses_free_page();

    printf("ok\n");
    return 0;
}

static void test_pop_returns_items_in_push_order(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    free_list_push(&fl, 10);
    free_list_push(&fl, 20);
    free_list_push(&fl, 30);
    free_list_set_max_seq(&fl);

    assert(free_list_pop(&fl) == 10);
    assert(free_list_pop(&fl) == 20);
    assert(free_list_pop(&fl) == 30);

    memory_pager_destroy(&mem);
}

static void test_pop_on_empty_list_returns_zero(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);

    assert(free_list_pop(&fl) == 0);

    memory_pager_destroy(&mem);
}

static void test_pop_skips_items_pushed_after_max_seq(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    free_list_push(&fl, 10);
    free_list_set_max_seq(&fl);
    free_list_push(&fl, 20);

    assert(free_list_pop(&fl) == 10);
    assert(free_list_pop(&fl) == 0);

    free_list_set_max_seq(&fl);

    assert(free_list_pop(&fl) == 20);

    memory_pager_destroy(&mem);
}

static void test_push_past_page_capacity_adds_tail_page(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.tail_page;

    for (uint64_t i = 0; i < FREE_LIST_CAP + 1; i++) {
        free_list_push(&fl, FIRST_ITEM + i);
    }

    assert(fl.tail_page != first_list_page);
    assert(memory_pager_live_pages(&mem) == 2);

    free_list_set_max_seq(&fl);

    for (uint64_t i = 0; i < FREE_LIST_CAP + 1; i++) {
        assert(free_list_pop(&fl) == FIRST_ITEM + i);
    }

    memory_pager_destroy(&mem);
}

static void test_consumed_head_page_is_recycled(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.head_page;

    for (uint64_t i = 0; i < FREE_LIST_CAP; i++) {
        free_list_push(&fl, FIRST_ITEM + i);
    }

    free_list_set_max_seq(&fl);

    for (uint64_t i = 0; i < FREE_LIST_CAP; i++) {
        assert(free_list_pop(&fl) == FIRST_ITEM + i);
    }

    assert(fl.head_page != first_list_page);

    free_list_set_max_seq(&fl);

    assert(free_list_pop(&fl) == first_list_page);

    memory_pager_destroy(&mem);
}

static void test_new_tail_page_reuses_free_page(void) {
    uint8_t empty[BTREE_PAGE_SIZE] = {0};
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.head_page;
    uint64_t free_page = pager_new(&mem.base, empty);

    for (uint64_t i = 0; i < FREE_LIST_CAP - 1; i++) {
        free_list_push(&fl, FIRST_ITEM + i);
    }

    free_list_push(&fl, free_page);
    free_list_set_max_seq(&fl);

    for (uint64_t i = 0; i < FREE_LIST_CAP - 1; i++) {
        assert(free_list_pop(&fl) == FIRST_ITEM + i);
    }

    for (uint64_t i = 0; i < FREE_LIST_CAP; i++) {
        free_list_push(&fl, FIRST_ITEM + i);
    }

    assert(fl.tail_page == free_page);

    free_list_set_max_seq(&fl);

    for (uint64_t i = 0; i < FREE_LIST_CAP; i++) {
        assert(free_list_pop(&fl) == FIRST_ITEM + i);
    }

    assert(free_list_pop(&fl) == first_list_page);

    memory_pager_destroy(&mem);
}
