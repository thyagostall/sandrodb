#include "slice.h"

#include <string.h>

int slice_compare(slice a, slice b) {
    uint16_t shorter = a.len < b.len ? a.len : b.len;

    if (shorter > 0) {
        int cmp = memcmp(a.data, b.data, shorter);

        if (cmp != 0) {
            return cmp;
        }
    }

    return a.len - b.len;
}
