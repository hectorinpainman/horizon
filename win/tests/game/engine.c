/* A program's own DLL: exports by name and keeps state from DllMain. */
#include <windows.h>
static int ready;
BOOL WINAPI DllMain(HINSTANCE h, DWORD why, void *r) { (void)h; (void)r; if (why == DLL_PROCESS_ATTACH) ready = 42; return TRUE; }
__declspec(dllexport) int engine_ready(void) { return ready; }
__declspec(dllexport) int engine_add(int a, int b) { return a + b; }
