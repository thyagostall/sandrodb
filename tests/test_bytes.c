#include "bytes.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

static void test_get_u16_should_read_max_value(void);
static void test_get_u16_should_read_little_endian(void);
static void test_get_u64_should_read_max_value(void);
static void test_get_u64_should_read_little_endian(void);
static void test_set_u16_should_write_little_endian(void);
static void test_set_u64_should_write_little_endian(void);

int main(void) {
    test_get_u16_should_read_max_value();
    test_get_u16_should_read_little_endian();

    test_get_u64_should_read_max_value();
    test_get_u64_should_read_little_endian();

    test_set_u16_should_write_little_endian();

    test_set_u64_should_write_little_endian();

    printf("ok\n");
    return 0;
}

static void test_get_u16_should_read_max_value(void) {
    uint8_t max[2] = {0xFF, 0xFF};

    assert(get_u16(max) == UINT16_MAX);
}

static void test_get_u16_should_read_little_endian(void) {
    uint8_t buf[2] = {0x34, 0x12};

    assert(get_u16(buf) == 0x1234);
}

static void test_get_u64_should_read_max_value(void) {
    uint8_t max[8] = {0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF};

    assert(get_u64(max) == UINT64_MAX);
}

static void test_get_u64_should_read_little_endian(void) {
    uint8_t buf[8] = {0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01};

    assert(get_u64(buf) == 0x0102030405060708);
}

static void test_set_u16_should_write_little_endian(void) {
    uint8_t buf[2];

    set_u16(buf, 0x1234);

    assert(buf[0] == 0x34);
    assert(buf[1] == 0x12);
}

static void test_set_u64_should_write_little_endian(void) {
    uint8_t buf[8];

    set_u64(buf, 0x0102030405060708);

    assert(buf[0] == 0x08);
    assert(buf[1] == 0x07);
    assert(buf[2] == 0x06);
    assert(buf[3] == 0x05);
    assert(buf[4] == 0x04);
    assert(buf[5] == 0x03);
    assert(buf[6] == 0x02);
    assert(buf[7] == 0x01);
}
