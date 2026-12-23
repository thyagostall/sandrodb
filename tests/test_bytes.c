#include "bytes.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>

static void test_encode_little_endian_u16(void);
static void test_decode_little_endian_u16(void);
static void test_encode_little_endian_u64(void);
static void test_decode_little_endian_u64(void);

int main(void) {
    test_encode_little_endian_u16();
    test_decode_little_endian_u16();

    test_encode_little_endian_u64();
    test_decode_little_endian_u64();

    printf("ok\n");
    return 0;
}

static void test_encode_little_endian_u16(void) {
    uint8_t buf[2];

    set_u16(buf, 0x1234);

    assert(buf[0] == 0x34);
    assert(buf[1] == 0x12);
}

static void test_decode_little_endian_u16(void) {
    uint8_t buf[2] = {0x34, 0x12};
    uint8_t max[2] = {0xFF, 0xFF};

    assert(get_u16(buf) == 0x1234);
    assert(get_u16(max) == UINT16_MAX);
}

static void test_encode_little_endian_u64(void) {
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

static void test_decode_little_endian_u64(void) {
    uint8_t buf[8] = {0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01};
    uint8_t max[8] = {0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF};

    assert(get_u64(buf) == 0x0102030405060708);
    assert(get_u64(max) == UINT64_MAX);
}
