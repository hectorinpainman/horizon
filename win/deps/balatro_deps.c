/* ============================================================================
 * balatro_deps.c — Complete HORIZON compatibility layer for Balatro (LÖVE / SDL2 / LuaJIT)
 *
 * Encompasses all 279 unique missing imports reported across 21 DLLs:
 *   - Core / Runtime (merge into win/runtime/hzrt.c or export via DEF):
 *       KERNEL32.dll (112), USER32.dll (56), GDI32.dll (6), ADVAPI32.dll (4),
 *       WS2_32.dll (6), VCRUNTIME140.dll (3), api-ms-win-crt-*-l1-1-0.dll (50)
 *   - On-demand vendor/deps DLLs (compile each with -DBUILD_<DLL> into web/vendor/deps/):
 *       ole32.dll (6), IMM32.dll (10), VERSION.dll (3), SETUPAPI.dll (9),
 *       SHELL32.dll (6), SHLWAPI.dll (2), dwmapi.dll (3)
 *
 * Build example (MinGW-w64 x86_64, matching win/build.sh):
 *   for dll in ole32 imm32 version setupapi shell32 shlwapi dwmapi \
 *              vcruntime140 api-ms-win-crt-string-l1-1-0 api-ms-win-crt-stdio-l1-1-0 \
 *              api-ms-win-crt-math-l1-1-0 api-ms-win-crt-environment-l1-1-0 \
 *              api-ms-win-crt-runtime-l1-1-0 api-ms-win-crt-filesystem-l1-1-0 \
 *              api-ms-win-crt-time-l1-1-0 api-ms-win-crt-locale-l1-1-0; do
 *     tag=$(echo "$dll" | tr 'a-z-' 'A-Z_')
 *     x86_64-w64-mingw32-gcc -shared -O2 -nostdlib -fno-builtin \
 *       -Iwin/deps -DBUILD_${tag} balatro_deps.c -Lwin/runtime -lhzrt \
 *       -o web/vendor/deps/${dll}.dll
 *   done
 *
 * Or compile with -DBUILD_ALL (default when no -DBUILD_* flag is passed) to inspect/link
 * every symbol in one translation unit.
 * ============================================================================ */

#include "common.h"
#include <stdarg.h>

#if !defined(BUILD_KERNEL32) && !defined(BUILD_USER32) && !defined(BUILD_GDI32) && \
    !defined(BUILD_OLE32) && !defined(BUILD_IMM32) && !defined(BUILD_VERSION) && \
    !defined(BUILD_ADVAPI32) && !defined(BUILD_SETUPAPI) && !defined(BUILD_SHELL32) && \
    !defined(BUILD_SHLWAPI) && !defined(BUILD_DWMAPI) && !defined(BUILD_WS2_32) && \
    !defined(BUILD_VCRUNTIME140) && !defined(BUILD_CRT_ALL) && \
    !defined(BUILD_API_MS_WIN_CRT_STRING_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_STDIO_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_MATH_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_ENVIRONMENT_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_RUNTIME_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_FILESYSTEM_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_TIME_L1_1_0) && \
    !defined(BUILD_API_MS_WIN_CRT_LOCALE_L1_1_0)
#define BUILD_ALL 1
#endif

/* ---- Common Win32 / CRT typedefs & helpers ---- */
typedef u16 WCHAR;
typedef u32 DWORD;
typedef u16 WORD;
typedef u8  BYTE;
typedef i64 LONGLONG;
typedef u64 ULONGLONG;
typedef u64 ULONG_PTR;
typedef i64 LONG_PTR;
typedef void *HMODULE;
typedef void *HICON;
typedef void *HCURSOR;
typedef void *HDC;
typedef void *HRGN;
typedef void *HMENU;
typedef void *HKEY;
typedef void *HDEVINFO;
typedef void *HIMC;
typedef void *HKL;
typedef void *HHOOK;
typedef void *HDROP;
typedef void *HGLOBAL;
typedef void *HWND_T;

typedef struct { int x, y; } POINT;
typedef struct { int left, top, right, bottom; } RECT;
typedef struct { DWORD dwLowDateTime, dwHighDateTime; } FILETIME;
typedef struct { WORD wYear, wMonth, wDayOfWeek, wDay, wHour, wMinute, wSecond, wMilliseconds; } SYSTEMTIME;
typedef struct { void *Next; } SLIST_ENTRY;
typedef union { ULONGLONG Alignment; struct { DWORD Depth, Sequence; }; } SLIST_HEADER;

#define INVALID_HANDLE_VALUE ((HANDLE)(LONG_PTR)-1)
#define E_NOTIMPL            ((HRES)0x80004001L)
#define E_NOINTERFACE        ((HRES)0x80004002L)
#define E_INVALIDARG         ((HRES)0x80070057L)
#define S_OK                 ((HRES)0x00000000L)
#define ERROR_CALL_NOT_IMPLEMENTED 120u
#define ERROR_FILE_NOT_FOUND       2u
#define ERROR_INVALID_PARAMETER    87u
#define ERROR_NO_MORE_ITEMS        259u

static DWORD hz_last_err = 0;
static void hz_set_err(DWORD e) { hz_last_err = e; }

static size_t hz_wlen(const WCHAR *s) { size_t n = 0; if (s) while (s[n]) n++; return n; }
static size_t hz_slen(const char *s)  { size_t n = 0; if (s) while (s[n]) n++; return n; }
static void hz_wcpy(WCHAR *d, const WCHAR *s, size_t max) {
    if (!d || !max) return;
    size_t i = 0;
    if (s) for (; s[i] && i + 1 < max; i++) d[i] = s[i];
    d[i] = 0;
}
static void hz_acpy(char *d, const char *s, size_t max) {
    if (!d || !max) return;
    size_t i = 0;
    if (s) for (; s[i] && i + 1 < max; i++) d[i] = s[i];
    d[i] = 0;
}

/* ============================================================================
 * 1. KERNEL32.dll (112 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_KERNEL32)

/* --- Pointer encoding & debugging --- */
API void *EncodePointer(void *ptr) { return (void *)((ULONG_PTR)ptr ^ 0x5A5A5A5A5A5A5A5AULL); }
API void *DecodePointer(void *ptr) { return (void *)((ULONG_PTR)ptr ^ 0x5A5A5A5A5A5A5A5AULL); }
API void  DebugBreak(void) { __asm__ volatile("int3"); }
API void  OutputDebugStringW(const WCHAR *s) { (void)s; }
API WORD  RtlCaptureStackBackTrace(DWORD skip, DWORD capture, void **bt, DWORD *hash) {
    (void)skip; (void)capture; (void)bt; if (hash) *hash = 0; return 0;
}
API void *RtlPcToFileHeader(void *pc, void **base) { (void)pc; if (base) *base = NULL; return NULL; }

/* --- SList (Interlocked singly linked lists) --- */
API void InitializeSListHead(SLIST_HEADER *h) { if (h) { h->Alignment = 0; h->Depth = 0; h->Sequence = 0; } }
API SLIST_ENTRY *InterlockedPushEntrySList(SLIST_HEADER *h, SLIST_ENTRY *e) {
    if (!h || !e) return NULL;
    SLIST_ENTRY *old = (SLIST_ENTRY *)(ULONG_PTR)(h->Alignment & ~0xFULL);
    e->Next = old;
    h->Alignment = ((ULONG_PTR)e & ~0xFULL) | ((h->Alignment + 1) & 0xFULL);
    return old;
}
API SLIST_ENTRY *InterlockedPopEntrySList(SLIST_HEADER *h) {
    if (!h) return NULL;
    SLIST_ENTRY *old = (SLIST_ENTRY *)(ULONG_PTR)(h->Alignment & ~0xFULL);
    if (!old) return NULL;
    h->Alignment = ((ULONG_PTR)old->Next & ~0xFULL) | ((h->Alignment + 1) & 0xFULL);
    return old;
}
API SLIST_ENTRY *InterlockedFlushSList(SLIST_HEADER *h) {
    if (!h) return NULL;
    SLIST_ENTRY *old = (SLIST_ENTRY *)(ULONG_PTR)(h->Alignment & ~0xFULL);
    h->Alignment = 0;
    return old;
}
API WORD QueryDepthSList(SLIST_HEADER *h) { return h ? (WORD)h->Depth : 0; }

/* --- Global memory & heap helpers --- */
typedef struct { u64 magic; size_t size; u8 data[]; } HzGlobalBlock;
#define HZ_GLOB_MAGIC 0x485A474C4F42414CULL

API HGLOBAL GlobalAlloc(u32 flags, size_t bytes) {
    HzGlobalBlock *b = (flags & 0x0040) ? calloc(1, sizeof(HzGlobalBlock) + bytes)
                                        : malloc(sizeof(HzGlobalBlock) + bytes);
    if (!b) return NULL;
    b->magic = HZ_GLOB_MAGIC;
    b->size = bytes;
    return (HGLOBAL)b->data;
}
API void *GlobalLock(HGLOBAL h) { return (void *)h; }
API BOOL  GlobalUnlock(HGLOBAL h) { (void)h; return 1; }
API HGLOBAL GlobalHandle(const void *p) { return (HGLOBAL)p; }
API HGLOBAL GlobalFree(HGLOBAL h) {
    if (!h) return NULL;
    HzGlobalBlock *b = (HzGlobalBlock *)((u8 *)h - sizeof(HzGlobalBlock));
    if (b->magic == HZ_GLOB_MAGIC) free(b);
    return NULL;
}
API BOOL HeapValidate(HANDLE h, DWORD f, const void *m) { (void)h; (void)f; (void)m; return 1; }
API size_t HeapCompact(HANDLE h, DWORD f) { (void)h; (void)f; return 0; }
API BOOL HeapWalk(HANDLE h, void *entry) { (void)h; (void)entry; return 0; }
API BOOL HeapQueryInformation(HANDLE h, int cls, void *info, size_t len, size_t *ret) {
    (void)h; (void)cls; if (info && len >= 4) *(u32 *)info = 2; if (ret) *ret = 4; return 1;
}

/* --- Math / strings / errors / version / power --- */
API int MulDiv(int n, int num, int den) {
    if (!den) return -1;
    i64 r = ((i64)n * (i64)num) / (i64)den;
    return (int)r;
}
API char *lstrcpyA(char *dst, const char *src) {
    char *r = dst;
    if (dst && src) { while ((*dst++ = *src++)); }
    return r;
}
API char *lstrcpynA(char *dst, const char *src, int max) {
    if (!dst || max <= 0) return dst;
    int i = 0;
    if (src) for (; i < max - 1 && src[i]; i++) dst[i] = src[i];
    dst[i] = 0;
    return dst;
}
API DWORD FormatMessageA(DWORD flags, const void *src, DWORD id, DWORD lang, char *buf, DWORD size, va_list *args) {
    (void)flags; (void)src; (void)id; (void)lang; (void)args;
    if (!buf || !size) return 0;
    hz_acpy(buf, "HORIZON system message", size);
    return (DWORD)hz_slen(buf);
}
API DWORD FormatMessageW(DWORD flags, const void *src, DWORD id, DWORD lang, WCHAR *buf, DWORD size, va_list *args) {
    (void)flags; (void)src; (void)id; (void)lang; (void)args;
    if (!buf || !size) return 0;
    const char *m = "HORIZON system message";
    DWORD i = 0;
    for (; m[i] && i + 1 < size; i++) buf[i] = (WCHAR)m[i];
    buf[i] = 0;
    return i;
}
API u32 SetErrorMode(u32 mode) { static u32 cur = 0; u32 prev = cur; cur = mode; return prev; }
API ULONGLONG VerSetConditionMask(ULONGLONG mask, DWORD type, BYTE cond) {
    (void)type; (void)cond; return mask;
}
API BOOL VerifyVersionInfoW(void *info, DWORD mask, ULONGLONG cond) {
    (void)info; (void)mask; (void)cond; return 1;
}
API BOOL GetVersionExW(u32 *osvi) {
    if (!osvi || osvi[0] < 20) return 0;
    osvi[1] = 10; osvi[2] = 0; osvi[3] = 19045; osvi[4] = 2; /* Windows 10 build 19045 */
    return 1;
}
API DWORD SetThreadExecutionState(DWORD flags) { (void)flags; return 0x80000000u; }
API BOOL GetSystemPowerStatus(u8 *sps) {
    if (!sps) return 0;
    memset(sps, 0, 12);
    sps[0] = 1;   /* ACLineStatus: Online */
    sps[1] = 128; /* BatteryFlag: No system battery */
    sps[2] = 255; /* BatteryLifePercent: Unknown */
    *(u32 *)(sps + 4) = 0xFFFFFFFFu;
    *(u32 *)(sps + 8) = 0xFFFFFFFFu;
    return 1;
}
API BOOL Beep(DWORD freq, DWORD dur) { (void)freq; (void)dur; return 1; }

/* --- Threads, Affinity, NUMA, Timer Queues, Processes, Modules --- */
API BOOL SetThreadPriority(HANDLE t, int prio) { (void)t; (void)prio; return 1; }
API int  GetThreadPriority(HANDLE t) { (void)t; return 0; }
API ULONG_PTR SetThreadAffinityMask(HANDLE t, ULONG_PTR mask) { (void)t; return mask ? mask : 1; }
API BOOL SetProcessAffinityMask(HANDLE p, ULONG_PTR mask) { (void)p; (void)mask; return 1; }
API BOOL GetProcessAffinityMask(HANDLE p, ULONG_PTR *pm, ULONG_PTR *sm) {
    (void)p; if (pm) *pm = 1; if (sm) *sm = 1; return 1;
}
API BOOL GetNumaHighestNodeNumber(u32 *node) { if (node) *node = 0; return 1; }
API BOOL GetLogicalProcessorInformation(void *buf, DWORD *len) {
    (void)buf; if (len) *len = 0; hz_set_err(ERROR_CALL_NOT_IMPLEMENTED); return 0;
}
API BOOL GetThreadTimes(HANDLE t, FILETIME *c, FILETIME *e, FILETIME *k, FILETIME *u) {
    (void)t;
    if (c) memset(c, 0, sizeof *c);
    if (e) memset(e, 0, sizeof *e);
    if (k) memset(k, 0, sizeof *k);
    if (u) memset(u, 0, sizeof *u);
    return 1;
}
API void FreeLibraryAndExitThread(HMODULE mod, DWORD code) { (void)mod; (void)code; for (;;) Sleep(100000); }
API BOOL GetModuleHandleExA(DWORD flags, const char *name, HMODULE *out) {
    (void)flags; (void)name; if (out) *out = NULL; return 0;
}
API HANDLE CreateTimerQueue(void) { return (HANDLE)0x71001; }
API BOOL CreateTimerQueueTimer(HANDLE *ph, HANDLE q, void *cb, void *param, DWORD due, DWORD period, u32 flags) {
    (void)q; (void)cb; (void)param; (void)due; (void)period; (void)flags;
    if (ph) *ph = (HANDLE)0x71002;
    return 1;
}
API BOOL ChangeTimerQueueTimer(HANDLE q, HANDLE t, DWORD due, DWORD period) {
    (void)q; (void)t; (void)due; (void)period; return 1;
}
API BOOL DeleteTimerQueueTimer(HANDLE q, HANDLE t, HANDLE ev) { (void)q; (void)t; (void)ev; return 1; }
API BOOL RegisterWaitForSingleObject(HANDLE *ph, HANDLE obj, void *cb, void *ctx, u32 ms, u32 flags) {
    (void)obj; (void)cb; (void)ctx; (void)ms; (void)flags;
    if (ph) *ph = (HANDLE)0x71003;
    return 1;
}
API BOOL UnregisterWait(HANDLE h) { (void)h; return 1; }
API BOOL UnregisterWaitEx(HANDLE h, HANDLE ev) { (void)h; (void)ev; return 1; }
API DWORD SignalObjectAndWait(HANDLE sig, HANDLE wait, DWORD ms, BOOL alertable) {
    (void)sig; (void)wait; (void)ms; (void)alertable; return 0;
}
API BOOL CreateProcessA(const char *app, char *cmd, void *pa, void *ta, BOOL inh, DWORD fl, void *env, const char *dir, void *si, void *pi) {
    (void)app; (void)cmd; (void)pa; (void)ta; (void)inh; (void)fl; (void)env; (void)dir; (void)si; (void)pi;
    hz_set_err(ERROR_CALL_NOT_IMPLEMENTED); return 0;
}
API BOOL CreateProcessW(const WCHAR *app, WCHAR *cmd, void *pa, void *ta, BOOL inh, DWORD fl, void *env, const WCHAR *dir, void *si, void *pi) {
    (void)app; (void)cmd; (void)pa; (void)ta; (void)inh; (void)fl; (void)env; (void)dir; (void)si; (void)pi;
    hz_set_err(ERROR_CALL_NOT_IMPLEMENTED); return 0;
}
API BOOL GetExitCodeProcess(HANDLE p, DWORD *code) { (void)p; if (code) *code = 0; return 1; }
API BOOL DuplicateHandle(HANDLE sp, HANDLE sh, HANDLE tp, HANDLE *th, DWORD acc, BOOL inh, DWORD opt) {
    (void)sp; (void)tp; (void)acc; (void)inh; (void)opt;
    if (th) *th = sh;
    return 1;
}

/* --- Files, Memory-Mapped Files, Pipes, Drives, Paths --- */
API HANDLE CreateFileW(const WCHAR *name, DWORD acc, DWORD share, void *sec, DWORD disp, DWORD flags, HANDLE tmpl) {
    (void)name; (void)acc; (void)share; (void)sec; (void)disp; (void)flags; (void)tmpl;
    hz_set_err(ERROR_FILE_NOT_FOUND);
    return INVALID_HANDLE_VALUE;
}
API BOOL SetFilePointerEx(HANDLE h, LONGLONG dist, LONGLONG *new_pos, DWORD method) {
    (void)h; (void)method; if (new_pos) *new_pos = dist; return 1;
}
API BOOL SetEndOfFile(HANDLE h) { (void)h; return 1; }
API BOOL LockFileEx(HANDLE h, DWORD f, DWORD r, DWORD lo, DWORD hi, void *ov) {
    (void)h; (void)f; (void)r; (void)lo; (void)hi; (void)ov; return 1;
}
API BOOL UnlockFileEx(HANDLE h, DWORD r, DWORD lo, DWORD hi, void *ov) {
    (void)h; (void)r; (void)lo; (void)hi; (void)ov; return 1;
}
API BOOL CancelIo(HANDLE h) { (void)h; return 1; }
API BOOL GetOverlappedResult(HANDLE h, void *ov, DWORD *bytes, BOOL wait) {
    (void)h; (void)ov; (void)wait; if (bytes) *bytes = 0; return 1;
}
API BOOL DeviceIoControl(HANDLE h, DWORD code, void *in, DWORD nin, void *out, DWORD nout, DWORD *ret, void *ov) {
    (void)h; (void)code; (void)in; (void)nin; (void)out; (void)nout; (void)ov;
    if (ret) *ret = 0;
    return 0;
}
API BOOL GetFileInformationByHandle(HANDLE h, void *info) {
    (void)h; if (info) memset(info, 0, 52); return 1;
}
API BOOL GetFileInformationByHandleEx(HANDLE h, int cls, void *info, DWORD size) {
    (void)h; (void)cls; if (info) memset(info, 0, size); return 1;
}
API BOOL CopyFileW(const WCHAR *src, const WCHAR *dst, BOOL fail_exists) {
    (void)src; (void)dst; (void)fail_exists; return 0;
}
API BOOL MoveFileExW(const WCHAR *src, const WCHAR *dst, DWORD flags) {
    (void)src; (void)dst; (void)flags; return 0;
}
API BOOL CreateHardLinkW(const WCHAR *fn, const WCHAR *ex, void *sec) {
    (void)fn; (void)ex; (void)sec; return 0;
}
API DWORD GetFullPathNameA(const char *fn, DWORD len, char *buf, char **part) {
    if (!fn) return 0;
    size_t n = hz_slen(fn);
    if (buf && len > n) { hz_acpy(buf, fn, len); if (part) *part = buf; }
    return (DWORD)n;
}
API DWORD GetFullPathNameW(const WCHAR *fn, DWORD len, WCHAR *buf, WCHAR **part) {
    if (!fn) return 0;
    size_t n = hz_wlen(fn);
    if (buf && len > n) { hz_wcpy(buf, fn, len); if (part) *part = buf; }
    return (DWORD)n;
}
API u32 GetDriveTypeA(const char *root) { (void)root; return 3; /* DRIVE_FIXED */ }
API u32 GetDriveTypeW(const WCHAR *root) { (void)root; return 3; /* DRIVE_FIXED */ }
API DWORD GetLogicalDrives(void) { return 0x4; /* C:\ */ }
API BOOL GetDiskFreeSpaceA(const char *root, DWORD *spc, DWORD *bps, DWORD *fc, DWORD *tc) {
    (void)root;
    if (spc) *spc = 8;
    if (bps) *bps = 512;
    if (fc) *fc = 1048576;
    if (tc) *tc = 2097152;
    return 1;
}
API BOOL GetDiskFreeSpaceExW(const WCHAR *dir, ULONGLONG *avail, ULONGLONG *total, ULONGLONG *free_b) {
    (void)dir;
    if (avail) *avail = 4ULL << 30;
    if (total) *total = 8ULL << 30;
    if (free_b) *free_b = 4ULL << 30;
    return 1;
}
API BOOL GetVolumeInformationA(const char *root, char *vname, DWORD vlen, DWORD *serial, DWORD *maxcomp, DWORD *flags, char *fsname, DWORD fslen) {
    (void)root;
    if (vname && vlen) hz_acpy(vname, "HORIZON", vlen);
    if (serial) *serial = 0x12345678;
    if (maxcomp) *maxcomp = 255;
    if (flags) *flags = 0;
    if (fsname && fslen) hz_acpy(fsname, "NTFS", fslen);
    return 1;
}
API BOOL AreFileApisANSI(void) { return 1; }

/* Memory-mapped file backing */
typedef struct { u64 magic; size_t size; u8 *buf; } HzFileMap;
#define HZ_MAP_MAGIC 0x485A4D415046494CULL
API HANDLE CreateFileMappingW(HANDLE file, void *sec, DWORD prot, DWORD hi, DWORD lo, const WCHAR *name) {
    (void)file; (void)sec; (void)prot; (void)name;
    size_t sz = ((size_t)hi << 32) | (size_t)lo;
    if (!sz) sz = 4096;
    HzFileMap *m = calloc(1, sizeof(HzFileMap));
    if (!m) return NULL;
    m->magic = HZ_MAP_MAGIC;
    m->size = sz;
    m->buf = calloc(1, sz);
    return (HANDLE)m;
}
API void *MapViewOfFile(HANDLE map, DWORD acc, DWORD hi, DWORD lo, size_t bytes) {
    (void)acc; (void)bytes;
    HzFileMap *m = (HzFileMap *)map;
    if (!m || m->magic != HZ_MAP_MAGIC || !m->buf) return NULL;
    size_t off = ((size_t)hi << 32) | (size_t)lo;
    return off < m->size ? (m->buf + off) : m->buf;
}
API BOOL UnmapViewOfFile(const void *addr) { (void)addr; return 1; }

API BOOL CreatePipe(HANDLE *rd, HANDLE *wr, void *sec, DWORD size) {
    (void)sec; (void)size;
    if (rd) *rd = INVALID_HANDLE_VALUE;
    if (wr) *wr = INVALID_HANDLE_VALUE;
    return 0;
}
API BOOL PeekNamedPipe(HANDLE p, void *buf, DWORD sz, DWORD *rd, DWORD *avail, DWORD *left) {
    (void)p; (void)buf; (void)sz;
    if (rd) *rd = 0;
    if (avail) *avail = 0;
    if (left) *left = 0;
    return 0;
}

/* --- Console --- */
API BOOL AttachConsole(DWORD pid) { (void)pid; return 0; }
API BOOL AllocConsole(void) { return 1; }
API BOOL SetStdHandle(DWORD std_h, HANDLE h) { (void)std_h; (void)h; return 1; }
API BOOL GetConsoleScreenBufferInfo(HANDLE h, void *info) {
    (void)h; if (info) memset(info, 0, 22); return 0;
}
API BOOL SetConsoleScreenBufferSize(HANDLE h, u32 coord) { (void)h; (void)coord; return 1; }
API BOOL ReadConsoleW(HANDLE h, void *buf, DWORD n, DWORD *read, void *ctrl) {
    (void)h; (void)buf; (void)n; (void)ctrl; if (read) *read = 0; return 0;
}
API BOOL GetNumberOfConsoleInputEvents(HANDLE h, DWORD *n) { (void)h; if (n) *n = 0; return 1; }
API BOOL PeekConsoleInputA(HANDLE h, void *buf, DWORD len, DWORD *n) { (void)h; (void)buf; (void)len; if (n) *n = 0; return 1; }
API BOOL ReadConsoleInputA(HANDLE h, void *buf, DWORD len, DWORD *n) { (void)h; (void)buf; (void)len; if (n) *n = 0; return 0; }
API BOOL ReadConsoleInputW(HANDLE h, void *buf, DWORD len, DWORD *n) { (void)h; (void)buf; (void)len; if (n) *n = 0; return 0; }

/* --- Time & Timezone --- */
API void GetLocalTime(SYSTEMTIME *st) {
    if (!st) return;
    memset(st, 0, sizeof *st);
    st->wYear = 2026; st->wMonth = 1; st->wDay = 1;
}
API BOOL SetLocalTime(const SYSTEMTIME *st) { (void)st; return 1; }
API DWORD GetTimeZoneInformation(void *tzi) { if (tzi) memset(tzi, 0, 172); return 0; }
API BOOL SystemTimeToTzSpecificLocalTime(const void *tzi, const SYSTEMTIME *utc, SYSTEMTIME *loc) {
    (void)tzi; if (utc && loc) *loc = *utc; return 1;
}
API BOOL FileTimeToSystemTime(const FILETIME *ft, SYSTEMTIME *st) {
    (void)ft; GetLocalTime(st); return 1;
}
API BOOL SystemTimeToFileTime(const SYSTEMTIME *st, FILETIME *ft) {
    (void)st; if (ft) { ft->dwLowDateTime = 0; ft->dwHighDateTime = 0; } return 1;
}
API BOOL FileTimeToLocalFileTime(const FILETIME *ft, FILETIME *lft) {
    if (ft && lft) *lft = *ft; return 1;
}
API BOOL LocalFileTimeToFileTime(const FILETIME *lft, FILETIME *ft) {
    if (lft && ft) *ft = *lft; return 1;
}
API BOOL SetFileTime(HANDLE h, const FILETIME *c, const FILETIME *a, const FILETIME *w) {
    (void)h; (void)c; (void)a; (void)w; return 1;
}

/* --- Locale, NLS, Codepages --- */
API u32 GetUserDefaultLCID(void) { return 0x0409; /* en-US */ }
API BOOL IsValidLocale(u32 lcid, DWORD flags) { (void)lcid; (void)flags; return 1; }
API BOOL EnumSystemLocalesW(void *cb, DWORD flags) { (void)cb; (void)flags; return 1; }
API int GetLocaleInfoA(u32 lcid, u32 lctype, char *data, int len) {
    (void)lcid; (void)lctype;
    if (data && len > 0) hz_acpy(data, "en-US", (size_t)len);
    return 6;
}
API int GetLocaleInfoW(u32 lcid, u32 lctype, WCHAR *data, int len) {
    (void)lcid; (void)lctype;
    if (data && len > 0) { const WCHAR en[] = { 'e','n','-','U','S',0 }; hz_wcpy(data, en, (size_t)len); }
    return 6;
}
API int GetDateFormatW(u32 lcid, DWORD fl, const SYSTEMTIME *st, const WCHAR *fmt, WCHAR *buf, int len) {
    (void)lcid; (void)fl; (void)st; (void)fmt;
    if (buf && len > 0) { const WCHAR d[] = { '2','0','2','6','-','0','1','-','0','1',0 }; hz_wcpy(buf, d, (size_t)len); }
    return 11;
}
API int GetTimeFormatW(u32 lcid, DWORD fl, const SYSTEMTIME *st, const WCHAR *fmt, WCHAR *buf, int len) {
    (void)lcid; (void)fl; (void)st; (void)fmt;
    if (buf && len > 0) { const WCHAR t[] = { '0','0',':','0','0',':','0','0',0 }; hz_wcpy(buf, t, (size_t)len); }
    return 9;
}
API int CompareStringA(u32 lcid, DWORD fl, const char *s1, int n1, const char *s2, int n2) {
    (void)lcid; (void)fl;
    int i = 0;
    while ((n1 < 0 || i < n1) && (n2 < 0 || i < n2) && s1[i] && s2[i]) {
        if ((u8)s1[i] != (u8)s2[i]) return (u8)s1[i] < (u8)s2[i] ? 1 : 3;
        i++;
    }
    return 2; /* CSTR_EQUAL */
}
API int CompareStringW(u32 lcid, DWORD fl, const WCHAR *s1, int n1, const WCHAR *s2, int n2) {
    (void)lcid; (void)fl;
    int i = 0;
    while ((n1 < 0 || i < n1) && (n2 < 0 || i < n2) && s1[i] && s2[i]) {
        if (s1[i] != s2[i]) return s1[i] < s2[i] ? 1 : 3;
        i++;
    }
    return 2;
}
API int LCMapStringW(u32 lcid, DWORD fl, const WCHAR *src, int nsrc, WCHAR *dst, int ndst) {
    (void)lcid; (void)fl;
    int len = nsrc < 0 ? (int)hz_wlen(src) + 1 : nsrc;
    if (!dst || !ndst) return len;
    int m = len < ndst ? len : ndst;
    for (int i = 0; i < m; i++) dst[i] = src[i];
    return m;
}
API BOOL GetStringTypeW(DWORD info_type, const WCHAR *src, int nsrc, WORD *char_type) {
    (void)info_type;
    if (!src || !char_type) return 0;
    int len = nsrc < 0 ? (int)hz_wlen(src) + 1 : nsrc;
    for (int i = 0; i < len; i++) {
        WCHAR c = src[i];
        WORD t = 0;
        if (c >= '0' && c <= '9') t |= 0x0004;
        else if (c >= 'A' && c <= 'Z') t |= 0x0101;
        else if (c >= 'a' && c <= 'z') t |= 0x0102;
        else if (c == ' ' || c == '\t' || c == '\n' || c == '\r') t |= 0x0008;
        char_type[i] = t;
    }
    return 1;
}
API BOOL GetCPInfo(u32 cp, void *info) {
    (void)cp;
    if (!info) return 0;
    memset(info, 0, 20);
    *(u32 *)info = 1; /* MaxCharSize = 1 */
    return 1;
}
#endif /* KERNEL32 */

/* ============================================================================
 * 2. USER32.dll (56 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_USER32)

API BOOL PostThreadMessageA(DWORD tid, u32 msg, u64 wp, i64 lp) { (void)tid; (void)msg; (void)wp; (void)lp; return 1; }
API BOOL PostThreadMessageW(DWORD tid, u32 msg, u64 wp, i64 lp) { (void)tid; (void)msg; (void)wp; (void)lp; return 1; }
API int  wsprintfA(char *buf, const char *fmt, ...) {
    if (!buf || !fmt) return 0;
    hz_acpy(buf, fmt, 256);
    return (int)hz_slen(buf);
}
API BOOL SystemParametersInfoW(u32 action, u32 param, void *pv, u32 winini) {
    (void)action; (void)param; (void)winini;
    if (pv && action == 0x0030 /* SPI_GETWORKAREA */) {
        RECT *r = (RECT *)pv;
        r->left = 0; r->top = 0; r->right = 1280; r->bottom = 720;
    }
    return 1;
}
API LONG_PTR ChangeDisplaySettingsExW(const WCHAR *dev, void *dm, HWND hwnd, DWORD fl, void *lp) {
    (void)dev; (void)dm; (void)hwnd; (void)fl; (void)lp; return 0; /* DISP_CHANGE_SUCCESSFUL */
}
API BOOL EnumDisplaySettingsW(const WCHAR *dev, DWORD mode, u8 *dm) {
    (void)dev;
    if (!dm || mode != (DWORD)-1 /* ENUM_CURRENT_SETTINGS */ && mode > 0) return 0;
    *(u32 *)(dm + 72) = 0x001C0000; /* DM_BITSPERPEL | DM_PELSWIDTH | DM_PELSHEIGHT */
    *(u32 *)(dm + 168) = 32;        /* dmBitsPerPel */
    *(u32 *)(dm + 172) = 1280;      /* dmPelsWidth */
    *(u32 *)(dm + 176) = 720;       /* dmPelsHeight */
    *(u32 *)(dm + 184) = 60;        /* dmDisplayFrequency */
    return 1;
}
API BOOL EnumDisplayDevicesW(const WCHAR *dev, DWORD num, u8 *dd, DWORD flags) {
    (void)flags;
    if (dev || num > 0 || !dd) return 0;
    *(u32 *)(dd + 164) = 5; /* DISPLAY_DEVICE_ACTIVE | DISPLAY_DEVICE_PRIMARY_DEVICE */
    return 1;
}
API HANDLE MonitorFromPoint(POINT pt, DWORD flags) { (void)pt; (void)flags; return (HANDLE)0x72001; }
API HANDLE MonitorFromRect(const RECT *rc, DWORD flags) { (void)rc; (void)flags; return (HANDLE)0x72001; }
API HANDLE MonitorFromWindow(HWND hwnd, DWORD flags) { (void)hwnd; (void)flags; return (HANDLE)0x72001; }
API BOOL GetMonitorInfoW(HANDLE mon, u8 *mi) {
    (void)mon;
    if (!mi) return 0;
    RECT *rcMon  = (RECT *)(mi + 4);
    RECT *rcWork = (RECT *)(mi + 20);
    rcMon->left = 0; rcMon->top = 0; rcMon->right = 1280; rcMon->bottom = 720;
    *rcWork = *rcMon;
    *(u32 *)(mi + 36) = 1; /* MONITORINFOF_PRIMARY */
    return 1;
}
API BOOL EnumDisplayMonitors(HDC hdc, const RECT *clip, BOOL (*cb)(HANDLE, HDC, RECT *, i64), i64 data) {
    (void)clip;
    if (!cb) return 0;
    RECT r = { 0, 0, 1280, 720 };
    return cb((HANDLE)0x72001, hdc, &r, data);
}
API HANDLE CopyImage(HANDLE h, u32 type, int cx, int cy, u32 flags) { (void)type; (void)cx; (void)cy; (void)flags; return h; }
API HICON CreateIconIndirect(void *info) { (void)info; return (HICON)0x72010; }
API HICON CreateIconFromResource(BYTE *bits, DWORD size, BOOL icon, DWORD ver) {
    (void)bits; (void)size; (void)icon; (void)ver; return (HICON)0x72011;
}
API BOOL DestroyIcon(HICON icon) { (void)icon; return 1; }
API BOOL RegisterRawInputDevices(const void *devs, u32 num, u32 size) { (void)devs; (void)num; (void)size; return 1; }
API u32 GetRawInputDeviceInfoA(HANDLE dev, u32 cmd, void *data, u32 *size) {
    (void)dev; (void)cmd; (void)data; if (size) *size = 0; return 0;
}
API u32 GetRawInputDeviceList(void *list, u32 *num, u32 size) { (void)list; (void)size; if (num) *num = 0; return 0; }
API u32 GetRawInputData(HANDLE raw, u32 cmd, void *data, u32 *size, u32 hdr_sz) {
    (void)raw; (void)cmd; (void)data; (void)hdr_sz; if (size) *size = 0; return 0;
}
API int  SetWindowRgn(HWND hwnd, HRGN rgn, BOOL redraw) { (void)hwnd; (void)rgn; (void)redraw; return 1; }
API BOOL AttachThreadInput(DWORD id_attach, DWORD id_to, BOOL attach) { (void)id_attach; (void)id_to; (void)attach; return 1; }
API BOOL SetLayeredWindowAttributes(HWND hwnd, u32 key, BYTE alpha, DWORD flags) { (void)hwnd; (void)key; (void)alpha; (void)flags; return 1; }
API BOOL FlashWindowEx(void *info) { (void)info; return 1; }
API BOOL SetPropW(HWND hwnd, const WCHAR *str, HANDLE data) { (void)hwnd; (void)str; (void)data; return 1; }
API HANDLE GetPropW(HWND hwnd, const WCHAR *str) { (void)hwnd; (void)str; return NULL; }
API HANDLE RemovePropW(HWND hwnd, const WCHAR *str) { (void)hwnd; (void)str; return NULL; }
API int  GetWindowTextLengthW(HWND hwnd) { (void)hwnd; return 0; }
API BOOL IntersectRect(RECT *dst, const RECT *a, const RECT *b) {
    if (!dst || !a || !b) return 0;
    dst->left   = a->left   > b->left   ? a->left   : b->left;
    dst->top    = a->top    > b->top    ? a->top    : b->top;
    dst->right  = a->right  < b->right  ? a->right  : b->right;
    dst->bottom = a->bottom < b->bottom ? a->bottom : b->bottom;
    if (dst->left >= dst->right || dst->top >= dst->bottom) { memset(dst, 0, sizeof *dst); return 0; }
    return 1;
}
API BOOL PtInRect(const RECT *r, POINT pt) {
    return r && pt.x >= r->left && pt.x < r->right && pt.y >= r->top && pt.y < r->bottom;
}
API DWORD GetWindowThreadProcessId(HWND hwnd, DWORD *pid) { (void)hwnd; if (pid) *pid = 1000; return 1001; }
API HHOOK SetWindowsHookExW(int id, void *fn, HMODULE mod, DWORD tid) { (void)id; (void)fn; (void)mod; (void)tid; return NULL; }
API BOOL  UnhookWindowsHookEx(HHOOK h) { (void)h; return 1; }
API i64   CallNextHookEx(HHOOK h, int code, u64 wp, i64 lp) { (void)h; (void)code; (void)wp; (void)lp; return 0; }
API BOOL  EndDialog(HWND dlg, i64 res) { (void)dlg; (void)res; return 1; }
API i64   DialogBoxIndirectParamW(HMODULE inst, const void *tmpl, HWND parent, void *proc, i64 init) {
    (void)inst; (void)tmpl; (void)parent; (void)proc; (void)init; return -1;
}
API u32 MapVirtualKeyW(u32 code, u32 type) { (void)type; return code; }
API int ToUnicode(u32 vk, u32 scan, const BYTE *ks, WCHAR *buf, int len, u32 flags) {
    (void)scan; (void)ks; (void)flags;
    if (!buf || len <= 0) return 0;
    if (vk >= 0x20 && vk <= 0x7E) { buf[0] = (WCHAR)vk; return 1; }
    return 0;
}
API BOOL GetKeyboardState(BYTE *ks) { if (ks) memset(ks, 0, 256); return 1; }
API HKL  GetKeyboardLayout(DWORD tid) { (void)tid; return (HKL)0x04090409; }
API BOOL ClipCursor(const RECT *rc) { (void)rc; return 1; }
API BOOL GetClipCursor(RECT *rc) { if (rc) { rc->left = 0; rc->top = 0; rc->right = 1280; rc->bottom = 720; } return 1; }
API BOOL GetUpdateRect(HWND hwnd, RECT *rc, BOOL erase) { (void)hwnd; (void)erase; if (rc) memset(rc, 0, sizeof *rc); return 0; }
API HMENU GetMenu(HWND hwnd) { (void)hwnd; return NULL; }
API HANDLE RegisterDeviceNotificationW(HANDLE recip, void *filter, DWORD flags) { (void)recip; (void)filter; (void)flags; return (HANDLE)0x72020; }
API BOOL UnregisterDeviceNotification(HANDLE h) { (void)h; return 1; }
API BOOL OpenClipboard(HWND hwnd) { (void)hwnd; return 1; }
API BOOL CloseClipboard(void) { return 1; }
API DWORD GetClipboardSequenceNumber(void) { return 1; }
API HANDLE SetClipboardData(u32 fmt, HANDLE mem) { (void)fmt; return mem; }
API HANDLE GetClipboardData(u32 fmt) { (void)fmt; return NULL; }
API BOOL EmptyClipboard(void) { return 1; }
API BOOL IsClipboardFormatAvailable(u32 fmt) { (void)fmt; return 0; }
API BOOL TrackMouseEvent(void *tme) { (void)tme; return 1; }
API BOOL GetClassInfoExW(HMODULE inst, const WCHAR *cls, void *wcx) { (void)inst; (void)cls; (void)wcx; return 0; }
API i64  GetMessageExtraInfo(void) { return 0; }
#endif /* USER32 */

/* ============================================================================
 * 3. GDI32.dll (6 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_GDI32)

API int  CombineRgn(HRGN dst, HRGN a, HRGN b, int mode) { (void)dst; (void)a; (void)b; (void)mode; return 1; /* NULLREGION */ }
API BOOL GetICMProfileW(HDC hdc, DWORD *size, WCHAR *filename) {
    (void)hdc; if (size) *size = 0; if (filename) filename[0] = 0; return 0;
}
API BOOL GetDeviceGammaRamp(HDC hdc, void *ramp) {
    (void)hdc;
    if (!ramp) return 0;
    WORD *r = (WORD *)ramp;
    for (int i = 0; i < 256; i++) { WORD v = (WORD)(i * 257); r[i] = r[256 + i] = r[512 + i] = v; }
    return 1;
}
API BOOL SetDeviceGammaRamp(HDC hdc, void *ramp) { (void)hdc; (void)ramp; return 1; }
API int  GetDIBits(HDC hdc, HANDLE bmp, u32 start, u32 lines, void *bits, void *bmi, u32 usage) {
    (void)hdc; (void)bmp; (void)start; (void)lines; (void)bits; (void)bmi; (void)usage; return 0;
}
API HDC  CreateDCW(const WCHAR *drv, const WCHAR *dev, const WCHAR *port, const void *pdm) {
    (void)drv; (void)dev; (void)port; (void)pdm; return (HDC)0x73001;
}
#endif /* GDI32 */

/* ============================================================================
 * 4. ole32.dll (6 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_OLE32)

API HRES CoInitializeEx(void *res, DWORD coinit) { (void)res; (void)coinit; return S_OK; }
API void CoUninitialize(void) {}
API void CoTaskMemFree(void *pv) { free(pv); }
API HRES PropVariantClear(void *pvar) { if (pvar) memset(pvar, 0, 24); return S_OK; }
API HRES CLSIDFromString(const WCHAR *str, void *clsid) {
    (void)str; if (clsid) memset(clsid, 0, 16); return S_OK;
}
API HRES CoCreateInstance(const void *rclsid, void *outer, DWORD ctx, const void *riid, void **ppv) {
    (void)rclsid; (void)outer; (void)ctx; (void)riid;
    if (ppv) *ppv = NULL;
    return E_NOINTERFACE;
}
#endif /* ole32 */

/* ============================================================================
 * 5. IMM32.dll (10 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_IMM32)

API HIMC ImmGetContext(HWND hwnd) { (void)hwnd; return NULL; }
API BOOL ImmReleaseContext(HWND hwnd, HIMC imc) { (void)hwnd; (void)imc; return 1; }
API HIMC ImmAssociateContext(HWND hwnd, HIMC imc) { (void)hwnd; (void)imc; return NULL; }
API LONG_PTR ImmGetCompositionStringW(HIMC imc, DWORD idx, void *buf, DWORD len) {
    (void)imc; (void)idx; (void)buf; (void)len; return 0;
}
API BOOL ImmSetCompositionStringW(HIMC imc, DWORD idx, void *comp, DWORD clen, void *read, DWORD rlen) {
    (void)imc; (void)idx; (void)comp; (void)clen; (void)read; (void)rlen; return 0;
}
API DWORD ImmGetCandidateListW(HIMC imc, DWORD idx, void *list, DWORD len) {
    (void)imc; (void)idx; (void)list; (void)len; return 0;
}
API BOOL ImmNotifyIME(HIMC imc, DWORD action, DWORD index, DWORD val) {
    (void)imc; (void)action; (void)index; (void)val; return 1;
}
API BOOL ImmSetCompositionWindow(HIMC imc, void *form) { (void)imc; (void)form; return 1; }
API BOOL ImmSetCandidateWindow(HIMC imc, void *cand) { (void)imc; (void)cand; return 1; }
API u32  ImmGetIMEFileNameA(HKL hkl, char *buf, u32 len) {
    (void)hkl; if (buf && len) buf[0] = 0; return 0;
}
#endif /* IMM32 */

/* ============================================================================
 * 6. VERSION.dll (3 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_VERSION)

API DWORD GetFileVersionInfoSizeA(const char *fn, DWORD *handle) {
    (void)fn; if (handle) *handle = 0; return 0;
}
API BOOL GetFileVersionInfoA(const char *fn, DWORD handle, DWORD len, void *data) {
    (void)fn; (void)handle; (void)len; (void)data; return 0;
}
API BOOL VerQueryValueA(const void *block, const char *sub, void **buf, u32 *len) {
    (void)block; (void)sub; if (buf) *buf = NULL; if (len) *len = 0; return 0;
}
#endif /* VERSION */

/* ============================================================================
 * 7. ADVAPI32.dll (4 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_ADVAPI32)

API LONG_PTR RegOpenKeyExW(HKEY hkey, const WCHAR *sub, DWORD opt, u32 sam, HKEY *res) {
    (void)hkey; (void)sub; (void)opt; (void)sam;
    if (res) *res = NULL;
    return ERROR_FILE_NOT_FOUND;
}
API LONG_PTR RegCloseKey(HKEY hkey) { (void)hkey; return 0; }
API LONG_PTR RegQueryValueExW(HKEY hkey, const WCHAR *name, DWORD *res, DWORD *type, BYTE *data, DWORD *cb) {
    (void)hkey; (void)name; (void)res; (void)type; (void)data; (void)cb;
    return ERROR_FILE_NOT_FOUND;
}
API BOOL OpenProcessToken(HANDLE proc, DWORD acc, HANDLE *tok) {
    (void)proc; (void)acc; if (tok) *tok = (HANDLE)0x74001; return 1;
}
#endif /* ADVAPI32 */

/* ============================================================================
 * 8. SETUPAPI.dll (9 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_SETUPAPI)

API HDEVINFO SetupDiGetClassDevsA(const void *guid, const char *enumerator, HWND parent, DWORD flags) {
    (void)guid; (void)enumerator; (void)parent; (void)flags;
    return (HDEVINFO)0x75001;
}
API BOOL SetupDiEnumDeviceInfo(HDEVINFO set, DWORD idx, void *data) {
    (void)set; (void)idx; (void)data;
    hz_set_err(ERROR_NO_MORE_ITEMS);
    return 0;
}
API BOOL SetupDiEnumDeviceInterfaces(HDEVINFO set, void *info, const void *guid, DWORD idx, void *ifdata) {
    (void)set; (void)info; (void)guid; (void)idx; (void)ifdata;
    hz_set_err(ERROR_NO_MORE_ITEMS);
    return 0;
}
API BOOL SetupDiGetDeviceInterfaceDetailA(HDEVINFO set, void *ifdata, void *detail, DWORD det_sz, DWORD *req_sz, void *devinfo) {
    (void)set; (void)ifdata; (void)detail; (void)det_sz; (void)devinfo;
    if (req_sz) *req_sz = 0;
    return 0;
}
API BOOL SetupDiGetDeviceRegistryPropertyA(HDEVINFO set, void *data, DWORD prop, DWORD *reg_type, BYTE *buf, DWORD sz, DWORD *req) {
    (void)set; (void)data; (void)prop; (void)reg_type; (void)buf; (void)sz;
    if (req) *req = 0;
    return 0;
}
API BOOL SetupDiDestroyDeviceInfoList(HDEVINFO set) { (void)set; return 1; }
API DWORD CM_Locate_DevNodeA(DWORD *dn, char *id, u32 flags) { (void)id; (void)flags; if (dn) *dn = 0; return 0x0D; /* CR_NO_SUCH_DEVNODE */ }
API DWORD CM_Get_Parent(DWORD *parent, DWORD dn, u32 flags) { (void)dn; (void)flags; if (parent) *parent = 0; return 0x0D; }
API DWORD CM_Get_Device_IDA(DWORD dn, char *buf, u32 len, u32 flags) { (void)dn; (void)flags; if (buf && len) buf[0] = 0; return 0x0D; }
#endif /* SETUPAPI */

/* ============================================================================
 * 9. SHELL32.dll (6 unique exports) & 10. SHLWAPI.dll (2 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_SHELL32)

API u32  ExtractIconExW(const WCHAR *file, int idx, HICON *large, HICON *small, u32 n) {
    (void)file; (void)idx; (void)large; (void)small; (void)n; return 0;
}
API void DragAcceptFiles(HWND hwnd, BOOL accept) { (void)hwnd; (void)accept; }
API void DragFinish(HDROP drop) { (void)drop; }
API u32  DragQueryFileW(HDROP drop, u32 idx, WCHAR *buf, u32 len) {
    (void)drop; (void)idx; if (buf && len) buf[0] = 0; return 0;
}
API HINSTANCE ShellExecuteW(HWND hwnd, const WCHAR *op, const WCHAR *file, const WCHAR *params, const WCHAR *dir, int show) {
    (void)hwnd; (void)op; (void)file; (void)params; (void)dir; (void)show;
    return (HINSTANCE)33; /* > 32 indicates success */
}
API WCHAR **CommandLineToArgvW(const WCHAR *cmd, int *argc) {
    static WCHAR prog[] = { 'b','a','l','a','t','r','o','.','e','x','e',0 };
    (void)cmd;
    WCHAR **argv = calloc(2, sizeof(WCHAR *));
    if (argv) argv[0] = prog;
    if (argc) *argc = 1;
    return argv;
}
#endif /* SHELL32 */

#if defined(BUILD_ALL) || defined(BUILD_SHLWAPI)

API BOOL PathIsRelativeW(const WCHAR *path) {
    if (!path || !path[0]) return 1;
    if (path[0] == '\\' || path[0] == '/') return 0;
    if (path[1] == ':') return 0;
    return 1;
}
API BOOL PathIsUNCW(const WCHAR *path) {
    return path && ((path[0] == '\\' && path[1] == '\\') || (path[0] == '/' && path[1] == '/'));
}
#endif /* SHLWAPI */

/* ============================================================================
 * 11. dwmapi.dll (3 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_DWMAPI)

API HRES DwmIsCompositionEnabled(BOOL *enabled) { if (enabled) *enabled = 1; return S_OK; }
API HRES DwmFlush(void) { return S_OK; }
API HRES DwmGetCompositionTimingInfo(HWND hwnd, void *info) {
    (void)hwnd;
    if (!info) return E_INVALIDARG;
    u32 cb = *(u32 *)info;
    if (cb > 4) memset((u8 *)info + 4, 0, cb - 4);
    return S_OK;
}
#endif /* dwmapi */

/* ============================================================================
 * 12. WS2_32.dll (6 unique exports — Winsock2 for LuaSocket / ENet)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_WS2_32)

#define WSAEOPNOTSUPP 10045
#define WSAHOST_NOT_FOUND 11001

API int getaddrinfo(const char *node, const char *srv, const void *hints, void **res) {
    (void)node; (void)srv; (void)hints;
    if (res) *res = NULL;
    return WSAHOST_NOT_FOUND;
}
API void freeaddrinfo(void *ai) { free(ai); }
API int getnameinfo(const void *sa, int salen, char *host, DWORD hlen, char *serv, DWORD slen, int flags) {
    (void)sa; (void)salen; (void)flags;
    if (host && hlen) hz_acpy(host, "127.0.0.1", hlen);
    if (serv && slen) hz_acpy(serv, "0", slen);
    return 0;
}
API int inet_pton(int af, const char *src, void *dst) {
    if (!src || !dst) return 0;
    if (af == 2 /* AF_INET */) {
        u8 *out = (u8 *)dst;
        for (int i = 0; i < 4; i++) {
            u32 v = 0;
            if (*src < '0' || *src > '9') return 0;
            while (*src >= '0' && *src <= '9') { v = v * 10 + (u32)(*src++ - '0'); if (v > 255) return 0; }
            out[i] = (u8)v;
            if (i < 3) { if (*src != '.') return 0; src++; }
        }
        return *src == 0 ? 1 : 0;
    }
    return 0;
}
API int WSASendTo(u64 s, void *bufs, DWORD cnt, DWORD *sent, DWORD fl, const void *to, int tolen, void *ov, void *cb) {
    (void)s; (void)bufs; (void)cnt; (void)fl; (void)to; (void)tolen; (void)ov; (void)cb;
    if (sent) *sent = 0;
    return -1;
}
API int WSARecvFrom(u64 s, void *bufs, DWORD cnt, DWORD *recvd, DWORD *fl, void *from, int *fromlen, void *ov, void *cb) {
    (void)s; (void)bufs; (void)cnt; (void)fl; (void)from; (void)fromlen; (void)ov; (void)cb;
    if (recvd) *recvd = 0;
    return -1;
}
#endif /* WS2_32 */

/* ============================================================================
 * 13. VCRUNTIME140.dll (3 unique exports)
 * ============================================================================ */
#if defined(BUILD_ALL) || defined(BUILD_VCRUNTIME140)

API void __std_type_info_destroy_list(void *root) { (void)root; }
API void __DestructExceptionObject(void *rec, BYTE throw_flag) { (void)rec; (void)throw_flag; }
API int  __C_specific_handler(void *rec, void *frame, void *ctx, void *disp) {
    (void)rec; (void)frame; (void)ctx; (void)disp;
    return 1; /* ExceptionContinueSearch */
}
#endif /* VCRUNTIME140 */

/* ============================================================================
 * 14. Universal C Runtime API sets (api-ms-win-crt-*-l1-1-0.dll — 50 unique exports)
 * ============================================================================ */

/* --- api-ms-win-crt-string-l1-1-0.dll (3) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_STRING_L1_1_0)
API char *_strdup(const char *s) {
    if (!s) return NULL;
    size_t n = hz_slen(s) + 1;
    char *p = malloc(n);
    if (p) memcpy(p, s, n);
    return p;
}
API int _strnicmp(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        u8 ca = (u8)a[i], cb = (u8)b[i];
        if (ca >= 'A' && ca <= 'Z') ca += 32;
        if (cb >= 'A' && cb <= 'Z') cb += 32;
        if (ca != cb || !ca) return (int)ca - (int)cb;
    }
    return 0;
}
API int wcsncmp(const WCHAR *a, const WCHAR *b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        if (a[i] != b[i] || !a[i]) return (int)a[i] - (int)b[i];
    }
    return 0;
}
#endif

/* --- api-ms-win-crt-stdio-l1-1-0.dll (24) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_STDIO_L1_1_0)
API void *_wfopen(const WCHAR *fn, const WCHAR *mode) { (void)fn; (void)mode; return NULL; }
API int   _wopen(const WCHAR *fn, int oflag, ...) { (void)fn; (void)oflag; return -1; }
API int   _open(const char *fn, int oflag, ...) { (void)fn; (void)oflag; return -1; }
API int   _read(int fd, void *buf, u32 cnt) { (void)fd; (void)buf; (void)cnt; return -1; }
API long  _lseek(int fd, long off, int orig) { (void)fd; (void)off; (void)orig; return -1L; }
API int   _close(int fd) { (void)fd; return -1; }
API void *_popen(const char *cmd, const char *mode) { (void)cmd; (void)mode; return NULL; }
API int   _pclose(void *stream) { (void)stream; return -1; }
API void *tmpfile(void) { return NULL; }
API char *tmpnam(char *s) { if (s) hz_acpy(s, "\\tmp0000", 16); return s; }

API int __stdio_common_vsscanf(u64 opt, const char *buf, size_t len, const char *fmt, void *loc, va_list ap) {
    (void)opt; (void)buf; (void)len; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vfscanf(u64 opt, void *st, const char *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return -1;
}
API int __stdio_common_vswscanf(u64 opt, const WCHAR *buf, size_t len, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)buf; (void)len; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vfwscanf(u64 opt, void *st, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return -1;
}
API int __stdio_common_vfprintf_s(u64 opt, void *st, const char *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vfprintf_p(u64 opt, void *st, const char *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vsprintf_p(u64 opt, char *buf, size_t len, const char *fmt, void *loc, va_list ap) {
    (void)opt; (void)loc; (void)ap; if (buf && len) hz_acpy(buf, fmt, len); return buf ? (int)hz_slen(buf) : 0;
}
API int __stdio_common_vswprintf(u64 opt, WCHAR *buf, size_t len, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)loc; (void)ap; if (buf && len) hz_wcpy(buf, fmt, len); return buf ? (int)hz_wlen(buf) : 0;
}
API int __stdio_common_vswprintf_s(u64 opt, WCHAR *buf, size_t len, const WCHAR *fmt, void *loc, va_list ap) {
    return __stdio_common_vswprintf(opt, buf, len, fmt, loc, ap);
}
API int __stdio_common_vswprintf_p(u64 opt, WCHAR *buf, size_t len, const WCHAR *fmt, void *loc, va_list ap) {
    return __stdio_common_vswprintf(opt, buf, len, fmt, loc, ap);
}
API int __stdio_common_vsnwprintf_s(u64 opt, WCHAR *buf, size_t len, size_t max, const WCHAR *fmt, void *loc, va_list ap) {
    (void)max; return __stdio_common_vswprintf(opt, buf, len, fmt, loc, ap);
}
API int __stdio_common_vfwprintf(u64 opt, void *st, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vfwprintf_s(u64 opt, void *st, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return 0;
}
API int __stdio_common_vfwprintf_p(u64 opt, void *st, const WCHAR *fmt, void *loc, va_list ap) {
    (void)opt; (void)st; (void)fmt; (void)loc; (void)ap; return 0;
}
#endif

/* --- api-ms-win-crt-math-l1-1-0.dll (14 — real IEEE-754 implementations) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_MATH_L1_1_0)
API float copysignf(float x, float y) {
    u32 ux, uy; memcpy(&ux, &x, 4); memcpy(&uy, &y, 4);
    ux = (ux & 0x7FFFFFFFu) | (uy & 0x80000000u);
    memcpy(&x, &ux, 4); return x;
}
API float ceilf(float x) {
    int i = (int)x;
    return (x > (float)i) ? (float)(i + 1) : (float)i;
}
API float roundf(float x) {
    return x >= 0.0f ? (float)(int)(x + 0.5f) : (float)(int)(x - 0.5f);
}
API double modf(double x, double *iptr) {
    double i = (double)(i64)x;
    if (iptr) *iptr = i;
    return x - i;
}
API float expf(float x) { return (float)pow(2.71828182845904523536, (double)x); }
API float logf(float x) {
    if (x <= 0.0f) return -1.0f / 0.0f;
    u32 u; memcpy(&u, &x, 4);
    int e = (int)((u >> 23) & 0xFF) - 127;
    u = (u & 0x007FFFFFu) | 0x3F800000u;
    float m; memcpy(&m, &u, 4);
    float y = (m - 1.0f) / (m + 1.0f), y2 = y * y;
    float ln_m = 2.0f * y * (1.0f + y2 * (1.0f/3.0f + y2 * (1.0f/5.0f + y2 * (1.0f/7.0f + y2 * (1.0f/9.0f)))));
    return ln_m + (float)e * 0.6931471805599453f;
}
API float log2f(float x)  { return logf(x) * 1.4426950408889634f; }
API float log10f(float x) { return logf(x) * 0.4342944819032518f; }
API float cbrtf(float x)  { return x < 0.0f ? -(float)pow(-(double)x, 1.0 / 3.0) : (float)pow((double)x, 1.0 / 3.0); }
API float sinhf(float x)  { float ex = expf(x); return 0.5f * (ex - 1.0f / ex); }
API float atanf(float x) {
    int neg = x < 0.0f; if (neg) x = -x;
    int inv = x > 1.0f; if (inv) x = 1.0f / x;
    float x2 = x * x;
    float r = x * (1.0f - x2 * (1.0f/3.0f - x2 * (1.0f/5.0f - x2 * (1.0f/7.0f - x2 * (1.0f/9.0f - x2 * (1.0f/11.0f))))));
    if (inv) r = 1.5707963267948966f - r;
    return neg ? -r : r;
}
API float atan2f(float y, float x) {
    if (x > 0.0f) return atanf(y / x);
    if (x < 0.0f) return atanf(y / x) + (y >= 0.0f ? 3.1415926535897932f : -3.1415926535897932f);
    return y > 0.0f ? 1.5707963267948966f : (y < 0.0f ? -1.5707963267948966f : 0.0f);
}
API float asinf(float x) {
    if (x <= -1.0f) return -1.5707963267948966f;
    if (x >=  1.0f) return  1.5707963267948966f;
    float d = 1.0f - x * x;
    float s = (float)pow((double)d, 0.5);
    return atan2f(x, s);
}
API float acosf(float x) { return 1.5707963267948966f - asinf(x); }
#endif

/* --- api-ms-win-crt-environment-l1-1-0.dll (2) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_ENVIRONMENT_L1_1_0)
API WCHAR *_wgetcwd(WCHAR *buf, int maxlen) {
    const WCHAR cwd[] = { 'C',':','\\',0 };
    if (!buf) {
        WCHAR *p = malloc(sizeof cwd);
        if (p) memcpy(p, cwd, sizeof cwd);
        return p;
    }
    hz_wcpy(buf, cwd, maxlen > 0 ? (size_t)maxlen : 0);
    return buf;
}
API WCHAR *_wgetenv(const WCHAR *name) { (void)name; return NULL; }
#endif

/* --- api-ms-win-crt-runtime-l1-1-0.dll (3) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_RUNTIME_L1_1_0)
API int _seh_filter_dll(u32 code, void *ep) { (void)code; (void)ep; return 0; }
API int system(const char *cmd) { (void)cmd; return -1; }
API char *strerror(int err) { (void)err; return "HORIZON CRT error"; }
#endif

/* --- api-ms-win-crt-filesystem-l1-1-0.dll (1) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_FILESYSTEM_L1_1_0)
API int rename(const char *oldpath, const char *newpath) { (void)oldpath; (void)newpath; return -1; }
#endif

/* --- api-ms-win-crt-time-l1-1-0.dll (5) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_TIME_L1_1_0)
typedef struct { int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday, tm_isdst; } hz_tm;
static hz_tm hz_static_tm = { 0, 0, 0, 1, 0, 126, 4, 0, 0 };
API hz_tm *_gmtime64(const i64 *t) { (void)t; return &hz_static_tm; }
API hz_tm *_localtime64(const i64 *t) { (void)t; return &hz_static_tm; }
API i64    _mktime64(hz_tm *tm) { (void)tm; return 1767225600LL; }
API double _difftime64(i64 t1, i64 t0) { return (double)(t1 - t0); }
API size_t strftime(char *s, size_t max, const char *fmt, const hz_tm *tm) {
    (void)fmt; (void)tm;
    if (!s || !max) return 0;
    hz_acpy(s, "2026-01-01", max);
    return hz_slen(s);
}
#endif

/* --- api-ms-win-crt-locale-l1-1-0.dll (1) --- */
#if defined(BUILD_ALL) || defined(BUILD_CRT_ALL) || defined(BUILD_API_MS_WIN_CRT_LOCALE_L1_1_0)
API char *setlocale(int cat, const char *loc) { (void)cat; (void)loc; return "C"; }
#endif
