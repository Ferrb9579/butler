#include <stdio.h>
#include <string.h>

#define LIMIT 16

/* A name and how often it came. */
typedef struct entry {
    const char *name;
    size_t count;
} entry;

static int add(entry *entries, size_t *used, const char *name) {
    for (size_t i = 0; i < *used; i++) {
        if (strcmp(entries[i].name, name) == 0) {
            return ++entries[i].count;
        }
    }
    if (*used >= LIMIT) return -1; // full
    entries[(*used)++] = (entry){ .name = name, .count = 1 };
    return 1;
}

int main(void) {
    entry entries[LIMIT];
    size_t used = 0;
    add(entries, &used, "one\n");
    printf("%zu %c\n", used, 'x');
    return used == 1 ? 0 : 1;
}
