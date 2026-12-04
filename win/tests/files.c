/* Level 1: files, number parsing, printf formatting, strings, sorting. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int cmp(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }

int main(void) {
    FILE *f = fopen("data.txt", "w");
    for (int i = 0; i < 5; i++) fprintf(f, "line %d: %d\n", i, i * i);
    fclose(f);
    f = fopen("data.txt", "r");
    char line[64];
    int n = 0;
    while (fgets(line, sizeof line, f)) { printf("read: %s", line); n++; }
    fseek(f, 0, SEEK_END);
    printf("size=%ld lines=%d\n", ftell(f), n);
    fclose(f);
    printf("missing file: %s\n", fopen("nope.txt", "r") ? "found" : "not found");

    char *end;
    double d = strtod("  3.25e2xyz", &end);
    printf("strtod=%g rest=%s\n", d, end);
    printf("strtol=%ld hex=%ld neg=%lld\n", strtol("1234", 0, 10), strtol("0x1F", 0, 16), strtoll("-9000000000", 0, 10));
    printf("atoi=%d atof=%.3f\n", atoi("42abc"), atof("2.5"));

    printf("[%5d][%-5d][%05d][%+d][% d]\n", 42, 42, 42, 42, 42);
    printf("[%x][%X][%#x][%o][%#o]\n", 255, 255, 255, 8, 8);
    printf("[%10.3f][%-10.2e][%g][%g][%g]\n", 3.14159, 12345.678, 0.0001, 1e20, 100.0);
    printf("[%s][%10s][%-10s][%.3s][%c][%%]\n", "abc", "right", "left", "truncate", 'Z');
    printf("[%lld][%llu][%hd][%hhu]\n", -1234567890123LL, 18446744073709551615ULL, (short)-5, (unsigned char)300);
    printf("[%e][%E][%G][%.0f][%.10f]\n", 0.0, -1.5e-10, 1e-5, 2.5, 1.0 / 3);
    printf("[%*d][%-*d][%.*f]\n", 6, 7, 6, 7, 2, 3.14159);

    char buf[64];
    strcpy(buf, "Hello");
    strcat(buf, ", world");
    printf("%s len=%zu less=%d chr=%s str=%s\n", buf, strlen(buf), strcmp("abc", "abd") < 0, strchr(buf, 'w'), strstr(buf, "lo,"));
    char t[] = "a,b;c";
    for (char *p = strtok(t, ",;"); p; p = strtok(NULL, ",;")) printf("tok %s\n", p);

    int arr[] = {5, 3, 9, 1, 7, 2, 8, 6, 4, 0, 15, 12, 11, 14, 13, 10, 19, 17, 16, 18};
    qsort(arr, 20, sizeof arr[0], cmp);
    for (int i = 0; i < 20; i++) printf("%d%c", arr[i], i == 19 ? '\n' : ' ');
    int key = 13;
    int *hit = bsearch(&key, arr, 20, sizeof arr[0], cmp);
    printf("bsearch 13 -> index %d\n", hit ? (int)(hit - arr) : -1);
    char *big = malloc(1 << 22);
    memset(big, 'x', 1 << 22);
    big = realloc(big, (1 << 22) + 10);
    printf("big ok: %c%c, %d\n", big[0], big[(1 << 22) - 1], (int)strnlen(big, 1 << 22));
    free(big);
    return 0;
}
