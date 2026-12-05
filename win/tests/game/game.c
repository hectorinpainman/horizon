/* Uses engine.dll from its folder and reads data/level.txt. */
#include <stdio.h>
__declspec(dllimport) int engine_ready(void);
__declspec(dllimport) int engine_add(int, int);
int main(int argc, char **argv) {
    printf("started as %s\n", argv[0]);
    printf("engine ready %d, 2+3=%d\n", engine_ready(), engine_add(2, 3));
    FILE *f = fopen("data\\level.txt", "r");
    char line[64] = "missing";
    if (f) { fgets(line, sizeof line, f); fclose(f); }
    printf("level: %s", line);
    return 0;
}
