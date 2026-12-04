#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
static int cmp(const void *a, const void *b) { return *(const int*)a - *(const int*)b; }
int main(int argc, char **argv) {
    printf("Hello from a Windows program! argc=%d argv0=%s\n", argc, argv[0]);
    int *v = malloc(10 * sizeof *v);
    for (int i = 0; i < 10; i++) v[i] = (i * 7919) % 101;
    qsort(v, 10, sizeof *v, cmp);
    for (int i = 0; i < 10; i++) printf("%d ", v[i]);
    double x = 2.0; printf("\nsqrt(2)=%.6f pi=%.4f e=%g\n", sqrt(x), acos(-1.0), exp(1.0));
    char buf[64]; snprintf(buf, sizeof buf, "%s-%05d-%x", "abc", 42, 255); puts(buf);
    free(v);
    return 3;
}
