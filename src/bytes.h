#ifndef BYTES_H
#define BYTES_H

#include <stdint.h>

#include "slice.h"

void set_u16(uint8_t *p, uint16_t v);
uint16_t get_u16(const uint8_t *p);
void set_u64(uint8_t *p, uint64_t v);
uint64_t get_u64(const uint8_t *p);
void set_bytes(uint8_t *p, slice s);

#endif
