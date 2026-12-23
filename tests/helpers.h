#ifndef HELPERS_H
#define HELPERS_H

#include <stdint.h>

#include "slice.h"

slice str(const char *s);
slice val_of_size(uint16_t len);

#endif
