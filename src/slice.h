#ifndef SLICE_H
#define SLICE_H

#include <stdint.h>

typedef struct {
    const uint8_t *data;
    uint16_t len;
} slice;

int slice_compare(slice a, slice b);

#endif
