#ifndef KV_H
#define KV_H

#include <stdbool.h>
#include <stdint.h>

#include "btree.h"
#include "free_list.h"
#include "pager_file.h"
#include "pager_recycle.h"
#include "slice.h"

#define KV_MAGIC          "SandroDB"
#define KV_MAGIC_SIZE     8
#define KV_FORMAT_VERSION 2
#define KV_META_SIZE      64

typedef struct {
    int fd;
    file_pager pager;
    free_list free;
    recycle_pager recycle;
    btree tree;
    bool failed;
} kv;

enum {
    KV_OK = BTREE_OK,
    KV_NOT_FOUND = BTREE_NOT_FOUND,
    KV_KEY_INVALID = BTREE_KEY_INVALID,
    KV_VAL_INVALID = BTREE_VAL_INVALID,
    KV_IO_ERROR,
    KV_BAD_FILE,
};

int kv_open(kv *db, const char *path);
int kv_get(kv *db, slice key, slice *val);
int kv_set(kv *db, slice key, slice val);
int kv_del(kv *db, slice key);
void kv_close(kv *db);

#endif
