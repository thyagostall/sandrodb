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

.PHONY: clean
clean:
	rm -rf build

-include $(wildcard build/*.d)
