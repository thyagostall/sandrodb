#include "helpers.h"

#include <string.h>

#include "node.h"

static uint8_t zero_bytes[BTREE_MAX_VAL_SIZE];

slice str(const char *s) {
    return (slice){.data = (const uint8_t *)s, .len = (uint16_t)strlen(s)};
}

slice val_of_size(uint16_t len) {
    return (slice){.data = zero_bytes, .len = len};
}
