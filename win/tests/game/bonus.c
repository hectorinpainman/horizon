#include <windows.h>
static int base;
BOOL WINAPI DllMain(HINSTANCE h, DWORD why, void *r) { (void)h; (void)r; if (why == DLL_PROCESS_ATTACH) base = 1000; return TRUE; }
__declspec(dllexport) int bonus(void) { return base + 7; }
