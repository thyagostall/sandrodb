#include "pager_recycle.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"
#include "pager_memory.h"

static void test_free_should_add_page_to_list(void);
static void test_new_should_append_when_list_is_empty(void);
static void test_new_should_reuse_free_page(void);

int main(void) {
    test_free_should_add_page_to_list();

    test_new_should_append_when_list_is_empty();
    test_new_should_reuse_free_page();

    printf("ok\n");
    return 0;
}

static void test_free_should_add_page_to_list(void) {
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager mem;
    free_list fl;
    recycle_pager recycle;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    recycle_pager_init(&recycle, &mem.base, &fl);
    make_page(page, 0xAA);
    uint64_t id = pager_new(&recycle.base, page);

    pager_free(&recycle.base, id);

    free_list_set_max_seq(&fl);
    assert(free_list_pop(&fl) == id);

    memory_pager_destroy(&mem);
}

static void test_new_should_append_when_list_is_empty(void) {
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager mem;
    free_list fl;
    recycle_pager recycle;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    recycle_pager_init(&recycle, &mem.base, &fl);
    make_page(page, 0xAA);

    uint64_t id = pager_new(&recycle.base, page);

    assert(id == fl.head_page + 1);
    assert(pager_get(&recycle.base, id)[BTREE_PAGE_SIZE - 1] == 0xAA);

    memory_pager_destroy(&mem);
}

static void test_new_should_reuse_free_page(void) {
    uint8_t page[BTREE_PAGE_SIZE];
    memory_pager mem;
    free_list fl;
    recycle_pager recycle;

    memory_pager_init(&mem);
    free_list_create(&fl, &mem.base);
    recycle_pager_init(&recycle, &mem.base, &fl);
    make_page(page, 0xAA);
    uint64_t old = pager_new(&recycle.base, page);
    pager_free(&recycle.base, old);
    free_list_set_max_seq(&fl);
    make_page(page, 0xBB);

    uint64_t reused = pager_new(&recycle.base, page);

    assert(reused == old);
    assert(pager_get(&recycle.base, reused)[BTREE_PAGE_SIZE - 1] == 0xBB);

    memory_pager_destroy(&mem);
}
