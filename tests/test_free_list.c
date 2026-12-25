#include "free_list.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "pager_memory.h"

enum { FIRST_ITEM = 1000 };

static void test_pop_should_return_zero_when_empty(void);
static void test_pop_should_return_zero_for_items_pushed_after_max_seq(void);
static void test_pop_should_return_items_after_max_seq_advances(void);
static void test_pop_should_return_items_in_push_order(void);
static void test_pop_should_return_items_in_order_across_pages(void);
static void test_pop_should_recycle_emptied_head_page(void);
static void test_push_should_add_tail_page_when_full(void);
static void test_push_should_take_new_tail_page_from_list(void);
static void test_push_should_recycle_head_page_it_empties(void);

static void push_items(free_list *fl, uint64_t count);
static void pop_items(free_list *fl, uint64_t count);
static uint64_t fill_and_drain_first_page(free_list *fl, memory_pager *mem);

int main(void) {
    test_pop_should_return_zero_when_empty();
    test_pop_should_return_zero_for_items_pushed_after_max_seq();
    test_pop_should_return_items_after_max_seq_advances();
    test_pop_should_return_items_in_push_order();
    test_pop_should_return_items_in_order_across_pages();
    test_pop_should_recycle_emptied_head_page();

    test_push_should_add_tail_page_when_full();
    test_push_should_take_new_tail_page_from_list();
    test_push_should_recycle_head_page_it_empties();

    printf("ok\n");
    return 0;
}

static void test_pop_should_return_zero_when_empty(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);

    assert(free_list_pop(&fl) == 0);

    memory_pager_destroy(&mem);
}

static void test_pop_should_return_zero_for_items_pushed_after_max_seq(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    free_list_push(&fl, 10);
    free_list_set_max_seq(&fl);
    free_list_push(&fl, 20);
    free_list_pop(&fl);

    assert(free_list_pop(&fl) == 0);

    memory_pager_destroy(&mem);
}

static void test_pop_should_return_items_after_max_seq_advances(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    free_list_push(&fl, 10);
    free_list_set_max_seq(&fl);
    free_list_push(&fl, 20);
    free_list_pop(&fl);

    free_list_set_max_seq(&fl);

    assert(free_list_pop(&fl) == 20);

    memory_pager_destroy(&mem);
}

static void test_pop_should_return_items_in_push_order(void) {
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

static void test_pop_should_return_items_in_order_across_pages(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    push_items(&fl, FREE_LIST_CAP + 1);
    free_list_set_max_seq(&fl);

    for (uint64_t i = 0; i < FREE_LIST_CAP + 1; i++) {
        assert(free_list_pop(&fl) == FIRST_ITEM + i);
    }

    memory_pager_destroy(&mem);
}

static void test_pop_should_recycle_emptied_head_page(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.head_page;
    push_items(&fl, FREE_LIST_CAP);
    free_list_set_max_seq(&fl);

    pop_items(&fl, FREE_LIST_CAP);

    free_list_set_max_seq(&fl);
    assert(fl.head_page != first_list_page);
    assert(free_list_pop(&fl) == first_list_page);

    memory_pager_destroy(&mem);
}

static void test_push_should_add_tail_page_when_full(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.tail_page;

    push_items(&fl, FREE_LIST_CAP);

    assert(fl.tail_page != first_list_page);
    assert(memory_pager_live_pages(&mem) == 2);

    memory_pager_destroy(&mem);
}

static void test_push_should_take_new_tail_page_from_list(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t free_page = fill_and_drain_first_page(&fl, &mem);

    push_items(&fl, FREE_LIST_CAP);

    assert(fl.tail_page == free_page);

    memory_pager_destroy(&mem);
}

static void test_push_should_recycle_head_page_it_empties(void) {
    memory_pager mem;
    free_list fl;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    uint64_t first_list_page = fl.head_page;
    fill_and_drain_first_page(&fl, &mem);

    push_items(&fl, FREE_LIST_CAP);

    free_list_set_max_seq(&fl);
    pop_items(&fl, FREE_LIST_CAP);
    assert(free_list_pop(&fl) == first_list_page);

    memory_pager_destroy(&mem);
}

static void push_items(free_list *fl, uint64_t count) {
    for (uint64_t i = 0; i < count; i++) {
        free_list_push(fl, FIRST_ITEM + i);
    }
}

static void pop_items(free_list *fl, uint64_t count) {
    for (uint64_t i = 0; i < count; i++) {
        free_list_pop(fl);
    }
}

static uint64_t fill_and_drain_first_page(free_list *fl, memory_pager *mem) {
    uint8_t empty[BTREE_PAGE_SIZE] = {0};
    uint64_t free_page = pager_new(&mem->base, empty);

    push_items(fl, FREE_LIST_CAP - 1);
    free_list_push(fl, free_page);
    free_list_set_max_seq(fl);
    pop_items(fl, FREE_LIST_CAP - 1);

    return free_page;
}
