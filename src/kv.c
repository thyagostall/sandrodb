#include "kv.h"

#include <fcntl.h>
#include <libgen.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "bytes.h"
#include "node.h"

static int open_file_synced(const char *path);
static int read_meta(int fd, uint64_t file_size, uint64_t *root, uint64_t *flushed);
static int commit(kv *db);
static void encode_meta(const kv *db, uint8_t meta[KV_META_SIZE]);
static char *copy_string(const char *s);

int kv_open(kv *db, const char *path) {
    struct stat st;
    uint64_t root = 0;
    uint64_t flushed = 1;

    db->fd = open_file_synced(path);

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
    int status = btree_insert(&db->tree, key, val);

    if (status != BTREE_OK) {
        return status;
    }

    return commit(db);
}

int kv_del(kv *db, slice key) {
    int status = btree_delete(&db->tree, key);

    if (status != BTREE_OK) {
        return status;
    }

    return commit(db);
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

static int commit(kv *db) {
    uint8_t meta[KV_META_SIZE];

    if (file_pager_write(&db->pager) != 0) {
        return KV_IO_ERROR;
    }

    if (fsync(db->fd) != 0) {
        return KV_IO_ERROR;
    }

    encode_meta(db, meta);

    if (pwrite(db->fd, meta, KV_META_SIZE, 0) != KV_META_SIZE) {
        return KV_IO_ERROR;
    }

    if (fsync(db->fd) != 0) {
        return KV_IO_ERROR;
    }

    return KV_OK;
}

static void encode_meta(const kv *db, uint8_t meta[KV_META_SIZE]) {
    memcpy(meta, KV_MAGIC, KV_MAGIC_SIZE);
    set_u64(meta + 8, KV_FORMAT_VERSION);
    set_u64(meta + 16, db->tree.root);
    set_u64(meta + 24, db->pager.flushed);
}

static char *copy_string(const char *s) {
    char *copy = strdup(s);

    if (copy == NULL) {
        abort();
    }

    return copy;
}
