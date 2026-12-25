#include "slice.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

#include "helpers.h"

static void test_compare_should_return_less_when_first_is_empty(void);
static void test_compare_should_return_greater_when_second_is_empty(void);
static void test_compare_should_return_less_when_first_is_prefix(void);
static void test_compare_should_return_greater_when_second_is_prefix(void);
static void test_compare_should_return_zero_when_equal(void);
static void test_compare_should_return_less_when_first_byte_is_lower(void);
static void test_compare_should_return_greater_when_first_byte_is_higher(void);
static void test_compare_should_return_less_when_first_byte_is_lower_unsigned(void);
static void test_compare_should_return_greater_when_first_byte_is_higher_unsigned(void);
static void test_compare_should_return_less_when_first_is_lower_after_zero_byte(void);
static void test_compare_should_return_greater_when_first_is_higher_after_zero_byte(void);

int main(void) {
    test_compare_should_return_less_when_first_is_empty();
    test_compare_should_return_greater_when_second_is_empty();

    test_compare_should_return_less_when_first_is_prefix();
    test_compare_should_return_greater_when_second_is_prefix();

    test_compare_should_return_zero_when_equal();

    test_compare_should_return_less_when_first_byte_is_lower();
    test_compare_should_return_greater_when_first_byte_is_higher();

    test_compare_should_return_less_when_first_byte_is_lower_unsigned();
    test_compare_should_return_greater_when_first_byte_is_higher_unsigned();

    test_compare_should_return_less_when_first_is_lower_after_zero_byte();
    test_compare_should_return_greater_when_first_is_higher_after_zero_byte();

    printf("ok\n");
    return 0;
}

static void test_compare_should_return_less_when_first_is_empty(void) {
    slice empty = {0};

    assert(slice_compare(empty, str("a")) < 0);
}

static void test_compare_should_return_greater_when_second_is_empty(void) {
    slice empty = {0};

    assert(slice_compare(str("a"), empty) > 0);
}

static void test_compare_should_return_less_when_first_is_prefix(void) {
    assert(slice_compare(str("a"), str("ab")) < 0);
}

static void test_compare_should_return_greater_when_second_is_prefix(void) {
    assert(slice_compare(str("ab"), str("a")) > 0);
}

static void test_compare_should_return_zero_when_equal(void) {
    slice empty = {0};

    assert(slice_compare(str("abc"), str("abc")) == 0);
    assert(slice_compare(empty, empty) == 0);
}

static void test_compare_should_return_less_when_first_byte_is_lower(void) {
    assert(slice_compare(str("a"), str("b")) < 0);
}

static void test_compare_should_return_greater_when_first_byte_is_higher(void) {
    assert(slice_compare(str("b"), str("a")) > 0);
}

static void test_compare_should_return_less_when_first_byte_is_lower_unsigned(void) {
    uint8_t low[] = {0x01};
    uint8_t high[] = {0xFF};

    assert(slice_compare((slice){low, 1}, (slice){high, 1}) < 0);
}

static void test_compare_should_return_greater_when_first_byte_is_higher_unsigned(void) {
    uint8_t low[] = {0x01};
    uint8_t high[] = {0xFF};

    assert(slice_compare((slice){high, 1}, (slice){low, 1}) > 0);
}

static void test_compare_should_return_less_when_first_is_lower_after_zero_byte(void) {
    uint8_t low[] = {0x00, 0x01};
    uint8_t high[] = {0x00, 0x02};

    assert(slice_compare((slice){low, 2}, (slice){high, 2}) < 0);
}

static void test_compare_should_return_greater_when_first_is_higher_after_zero_byte(void) {
    uint8_t low[] = {0x00, 0x01};
    uint8_t high[] = {0x00, 0x02};

    assert(slice_compare((slice){high, 2}, (slice){low, 2}) > 0);
}
