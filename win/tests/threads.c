#include <windows.h>
#include <stdio.h>
static CRITICAL_SECTION cs;
static volatile long total, atomic_total;
static HANDLE go;
static DWORD WINAPI worker(void *p) {
    int n = (int)(size_t)p;
    WaitForSingleObject(go, INFINITE);
    for (int i = 0; i < 200000; i++) {
        EnterCriticalSection(&cs); total += 1; LeaveCriticalSection(&cs);
        InterlockedIncrement(&atomic_total);
    }
    return 100 + n;
}
int main(void) {
    InitializeCriticalSection(&cs);
    go = CreateEventA(0, TRUE, FALSE, 0);
    HANDLE t[4];
    for (int i = 0; i < 4; i++) t[i] = CreateThread(0, 0, worker, (void *)(size_t)i, 0, 0);
    Sleep(5);
    SetEvent(go);
    WaitForMultipleObjects(4, t, TRUE, INFINITE);
    DWORD sum = 0, c;
    for (int i = 0; i < 4; i++) { GetExitCodeThread(t[i], &c); sum += c; CloseHandle(t[i]); }
    printf("total %ld atomic %ld codes %lu\n", total, atomic_total, sum);
    printf("timeout %lu\n", WaitForSingleObject(CreateEventA(0, 0, 0, 0), 10));
    return 0;
}
