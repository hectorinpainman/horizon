/* Shared by HORIZON's separately loaded system DLLs (fetched on demand from
   vendor/deps). Each DLL imports what it needs from kernel32, msvcrt and
   user32, which hzrt.dll provides. */
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;
typedef u64 size_t;
typedef int BOOL;
typedef void *HANDLE;
typedef void *HWND;
typedef long HRES;
#define API __declspec(dllexport)
#define IMP __declspec(dllimport)
#define NULL ((void *)0)
enum { HC_CLOCK = 7 };
static u64 hc(u64 n, u64 a, u64 b, u64 c, u64 d) {
    u64 r;
    register u64 r8 __asm__("r8") = c;
    register u64 r9 __asm__("r9") = d;
    __asm__ volatile(".byte 0x0f, 0x3f" : "=a"(r) : "a"(n), "c"(a), "d"(b), "r"(r8), "r"(r9) : "memory");
    return r;
}
/* kernel32 / msvcrt / user32 (served by hzrt.dll) */
IMP u32 GetTickCount(void);
IMP BOOL SetEvent(HANDLE);
IMP BOOL CloseHandle(HANDLE);
IMP HANDLE CreateThread(void *, size_t, u32 (*)(void *), void *, u32, u32 *);
IMP void Sleep(u32);
typedef struct { u64 x[5]; } CS; /* CRITICAL_SECTION */
IMP void InitializeCriticalSection(CS *);
IMP void EnterCriticalSection(CS *);
IMP void LeaveCriticalSection(CS *);
IMP void *malloc(size_t);
IMP void *calloc(size_t, size_t);
IMP void free(void *);
IMP void *memcpy(void *, const void *, size_t);
IMP void *memset(void *, int, size_t);
IMP double pow(double, double);
IMP BOOL PostMessageA(HWND, u32, u64, i64);
BOOL DllMainCRTStartup(HANDLE h, u32 why, void *r) { (void)h; (void)why; (void)r; return 1; }
