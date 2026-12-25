#include "kv.h"

#include <assert.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "bytes.h"
#include "helpers.h"

enum { MANY = 2000, REWRITE_KEYS = 500, ROUNDS = 4 };

static char dir[] = "/tmp/sandrodb-kv-XXXXXX";
static char path[64];

static void test_new_database_is_empty(void);
static void test_deleting_every_key_leaves_empty_database(void);
static void test_set_then_get(void);
static void test_data_survives_reopen(void);
static void test_delete_survives_reopen(void);
static void test_many_keys_survive_reopen(void);
static void test_invalid_key_is_rejected(void);
static void test_meta_page_layout(void);
static void test_open_rejects_wrong_magic(void);
static void test_open_rejects_truncated_file(void);
static void test_open_fails_in_missing_directory(void);
static void test_failed_set_keeps_old_value(void);
static void test_set_works_after_failure_clears(void);
static void test_failed_set_is_gone_after_reopen(void);
static void test_file_stops_growing_under_rewrites(void);
static void test_reused_pages_survive_reopen(void);
static void test_free_list_survives_reopen(void);
static void test_failed_set_restores_free_list(void);

static void reset_file(void);
static void write_meta(const char *magic, uint64_t root, uint64_t flushed);
static void assert_kv_get(kv *db, const char *key, const char *val);
static int vassourate_writes(kv *db);
static void rewrite_keys(kv *db, int round);
static void assert_keys_from_round(kv *db, int round);
static off_t file_size(kv *db);
static void unvassourate_writes(kv *db, int saved_fd);

int main(void) {
    assert(mkdtemp(dir) != NULL);
    snprintf(path, sizeof path, "%s/db", dir);

    test_new_database_is_empty();
    test_deleting_every_key_leaves_empty_database();
    test_set_then_get();
    test_data_survives_reopen();
    test_delete_survives_reopen();
    test_many_keys_survive_reopen();
    test_invalid_key_is_rejected();
    test_meta_page_layout();
    test_open_rejects_wrong_magic();
    test_open_rejects_truncated_file();
    test_open_fails_in_missing_directory();
    test_failed_set_keeps_old_value();
    test_set_works_after_failure_clears();
    test_failed_set_is_gone_after_reopen();
    test_file_stops_growing_under_rewrites();
    test_reused_pages_survive_reopen();
    test_free_list_survives_reopen();
    test_failed_set_restores_free_list();

    reset_file();
    rmdir(dir);

    printf("ok\n");
    return 0;
}

static void test_new_database_is_empty(void) {
    kv db;

    reset_file();

    assert(kv_open(&db, path) == KV_OK);

    assert_tree_empty(&db.tree);

    kv_close(&db);
}

static void test_deleting_every_key_leaves_empty_database(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    assert(kv_del(&db, str("a")) == KV_OK);
    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    assert_tree_empty(&db.tree);

    kv_close(&db);
}

static void test_set_then_get(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);

    assert(kv_set(&db, str("a"), str("1")) == KV_OK);

    assert_kv_get(&db, "a", "1");

    kv_close(&db);
}

static void test_data_survives_reopen(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    assert(kv_set(&db, str("b"), str("2")) == KV_OK);
    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    assert_kv_get(&db, "a", "1");
    assert_kv_get(&db, "b", "2");

    kv_close(&db);
}

static void test_delete_survives_reopen(void) {
    kv db;
    slice found;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    assert(kv_set(&db, str("b"), str("2")) == KV_OK);
    assert(kv_del(&db, str("a")) == KV_OK);
    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    assert(kv_get(&db, str("a"), &found) == KV_NOT_FOUND);
    assert_kv_get(&db, "b", "2");

    kv_close(&db);
}

static void test_many_keys_survive_reopen(void) {
    char key[16];
    char val[16];
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);

    for (int i = 0; i < MANY; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);

        assert(kv_set(&db, str(key), str(val)) == KV_OK);
    }

    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    for (int i = 0; i < MANY; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "val%05d", i);

        assert_kv_get(&db, key, val);
    }

    kv_close(&db);
}

static void test_invalid_key_is_rejected(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);

    assert(kv_set(&db, str(""), str("1")) == KV_KEY_INVALID);
    assert(kv_del(&db, str("")) == KV_KEY_INVALID);

    kv_close(&db);
}

static void test_meta_page_layout(void) {
    uint8_t meta[KV_META_SIZE];
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);

    assert(kv_set(&db, str("a"), str("1")) == KV_OK);

    assert(pread(db.fd, meta, KV_META_SIZE, 0) == KV_META_SIZE);
    assert(memcmp(meta, "SandroDB", 8) == 0);
    assert(get_u64(meta + 8) == 2);
    assert(get_u64(meta + 16) == db.tree.root);
    assert(get_u64(meta + 24) == db.pager.flushed);
    assert(get_u64(meta + 32) == db.free.head_page);
    assert(get_u64(meta + 40) == db.free.head_seq);
    assert(get_u64(meta + 48) == db.free.tail_page);
    assert(get_u64(meta + 56) == db.free.tail_seq);

    kv_close(&db);
}

static void test_open_rejects_wrong_magic(void) {
    kv db;

    reset_file();
    write_meta("NotADB!!", 1, 2);

    assert(kv_open(&db, path) == KV_BAD_FILE);
}

static void test_open_rejects_truncated_file(void) {
    kv db;

    reset_file();
    write_meta(KV_MAGIC, 1, 100);

    assert(kv_open(&db, path) == KV_BAD_FILE);
}

static void test_open_fails_in_missing_directory(void) {
    kv db;

    assert(kv_open(&db, "/tmp/sandrodb-missing-dir/db") == KV_IO_ERROR);
}

static void test_failed_set_keeps_old_value(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    int saved_fd = vassourate_writes(&db);

    assert(kv_set(&db, str("a"), str("2")) == KV_IO_ERROR);

    assert_kv_get(&db, "a", "1");

    unvassourate_writes(&db, saved_fd);
    kv_close(&db);
}

static void test_set_works_after_failure_clears(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    int saved_fd = vassourate_writes(&db);
    assert(kv_set(&db, str("a"), str("2")) == KV_IO_ERROR);
    unvassourate_writes(&db, saved_fd);

    assert(kv_set(&db, str("a"), str("2")) == KV_OK);

    assert_kv_get(&db, "a", "2");

    kv_close(&db);
}

static void test_failed_set_is_gone_after_reopen(void) {
    kv db;
    slice found;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    assert(kv_set(&db, str("a"), str("1")) == KV_OK);
    int saved_fd = vassourate_writes(&db);
    assert(kv_set(&db, str("b"), str("2")) == KV_IO_ERROR);
    unvassourate_writes(&db, saved_fd);
    assert(kv_set(&db, str("c"), str("3")) == KV_OK);
    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    assert_kv_get(&db, "a", "1");
    assert(kv_get(&db, str("b"), &found) == KV_NOT_FOUND);
    assert_kv_get(&db, "c", "3");

    kv_close(&db);
}

static void test_file_stops_growing_under_rewrites(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    rewrite_keys(&db, 0);
    rewrite_keys(&db, 1);
    off_t size = file_size(&db);

    for (int round = 2; round < ROUNDS; round++) {
        rewrite_keys(&db, round);
    }

    assert(file_size(&db) == size);

    kv_close(&db);
}

static void test_reused_pages_survive_reopen(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);

    for (int round = 0; round < ROUNDS; round++) {
        rewrite_keys(&db, round);
    }

    kv_close(&db);

    assert(kv_open(&db, path) == KV_OK);

    assert_keys_from_round(&db, ROUNDS - 1);

    kv_close(&db);
}

static void test_free_list_survives_reopen(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    rewrite_keys(&db, 0);
    rewrite_keys(&db, 1);
    kv_close(&db);
    assert(kv_open(&db, path) == KV_OK);
    off_t size = file_size(&db);

    for (int round = 2; round < ROUNDS; round++) {
        rewrite_keys(&db, round);
    }

    assert(file_size(&db) == size);

    kv_close(&db);
}

static void test_failed_set_restores_free_list(void) {
    kv db;

    reset_file();
    assert(kv_open(&db, path) == KV_OK);
    rewrite_keys(&db, 0);
    rewrite_keys(&db, 1);
    free_list before = db.free;
    int saved_fd = vassourate_writes(&db);

    assert(kv_set(&db, str("key00000"), str("new")) == KV_IO_ERROR);

    assert(db.free.head_page == before.head_page);
    assert(db.free.head_seq == before.head_seq);
    assert(db.free.tail_page == before.tail_page);
    assert(db.free.tail_seq == before.tail_seq);

    unvassourate_writes(&db, saved_fd);

    assert(kv_set(&db, str("key00000"), str("new")) == KV_OK);

    kv_close(&db);
}

static void reset_file(void) {
    unlink(path);
}

static void write_meta(const char *magic, uint64_t root, uint64_t flushed) {
    uint8_t meta_page[BTREE_PAGE_SIZE] = {0};
    int fd = open(path, O_RDWR | O_CREAT, 0644);

    memcpy(meta_page, magic, KV_MAGIC_SIZE);
    set_u64(meta_page + 8, KV_FORMAT_VERSION);
    set_u64(meta_page + 16, root);
    set_u64(meta_page + 24, flushed);

    assert(fd >= 0);
    assert(pwrite(fd, meta_page, BTREE_PAGE_SIZE, 0) == BTREE_PAGE_SIZE);

    close(fd);
}

static void assert_kv_get(kv *db, const char *key, const char *val) {
    slice found;

    assert(kv_get(db, str(key), &found) == KV_OK);
    assert(slice_compare(found, str(val)) == 0);
}

static int vassourate_writes(kv *db) {
    int saved_fd = dup(db->fd);
    int read_only_fd = open(path, O_RDONLY);

    assert(saved_fd >= 0 && read_only_fd >= 0);
    assert(dup2(read_only_fd, db->fd) == db->fd);

    close(read_only_fd);
    return saved_fd;
}

static void unvassourate_writes(kv *db, int saved_fd) {
    assert(dup2(saved_fd, db->fd) == db->fd);
    close(saved_fd);
}

static void rewrite_keys(kv *db, int round) {
    char key[16];
    char val[16];

    for (int i = 0; i < REWRITE_KEYS; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "r%d-%05d", round, i);

        assert(kv_set(db, str(key), str(val)) == KV_OK);
    }
}

static void assert_keys_from_round(kv *db, int round) {
    char key[16];
    char val[16];

    for (int i = 0; i < REWRITE_KEYS; i++) {
        snprintf(key, sizeof key, "key%05d", i);
        snprintf(val, sizeof val, "r%d-%05d", round, i);

        assert_kv_get(db, key, val);
    }
}

static off_t file_size(kv *db) {
    struct stat st;

    assert(fstat(db->fd, &st) == 0);

    return st.st_size;
}
