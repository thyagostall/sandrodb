#include "free_list.h"

#include <assert.h>

#include "bytes.h"

static uint64_t pop_head(free_list *fl, uint64_t *old_head);
static uint64_t new_list_page(free_list *fl);
static uint16_t seq_to_slot(uint64_t seq);
static uint64_t get_next(const uint8_t *list_page);
static void set_next(uint8_t *list_page, uint64_t next);
static uint64_t get_item(const uint8_t *list_page, uint16_t slot);
static void set_item(uint8_t *list_page, uint16_t slot, uint64_t id);

void free_list_create(free_list *fl, pager *pager) {
    fl->pager = pager;

    fl->head_page = new_list_page(fl);
    fl->head_seq = 0;
    fl->tail_page = fl->head_page;
    fl->tail_seq = 0;

    fl->max_seq = 0;
}

uint64_t free_list_pop(free_list *fl) {
    uint64_t old_head = 0;
    uint64_t id = pop_head(fl, &old_head);

    if (old_head != 0) {
        free_list_push(fl, old_head);
    }

    return id;
}

void free_list_push(free_list *fl, uint64_t id) {
    set_item(pager_set(fl->pager, fl->tail_page), seq_to_slot(fl->tail_seq), id);
    fl->tail_seq++;

    if (seq_to_slot(fl->tail_seq) != 0) {
        return;
    }

    uint64_t old_head = 0;
    uint64_t next = pop_head(fl, &old_head);

    if (next == 0) {
        next = new_list_page(fl);
    }

    set_next(pager_set(fl->pager, fl->tail_page), next);
    fl->tail_page = next;

    if (old_head != 0) {
        set_item(pager_set(fl->pager, fl->tail_page), 0, old_head);
        fl->tail_seq++;
    }
}

void free_list_set_max_seq(free_list *fl) {
    fl->max_seq = fl->tail_seq;
}

static uint64_t pop_head(free_list *fl, uint64_t *old_head) {
    if (fl->head_seq == fl->max_seq) {
        return 0;
    }

    const uint8_t *list_page = pager_get(fl->pager, fl->head_page);
    uint64_t id = get_item(list_page, seq_to_slot(fl->head_seq));
    fl->head_seq++;

    if (seq_to_slot(fl->head_seq) == 0) {
        *old_head = fl->head_page;
        fl->head_page = get_next(list_page);
        assert(fl->head_page != 0);
    }

    return id;
}

static uint64_t new_list_page(free_list *fl) {
    uint8_t list_page[BTREE_PAGE_SIZE] = {0};

    return pager_new(fl->pager, list_page);
}

static uint16_t seq_to_slot(uint64_t seq) {
    return (uint16_t)(seq % FREE_LIST_CAP);
}

static uint64_t get_next(const uint8_t *list_page) {
    return get_u64(list_page);
}

static void set_next(uint8_t *list_page, uint64_t next) {
    set_u64(list_page, next);
}

static uint64_t get_item(const uint8_t *list_page, uint16_t slot) {
    return get_u64(list_page + FREE_LIST_HEADER + 8 * slot);
}

static void set_item(uint8_t *list_page, uint16_t slot, uint64_t id) {
    set_u64(list_page + FREE_LIST_HEADER + 8 * slot, id);
}
