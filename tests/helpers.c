#include "helpers.h"

#include <string.h>

slice str(const char *s) {
    return (slice){.data = (const uint8_t *)s, .len = (uint16_t)strlen(s)};
}
