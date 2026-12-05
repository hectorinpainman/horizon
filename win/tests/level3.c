/* Calls a level-3 API (winmm, multimedia timers): HORIZON should stop
   with a clear message naming the function and the level it needs. */
#include <stdio.h>
#include <windows.h>
int main(void) {
    printf("asking winmm for the time\n");
    DWORD t = timeGetTime();
    printf("not reached %lu\n", t);
    return 0;
}
