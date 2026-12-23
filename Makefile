CC      = cc
CFLAGS  = -std=c11 -D_POSIX_C_SOURCE=200809L -Wall -Wextra -Wconversion -Werror -g -O1 \
          -fsanitize=address,undefined -fno-omit-frame-pointer -MMD -MP
LDFLAGS = -fsanitize=address,undefined

SRC   = $(wildcard src/*.c)
OBJ   = $(patsubst src/%.c,build/%.o,$(SRC))
TESTS = $(patsubst tests/%.c,build/%,$(wildcard tests/test_*.c))
TEST_OBJ = $(patsubst tests/%.c,build/%.o,$(filter-out tests/test_%.c,$(wildcard tests/*.c)))

.PHONY: test
test: $(TESTS)
	@for t in $(TESTS); do echo "== $$t"; ./$$t || exit 1; done

build/%.o: src/%.c | build
	$(CC) $(CFLAGS) -Isrc -c $< -o $@

build/%.o: tests/%.c | build
	$(CC) $(CFLAGS) -Isrc -c $< -o $@

build/%: tests/%.c $(OBJ) $(TEST_OBJ) | build
	$(CC) $(CFLAGS) -Isrc $(filter %.c %.o,$^) $(LDFLAGS) -o $@

build:
	mkdir -p build

COV_DIR      = build/coverage
COV_CFLAGS   = -std=c11 -D_POSIX_C_SOURCE=200809L -g -O0 --coverage
COV_OBJ      = $(patsubst src/%.c,$(COV_DIR)/%.o,$(SRC))
COV_TEST_OBJ = $(patsubst build/%,$(COV_DIR)/%,$(TEST_OBJ))
COV_TESTS    = $(patsubst build/%,$(COV_DIR)/%,$(TESTS))

.PHONY: coverage
coverage: $(COV_TESTS)
	@rm -f $(COV_DIR)/*.gcda $(COV_DIR)/*.gcov
	@for t in $(COV_TESTS); do ./$$t > /dev/null || exit 1; done
	@gcov -o $(COV_DIR) $(SRC) | grep -A1 "^File 'src"
	@mv *.gcov $(COV_DIR)/

$(COV_DIR)/%.o: src/%.c | $(COV_DIR)
	$(CC) $(COV_CFLAGS) -Isrc -c $< -o $@

$(COV_DIR)/%.o: tests/%.c | $(COV_DIR)
	$(CC) $(COV_CFLAGS) -Isrc -c $< -o $@

$(COV_DIR)/%: tests/%.c $(COV_OBJ) $(COV_TEST_OBJ) | $(COV_DIR)
	$(CC) $(COV_CFLAGS) -Isrc $(filter %.c %.o,$^) -o $@

$(COV_DIR):
	mkdir -p $(COV_DIR)

.PHONY: clean
clean:
	rm -rf build

-include $(wildcard build/*.d)
