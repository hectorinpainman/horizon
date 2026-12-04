#include <windows.h>
/* Level 1, KERNEL32 only. */
int main(void) {
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD n;
    const char msg[] = "Hello from a real Windows .exe running on HORIZON!\n";
    WriteFile(out, msg, sizeof msg - 1, &n, NULL);
    return 0;
}
