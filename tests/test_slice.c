#include "slice.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"

static void test_compare_equal(void);
static void test_compare_same_length(void);
static void test_compare_prefix_comes_first(void);
static void test_compare_empty(void);
static void test_compare_bytes_as_unsigned(void);
static void test_compare_embedded_zero(void);

int main(void) {
    test_compare_equal();
    test_compare_same_length();
    test_compare_prefix_comes_first();
    test_compare_empty();
    test_compare_bytes_as_unsigned();
    test_compare_embedded_zero();

    printf("ok\n");
    return 0;
}

static void test_compare_equal(void) {
    assert(slice_compare(str("abc"), str("abc")) == 0);
}

static void test_compare_same_length(void) {
    assert(slice_compare(str("a"), str("b")) < 0);
    assert(slice_compare(str("b"), str("a")) > 0);
}

static void test_compare_prefix_comes_first(void) {
    assert(slice_compare(str("a"), str("ab")) < 0);
    assert(slice_compare(str("ab"), str("a")) > 0);
}

static void test_compare_empty(void) {
    slice empty = {0};

    assert(slice_compare(empty, empty) == 0);
    assert(slice_compare(empty, str("a")) < 0);
    assert(slice_compare(str("a"), empty) > 0);
}

static void test_compare_bytes_as_unsigned(void) {
    uint8_t low[] = {0x01};
    uint8_t high[] = {0xFF};

    assert(slice_compare((slice){low, 1}, (slice){high, 1}) < 0);
}

static void test_compare_embedded_zero(void) {
    uint8_t a[] = {0x00, 0x01};
    uint8_t b[] = {0x00, 0x02};

    assert(slice_compare((slice){a, 2}, (slice){b, 2}) < 0);
}
