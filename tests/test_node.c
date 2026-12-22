#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "node.h"

static void test_put_get_type(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_put_type(node, NODE_LEAF);

    assert(node_get_type(node) == NODE_LEAF);
    assert(node[0] == NODE_LEAF);
    assert(node[1] == 0);
}

static void test_put_get_key_count(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_put_key_count(node, 0x0102);

    assert(node_get_key_count(node) == 0x0102);
    assert(node[2] == 0x02);
    assert(node[3] == 0x01);
}

static void test_type_and_key_count_are_independent(void) {
    uint8_t node[BTREE_PAGE_SIZE] = {0};

    node_put_type(node, NODE_INTERNAL);
    node_put_key_count(node, 7);

    assert(node_get_type(node) == NODE_INTERNAL);
    assert(node_get_key_count(node) == 7);
}

int main(void) {
    test_put_get_type();
    test_put_get_key_count();
    test_type_and_key_count_are_independent();

    printf("ok\n");
    return 0;
}
