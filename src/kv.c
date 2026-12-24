#include "kv.h"

#include <fcntl.h>
#include <libgen.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "bytes.h"
#include "node.h"

typedef struct {
    uint64_t root;
    uint64_t flushed;
} meta;

static int open_file_synced(const char *path);
static int read_meta(int fd, uint64_t file_size, uint64_t *root, uint64_t *flushed);
static meta current_meta(const kv *db);
static int commit_or_revert(kv *db, meta before);
static void revert(kv *db, meta before);
static int commit(kv *db);
static int write_meta(int fd, meta m);
static void encode_meta(meta m, uint8_t page[KV_META_SIZE]);
static char *copy_string(const char *s);

int kv_open(kv *db, const char *path) {
    struct stat st;
    uint64_t root = 0;
    uint64_t flushed = 1;

    db->fd = open_file_synced(path);
    db->failed = false;

    if (db->fd < 0) {
        return KV_IO_ERROR;
    }

    if (fstat(db->fd, &st) != 0) {
        close(db->fd);
        return KV_IO_ERROR;
    }

    if (st.st_size > 0) {
        int status = read_meta(db->fd, (uint64_t)st.st_size, &root, &flushed);

        if (status != KV_OK) {
            close(db->fd);
            return status;
        }
    }

    if (file_pager_init(&db->pager, db->fd, flushed) != 0) {
        file_pager_destroy(&db->pager);
        close(db->fd);
        return KV_IO_ERROR;
    }

    if (st.st_size == 0) {
        btree_create(&db->tree, &db->pager.base);
    } else {
        db->tree = (btree){.pager = &db->pager.base, .root = root};
    }

    return KV_OK;
}

int kv_get(kv *db, slice key, slice *val) {
    return btree_get(&db->tree, key, val);
}

int kv_set(kv *db, slice key, slice val) {
    meta before = current_meta(db);
    int status = btree_insert(&db->tree, key, val);

    if (status != BTREE_OK) {
        return status;
    }

    return commit_or_revert(db, before);
}

int kv_del(kv *db, slice key) {
    meta before = current_meta(db);
    int status = btree_delete(&db->tree, key);

    if (status != BTREE_OK) {
        return status;
    }

    return commit_or_revert(db, before);
}

void kv_close(kv *db) {
    file_pager_destroy(&db->pager);
    close(db->fd);
}

static int open_file_synced(const char *path) {
    char *dir_path = copy_string(path);
    char *file_name = copy_string(path);
    int fd = -1;

    int dir_fd = open(dirname(dir_path), O_RDONLY | O_DIRECTORY);

    if (dir_fd >= 0) {
        fd = openat(dir_fd, basename(file_name), O_RDWR | O_CREAT, 0644);

        if (fd >= 0 && fsync(dir_fd) != 0) {
            close(fd);
            fd = -1;
        }

        close(dir_fd);
    }

    free(dir_path);
    free(file_name);
    return fd;
}

static int read_meta(int fd, uint64_t file_size, uint64_t *root, uint64_t *flushed) {
    uint8_t meta[KV_META_SIZE];
    ssize_t bytes_read = pread(fd, meta, KV_META_SIZE, 0);

    if (bytes_read < 0) {
        return KV_IO_ERROR;
    }

    if (bytes_read != KV_META_SIZE || memcmp(meta, KV_MAGIC, KV_MAGIC_SIZE) != 0
        || get_u64(meta + 8) != KV_FORMAT_VERSION) {
        return KV_BAD_FILE;
    }

    *root = get_u64(meta + 16);
    *flushed = get_u64(meta + 24);

    if (*root == 0 || *root >= *flushed || *flushed > file_size / BTREE_PAGE_SIZE) {
        return KV_BAD_FILE;
    }

    return KV_OK;
}

static meta current_meta(const kv *db) {
    return (meta){.root = db->tree.root, .flushed = db->pager.flushed};
}

static int commit_or_revert(kv *db, meta before) {
    if (db->failed) {
        if (write_meta(db->fd, before) != 0) {
            revert(db, before);
            return KV_IO_ERROR;
        }

        db->failed = false;
    }

    if (commit(db) != KV_OK) {
        revert(db, before);
        db->failed = true;
        return KV_IO_ERROR;
    }

    return KV_OK;
}

static void revert(kv *db, meta before) {
    file_pager_discard(&db->pager, before.flushed);
    db->tree.root = before.root;
}

static int commit(kv *db) {
    if (file_pager_write(&db->pager) != 0) {
        return KV_IO_ERROR;
    }

    if (fsync(db->fd) != 0) {
        return KV_IO_ERROR;
    }

    if (write_meta(db->fd, current_meta(db)) != 0) {
        return KV_IO_ERROR;
    }

    return KV_OK;
}

static int write_meta(int fd, meta m) {
    uint8_t page[KV_META_SIZE];

    encode_meta(m, page);

    if (pwrite(fd, page, KV_META_SIZE, 0) != KV_META_SIZE) {
        return -1;
    }

    return fsync(fd);
}

static void encode_meta(meta m, uint8_t page[KV_META_SIZE]) {
    memcpy(page, KV_MAGIC, KV_MAGIC_SIZE);
    set_u64(page + 8, KV_FORMAT_VERSION);
    set_u64(page + 16, m.root);
    set_u64(page + 24, m.flushed);
}

static char *copy_string(const char *s) {
    char *copy = strdup(s);

    if (copy == NULL) {
        abort();
    }

    return copy;
}
