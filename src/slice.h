#ifndef SLICE_H
#define SLICE_H

#include <stdint.h>
#include <string.h>

typedef struct {
    const uint8_t *data;
    uint16_t len;
} slice;

static inline int slice_compare(slice a, slice b) {
    uint16_t shorter = a.len < b.len ? a.len : b.len;

    if (shorter > 0) {
        int cmp = memcmp(a.data, b.data, shorter);

        if (cmp != 0) {
            return cmp;
        }
    }

    return a.len - b.len;
}

#endif
