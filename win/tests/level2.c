/* Calls a level-2 API (a window): HORIZON should stop with a clear message. */
#include <stdio.h>
#include <windows.h>
int main(void) {
    printf("about to open a message box\n");
    fflush(stdout);
    MessageBoxA(NULL, "Hello", "HORIZON", MB_OK);
    printf("not reached\n");
    return 0;
}
