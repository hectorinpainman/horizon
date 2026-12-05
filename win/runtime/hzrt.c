/*
 * HORIZON Windows runtime, compatibility level 1.
 *
 * A Windows x64 DLL that runs inside HORIZON next to the program and
 * provides the KERNEL32 and C runtime (UCRT / msvcrt) functions console
 * programs use. The loader points every import from kernel32.dll,
 * ucrtbase.dll, msvcrt.dll and api-ms-win-crt-*.dll at the exports here.
 * Work that needs the host (console, memory mapping, files, time,
 * printf formatting, maths) goes through hypercalls: the instruction
 * 0F 3F with the call number in RAX and arguments in RCX, RDX, R8, R9.
 *
 * Level 2 (USER32 and GDI32) is in gui.c, included at the end.
 *
 * Built with: zig cc -target x86_64-windows-gnu -shared -nostdlib (see build.sh)
 * Single-threaded: locks are no-ops.
 */
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;
typedef u64 size_t;
typedef int BOOL;
typedef void *HANDLE;
#define API __declspec(dllexport)
#define NULL ((void *)0)

/* ------------------------------------------------------------ hypercalls */
enum { HC_EXIT, HC_WRITE, HC_FORMAT, HC_VALLOC, HC_VFREE, HC_VQUERY, HC_UNIMPL, HC_CLOCK, HC_SLEEP,
       HC_FOPEN, HC_FREAD, HC_FWRITE_UNUSED, HC_FCLOSE, HC_FSEEK, HC_FSIZE, HC_CMDLINE, HC_MATH, HC_STRTOD, HC_DEBUG };

static u64 hc(u64 n, u64 a, u64 b, u64 c, u64 d) {
    u64 r;
    register u64 r8 __asm__("r8") = c;
    register u64 r9 __asm__("r9") = d;
    __asm__ volatile(".byte 0x0f, 0x3f" : "=a"(r) : "a"(n), "c"(a), "d"(b), "r"(r8), "r"(r9) : "memory");
    return r;
}

static u64 teb(void) {
    u64 t;
    __asm__ volatile("movq %%gs:0x30, %0" : "=r"(t));
    return t;
}

/* ------------------------------------------------------------ memory, strings */
API void *memcpy(void *d, const void *s, size_t n) { u8 *a = d; const u8 *b = s; while (n--) *a++ = *b++; return d; }
API void *memmove(void *d, const void *s, size_t n) {
    u8 *a = d; const u8 *b = s;
    if (a < b) while (n--) *a++ = *b++;
    else { a += n; b += n; while (n--) *--a = *--b; }
    return d;
}
API void *memset(void *d, int c, size_t n) { u8 *a = d; while (n--) *a++ = (u8)c; return d; }
API int memcmp(const void *x, const void *y, size_t n) {
    const u8 *a = x, *b = y;
    for (; n; n--, a++, b++) if (*a != *b) return *a - *b;
    return 0;
}
API void *memchr(const void *s, int c, size_t n) { const u8 *p = s; for (; n; n--, p++) if (*p == (u8)c) return (void *)p; return NULL; }
API size_t strlen(const char *s) { size_t n = 0; while (s[n]) n++; return n; }
API size_t strnlen(const char *s, size_t m) { size_t n = 0; while (n < m && s[n]) n++; return n; }
API int strcmp(const char *a, const char *b) { while (*a && *a == *b) a++, b++; return (u8)*a - (u8)*b; }
API int strncmp(const char *a, const char *b, size_t n) {
    for (; n; n--, a++, b++) { if (*a != *b) return (u8)*a - (u8)*b; if (!*a) return 0; }
    return 0;
}
API char *strcpy(char *d, const char *s) { char *r = d; while ((*d++ = *s++)) {} return r; }
API char *strncpy(char *d, const char *s, size_t n) { size_t i = 0; for (; i < n && s[i]; i++) d[i] = s[i]; for (; i < n; i++) d[i] = 0; return d; }
API char *strcat(char *d, const char *s) { strcpy(d + strlen(d), s); return d; }
API char *strncat(char *d, const char *s, size_t n) { char *e = d + strlen(d); while (n-- && *s) *e++ = *s++; *e = 0; return d; }
API char *strchr(const char *s, int c) { for (;; s++) { if (*s == (char)c) return (char *)s; if (!*s) return NULL; } }
API char *strrchr(const char *s, int c) { const char *r = NULL; for (;; s++) { if (*s == (char)c) r = s; if (!*s) return (char *)r; } }
API char *strstr(const char *h, const char *n) {
    size_t l = strlen(n);
    for (; *h; h++) if (!strncmp(h, n, l)) return (char *)h;
    return l ? NULL : (char *)h;
}
API size_t strspn(const char *s, const char *a) { size_t n = 0; while (s[n] && strchr(a, s[n])) n++; return n; }
API size_t strcspn(const char *s, const char *a) { size_t n = 0; while (s[n] && !strchr(a, s[n])) n++; return n; }
API char *strpbrk(const char *s, const char *a) { s += strcspn(s, a); return *s ? (char *)s : NULL; }
static char *tok_save;
API char *strtok(char *s, const char *d) {
    if (!s) s = tok_save;
    if (!s) return NULL;
    s += strspn(s, d);
    if (!*s) return tok_save = NULL;
    char *e = s + strcspn(s, d);
    if (*e) *e++ = 0; else e = NULL;
    tok_save = e;
    return s;
}
API size_t wcslen(const u16 *s) { size_t n = 0; while (s[n]) n++; return n; }

API int isdigit(int c) { return c >= '0' && c <= '9'; }
API int isalpha(int c) { return (c | 32) >= 'a' && (c | 32) <= 'z'; }
API int isalnum(int c) { return isdigit(c) || isalpha(c); }
API int isspace(int c) { return c == ' ' || (c >= 9 && c <= 13); }
API int isupper(int c) { return c >= 'A' && c <= 'Z'; }
API int islower(int c) { return c >= 'a' && c <= 'z'; }
API int isxdigit(int c) { return isdigit(c) || ((c | 32) >= 'a' && (c | 32) <= 'f'); }
API int isprint(int c) { return c >= 32 && c < 127; }
API int ispunct(int c) { return isprint(c) && !isalnum(c) && c != ' '; }
API int iscntrl(int c) { return (c >= 0 && c < 32) || c == 127; }
API int toupper(int c) { return islower(c) ? c - 32 : c; }
API int tolower(int c) { return isupper(c) ? c + 32 : c; }
API int _stricmp(const char *a, const char *b) { while (*a && tolower(*a) == tolower(*b)) a++, b++; return tolower((u8)*a) - tolower((u8)*b); }

/* ------------------------------------------------------------ heap */
/* Size classes of 16 << k bytes with free lists; big blocks come straight
   from VirtualAlloc. Every block has a 16-byte header holding its size. */
static void *free_list[24];
static u8 *arena, *arena_end;

static int size_class(size_t n) { int k = 0; while ((16ull << k) < n) k++; return k; }

API void *malloc(size_t n) {
    if (n == 0) n = 1;
    int k = size_class(n + 16);
    if (k >= 15) { /* 512 KB and up: straight from VirtualAlloc */
        size_t sz = (n + 16 + 4095) & ~4095ull;
        u64 *p = (u64 *)hc(HC_VALLOC, 0, sz, 0, 0);
        if (!p) return NULL;
        p[0] = n; p[1] = 99;
        return p + 2;
    }
    u64 *p = free_list[k];
    if (p) free_list[k] = *(void **)(p + 2);
    else {
        size_t sz = 16ull << k;
        if (arena + sz > arena_end) {
            size_t chunk = 1 << 20;
            arena = (u8 *)hc(HC_VALLOC, 0, chunk, 0, 0);
            if (!arena) return NULL;
            arena_end = arena + chunk;
        }
        p = (u64 *)arena;
        arena += sz;
    }
    p[0] = n; p[1] = k;
    return p + 2;
}
API void free(void *v) {
    if (!v) return;
    u64 *p = (u64 *)v - 2;
    if (p[1] < 24) { *(void **)v = free_list[p[1]]; free_list[p[1]] = p; }
}
API void *calloc(size_t a, size_t b) {
    size_t n = a * b;
    if (b && n / b != a) return NULL;
    void *p = malloc(n);
    if (p) memset(p, 0, n);
    return p;
}
API size_t _msize(void *v) { return v ? ((u64 *)v)[-2] : 0; }
API void *realloc(void *v, size_t n) {
    if (!v) return malloc(n);
    if (!n) { free(v); return NULL; }
    size_t old = _msize(v);
    void *p = malloc(n);
    if (p) { memcpy(p, v, old < n ? old : n); free(v); }
    return p;
}
API void *_aligned_malloc(size_t n, size_t align) {
    if (align < 16) align = 16;
    u8 *raw = malloc(n + align + 8);
    if (!raw) return NULL;
    u64 a = ((u64)raw + 8 + align - 1) & ~(align - 1);
    ((void **)a)[-1] = raw;
    return (void *)a;
}
API void _aligned_free(void *p) { if (p) free(((void **)p)[-1]); }

/* ------------------------------------------------------------ errors, exit */
static int errno_value;
API int *_errno(void) { return &errno_value; }
API u32 GetLastError(void) { return *(u32 *)(teb() + 0x68); }
API void SetLastError(u32 e) { *(u32 *)(teb() + 0x68) = e; }

typedef void (*vfn)(void);
static vfn atexit_fns[64];
static int atexit_count;
API int atexit(vfn f) { if (atexit_count >= 64) return -1; atexit_fns[atexit_count++] = f; return 0; }
API int _crt_atexit(vfn f) { return atexit(f); }
API vfn _onexit(vfn f) { return atexit(f) ? NULL : f; }
API int _register_onexit_function(void *table, vfn f) { (void)table; return atexit(f); }
API int _initialize_onexit_table(void *t) { (void)t; return 0; }
API int _execute_onexit_table(void *t) { (void)t; return 0; }
static void run_atexit(void) { while (atexit_count > 0) atexit_fns[--atexit_count](); }
API int fflush(void *f);
API __attribute__((noreturn)) void _exit(int code) { hc(HC_EXIT, (u32)code, 0, 0, 0); for (;;) {} }
API __attribute__((noreturn)) void _Exit(int code) { _exit(code); }
API __attribute__((noreturn)) void exit(int code) { run_atexit(); fflush(NULL); _exit(code); }
API void _cexit(void) { run_atexit(); }
API void _c_exit(void) {}
API __attribute__((noreturn)) void abort(void) {
    static const char m[] = "\nabnormal program termination\n";
    hc(HC_WRITE, 2, (u64)m, sizeof m - 1, 0);
    _exit(3);
}
API __attribute__((noreturn)) void ExitProcess(u32 code) { exit((int)code); }
API BOOL TerminateProcess(HANDLE h, u32 code) { (void)h; _exit((int)code); }
API void RaiseException(u32 code, u32 flags, u32 n, const u64 *args) {
    (void)flags; (void)n; (void)args;
    static const char m[] = "unhandled exception raised by the program\n";
    hc(HC_WRITE, 2, (u64)m, sizeof m - 1, 0);
    _exit((int)code);
}

/* ------------------------------------------------------------ startup data */
static int g_argc;
static char **g_argv;
static char *g_env[1];
static int g_fmode, g_commode;
static char *g_cmdline;
static u16 g_wcmdline[4096];

static void parse_args(void) {
    if (g_argv) return;
    g_cmdline = (char *)hc(HC_CMDLINE, 0, 0, 0, 0);
    size_t n = strlen(g_cmdline);
    char *buf = malloc(n + 1);
    g_argv = malloc(sizeof(char *) * (n / 2 + 2));
    char *s = g_cmdline, *o = buf;
    for (;;) {
        while (*s == ' ' || *s == '\t') s++;
        if (!*s) break;
        g_argv[g_argc++] = o;
        int quoted = 0;
        for (; *s && (quoted || (*s != ' ' && *s != '\t')); s++) {
            if (*s == '"') quoted = !quoted;
            else *o++ = *s;
        }
        *o++ = 0;
    }
    g_argv[g_argc] = NULL;
    for (size_t i = 0; i <= n && i < 4095; i++) g_wcmdline[i] = (u8)g_cmdline[i];
}
API int *__p___argc(void) { parse_args(); return &g_argc; }
API char ***__p___argv(void) { parse_args(); return &g_argv; }
API char ***__p__environ(void) { return (char ***)&g_env; }
API int *__p__fmode(void) { return &g_fmode; }
API int *__p__commode(void) { return &g_commode; }
API int __getmainargs(int *argc, char ***argv, char ***env, int glob, void *si) {
    (void)glob; (void)si;
    parse_args(); *argc = g_argc; *argv = g_argv; *env = g_env;
    return 0;
}
API char *GetCommandLineA(void) { parse_args(); return g_cmdline; }
API u16 *GetCommandLineW(void) { parse_args(); return g_wcmdline; }
API int _configure_narrow_argv(int mode) { (void)mode; parse_args(); return 0; }
API int _configure_wide_argv(int mode) { (void)mode; return 0; }
API int _initialize_narrow_environment(void) { return 0; }
API int _initialize_wide_environment(void) { return 0; }
API char **_get_initial_narrow_environment(void) { return g_env; }
API void _set_app_type(int t) { (void)t; }
API void __set_app_type(int t) { (void)t; }
API void *_set_invalid_parameter_handler(void *h) { (void)h; return NULL; }
API int _configthreadlocale(int f) { (void)f; return 0; }
API int _set_new_mode(int m) { (void)m; return 0; }
API void __setusermatherr(void *f) { (void)f; }
API int _seh_filter_exe(u32 code, void *info) { (void)code; (void)info; return 0; }
API int _set_fmode(int m) { g_fmode = m; return 0; }
API int _setmode(int fd, int m) { (void)fd; (void)m; return 0x4000; }
API void _register_thread_local_exe_atexit_callback(void *f) { (void)f; }
API void *signal(int s, void *h) { (void)s; (void)h; return NULL; }
API u32 _controlfp(u32 n, u32 m) { (void)n; (void)m; return 0x9001f; }
API int _controlfp_s(u32 *cur, u32 n, u32 m) { (void)n; (void)m; if (cur) *cur = 0x9001f; return 0; }
API void _fpreset(void) {}
API int __lconv_init(void) { return 0; }

typedef int (*ifn)(void);
API void _initterm(vfn *a, vfn *b) { for (; a < b; a++) if (*a) (*a)(); }
API int _initterm_e(ifn *a, ifn *b) { for (; a < b; a++) if (*a) { int r = (*a)(); if (r) return r; } return 0; }

/* ------------------------------------------------------------ stdio */
typedef struct { int fd; int eof; int err; int unget; } FILE;
static FILE std_files[3] = {{0, 0, 0, -1}, {1, 0, 0, -1}, {2, 0, 0, -1}};
API FILE *__acrt_iob_func(unsigned i) { return &std_files[i < 3 ? i : 2]; }
API FILE *__iob_func(void) { return std_files; }

API size_t fwrite(const void *p, size_t sz, size_t n, FILE *f) {
    if (!sz || !n) return 0;
    u64 r = hc(HC_WRITE, f->fd, (u64)p, sz * n, 0);
    if (r == ~0ull) { f->err = 1; return 0; }
    return n;
}
API size_t fread(void *p, size_t sz, size_t n, FILE *f) {
    if (!sz || !n) return 0;
    u8 *d = p;
    size_t want = sz * n, got = 0;
    if (f->unget >= 0) { d[got++] = (u8)f->unget; f->unget = -1; }
    if (got < want) {
        u64 r = hc(HC_FREAD, f->fd, (u64)(d + got), want - got, 0);
        if (r == ~0ull) { f->err = 1; r = 0; }
        got += r;
    }
    if (got < want) f->eof = 1;
    return got / sz;
}
API int fputc(int c, FILE *f) { u8 b = (u8)c; return fwrite(&b, 1, 1, f) ? b : -1; }
API int putc(int c, FILE *f) { return fputc(c, f); }
API int putchar(int c) { return fputc(c, &std_files[1]); }
API int fputs(const char *s, FILE *f) { size_t n = strlen(s); return fwrite(s, 1, n, f) == n || !n ? 0 : -1; }
API int puts(const char *s) { if (fputs(s, &std_files[1])) return -1; return putchar('\n') < 0 ? -1 : 0; }
API int fgetc(FILE *f) { u8 b; return fread(&b, 1, 1, f) ? b : -1; }
API int getc(FILE *f) { return fgetc(f); }
API int getchar(void) { return fgetc(&std_files[0]); }
API int ungetc(int c, FILE *f) { if (c < 0) return -1; f->unget = c & 255; f->eof = 0; return c; }
API char *fgets(char *s, int n, FILE *f) {
    int i = 0;
    while (i < n - 1) { int c = fgetc(f); if (c < 0) break; s[i++] = (char)c; if (c == '\n') break; }
    if (!i) return NULL;
    s[i] = 0;
    return s;
}
API int fflush(void *f) { (void)f; return 0; }
API int setvbuf(FILE *f, char *b, int m, size_t s) { (void)f; (void)b; (void)m; (void)s; return 0; }
API void setbuf(FILE *f, char *b) { (void)f; (void)b; }
API int feof(FILE *f) { return f->eof; }
API int ferror(FILE *f) { return f->err; }
API void clearerr(FILE *f) { f->eof = f->err = 0; }
API int _fileno(FILE *f) { return f->fd; }
API FILE *fopen(const char *name, const char *mode) {
    u64 flags = (strchr(mode, 'w') || strchr(mode, 'a')) ? 1 : 0;
    if (strchr(mode, 'a')) flags |= 2;
    u64 fd = hc(HC_FOPEN, (u64)name, flags, 0, 0);
    if (fd == ~0ull) { errno_value = 2; return NULL; }
    FILE *f = malloc(sizeof(FILE));
    f->fd = (int)fd; f->eof = f->err = 0; f->unget = -1;
    return f;
}
API int fclose(FILE *f) { if (!f || f->fd < 3) return 0; hc(HC_FCLOSE, f->fd, 0, 0, 0); free(f); return 0; }
API int fseek(FILE *f, long off, int whence) {
    u64 r = hc(HC_FSEEK, f->fd, (u64)(i64)off, whence, 0);
    f->unget = -1; f->eof = 0;
    return r == ~0ull ? -1 : 0;
}
API int _fseeki64(FILE *f, i64 off, int whence) { return fseek(f, (long)off, whence); }
API long ftell(FILE *f) { return (long)hc(HC_FSEEK, f->fd, 0, 1, 0); }
API i64 _ftelli64(FILE *f) { return (i64)hc(HC_FSEEK, f->fd, 0, 1, 0); }
API void rewind(FILE *f) { fseek(f, 0, 0); f->err = 0; }
API int remove(const char *p) { (void)p; return -1; }

/* printf family: formatting is done by the host */
typedef char *va_list;
static int vformat_to(char *buf, size_t n, const char *fmt, va_list va) { return (int)hc(HC_FORMAT, (u64)buf, n, (u64)fmt, (u64)va); }
static int vfprintf_impl(FILE *f, const char *fmt, va_list va) {
    char small[1024];
    int n = vformat_to(small, sizeof small, fmt, va);
    if (n < (int)sizeof small) return fwrite(small, 1, n, f) == (size_t)n || !n ? n : -1;
    char *big = malloc(n + 1);
    vformat_to(big, n + 1, fmt, va);
    fwrite(big, 1, n, f);
    free(big);
    return n;
}
/* UCRT entry points (the inline printf functions in UCRT headers call these) */
API int __stdio_common_vfprintf(u64 opt, FILE *f, const char *fmt, void *loc, va_list va) { (void)opt; (void)loc; return vfprintf_impl(f, fmt, va); }
API int __stdio_common_vsprintf(u64 opt, char *buf, size_t n, const char *fmt, void *loc, va_list va) {
    (void)loc;
    int r = vformat_to(buf, buf ? n : 0, fmt, va);
    if (buf && n && (size_t)r >= n && !(opt & 2)) return -1; /* legacy _snprintf behaviour unless C99 flag */
    return r;
}
API int __stdio_common_vsprintf_s(u64 opt, char *buf, size_t n, const char *fmt, void *loc, va_list va) { return __stdio_common_vsprintf(opt | 2, buf, n, fmt, loc, va); }
API int __stdio_common_vsnprintf_s(u64 opt, char *buf, size_t n, size_t m, const char *fmt, void *loc, va_list va) { (void)m; return __stdio_common_vsprintf(opt | 2, buf, n, fmt, loc, va); }
/* msvcrt-style entry points */
API int vfprintf(FILE *f, const char *fmt, va_list va) { return vfprintf_impl(f, fmt, va); }
API int vprintf(const char *fmt, va_list va) { return vfprintf_impl(&std_files[1], fmt, va); }
API int vsnprintf(char *b, size_t n, const char *fmt, va_list va) { return vformat_to(b, n, fmt, va); }
API int _vsnprintf(char *b, size_t n, const char *fmt, va_list va) { int r = vformat_to(b, n, fmt, va); return (size_t)r >= n ? -1 : r; }
API int vsprintf(char *b, const char *fmt, va_list va) { return vformat_to(b, (size_t)1 << 30, fmt, va); }
API int printf(const char *fmt, ...) { va_list va; __builtin_va_start(va, fmt); int r = vfprintf_impl(&std_files[1], fmt, va); __builtin_va_end(va); return r; }
API int fprintf(FILE *f, const char *fmt, ...) { va_list va; __builtin_va_start(va, fmt); int r = vfprintf_impl(f, fmt, va); __builtin_va_end(va); return r; }
API int sprintf(char *b, const char *fmt, ...) { va_list va; __builtin_va_start(va, fmt); int r = vformat_to(b, (size_t)1 << 30, fmt, va); __builtin_va_end(va); return r; }
API int snprintf(char *b, size_t n, const char *fmt, ...) { va_list va; __builtin_va_start(va, fmt); int r = vformat_to(b, n, fmt, va); __builtin_va_end(va); return r; }
API int _snprintf(char *b, size_t n, const char *fmt, ...) { va_list va; __builtin_va_start(va, fmt); int r = _vsnprintf(b, n, fmt, va); __builtin_va_end(va); return r; }

/* ------------------------------------------------------------ numbers */
API double strtod(const char *s, char **end) { u64 bits = hc(HC_STRTOD, (u64)s, (u64)end, 0, 0); double d; memcpy(&d, &bits, 8); return d; }
API float strtof(const char *s, char **end) { return (float)strtod(s, end); }
API double atof(const char *s) { return strtod(s, NULL); }
static u64 parse_uint(const char *s, char **end, int base, int *neg, int *any) {
    while (isspace(*s)) s++;
    *neg = 0;
    if (*s == '-' || *s == '+') *neg = *s++ == '-';
    if ((base == 0 || base == 16) && s[0] == '0' && (s[1] | 32) == 'x' && isxdigit(s[2])) { s += 2; base = 16; }
    else if (base == 0) base = s[0] == '0' ? 8 : 10;
    u64 v = 0;
    *any = 0;
    for (;; s++) {
        int d = isdigit(*s) ? *s - '0' : isalpha(*s) ? (*s | 32) - 'a' + 10 : 99;
        if (d >= base) break;
        v = v * base + d;
        *any = 1;
    }
    if (end) *end = (char *)s;
    return v;
}
API long long strtoll(const char *s, char **e, int b) { int n, a; u64 v = parse_uint(s, e, b, &n, &a); if (!a && e) *e = (char *)s; return n ? -(i64)v : (i64)v; }
API unsigned long long strtoull(const char *s, char **e, int b) { int n, a; u64 v = parse_uint(s, e, b, &n, &a); if (!a && e) *e = (char *)s; return n ? -v : v; }
API long strtol(const char *s, char **e, int b) { return (long)strtoll(s, e, b); }
API unsigned long strtoul(const char *s, char **e, int b) { return (unsigned long)strtoull(s, e, b); }
API long long _strtoi64(const char *s, char **e, int b) { return strtoll(s, e, b); }
API int atoi(const char *s) { return (int)strtol(s, NULL, 10); }
API long atol(const char *s) { return strtol(s, NULL, 10); }
API long long atoll(const char *s) { return strtoll(s, NULL, 10); }
API int abs(int x) { return x < 0 ? -x : x; }
API long labs(long x) { return x < 0 ? -x : x; }
API long long llabs(long long x) { return x < 0 ? -x : x; }
static u32 rand_state = 1;
API void srand(u32 s) { rand_state = s; }
API int rand(void) { rand_state = rand_state * 214013 + 2531011; return (rand_state >> 16) & 0x7fff; }

API void qsort(void *base, size_t n, size_t sz, int (*cmp)(const void *, const void *)) {
    /* insertion sort for small arrays, otherwise heapsort: no recursion, O(n log n) */
    u8 *a = base, tmp[256];
    u8 *t = sz <= sizeof tmp ? tmp : malloc(sz);
    #define EL(i) (a + (size_t)(i) * sz)
    #define SWAP(x, y) do { memcpy(t, x, sz); memcpy(x, y, sz); memcpy(y, t, sz); } while (0)
    if (n < 16) {
        for (size_t i = 1; i < n; i++)
            for (size_t j = i; j > 0 && cmp(EL(j - 1), EL(j)) > 0; j--) SWAP(EL(j - 1), EL(j));
    } else {
        for (size_t s = n / 2; s-- > 0;) {
            for (size_t r = s; 2 * r + 1 < n;) {
                size_t c = 2 * r + 1;
                if (c + 1 < n && cmp(EL(c), EL(c + 1)) < 0) c++;
                if (cmp(EL(r), EL(c)) >= 0) break;
                SWAP(EL(r), EL(c)); r = c;
            }
        }
        for (size_t end = n - 1; end > 0; end--) {
            SWAP(EL(0), EL(end));
            for (size_t r = 0; 2 * r + 1 < end;) {
                size_t c = 2 * r + 1;
                if (c + 1 < end && cmp(EL(c), EL(c + 1)) < 0) c++;
                if (cmp(EL(r), EL(c)) >= 0) break;
                SWAP(EL(r), EL(c)); r = c;
            }
        }
    }
    if (t != tmp) free(t);
}
API void *bsearch(const void *key, const void *base, size_t n, size_t sz, int (*cmp)(const void *, const void *)) {
    const u8 *a = base;
    while (n) {
        const u8 *m = a + (n / 2) * sz;
        int c = cmp(key, m);
        if (!c) return (void *)m;
        if (c > 0) { a = m + sz; n -= n / 2 + 1; } else n /= 2;
    }
    return NULL;
}

/* ------------------------------------------------------------ maths (host) */
static double m1(int op, double x) { u64 b, r; memcpy(&b, &x, 8); r = hc(HC_MATH, op, b, 0, 0); memcpy(&x, &r, 8); return x; }
static double m2(int op, double x, double y) { u64 b, c, r; memcpy(&b, &x, 8); memcpy(&c, &y, 8); r = hc(HC_MATH, op, b, c, 0); memcpy(&x, &r, 8); return x; }
API double sin(double x) { return m1(0, x); }
API double cos(double x) { return m1(1, x); }
API double tan(double x) { return m1(2, x); }
API double asin(double x) { return m1(3, x); }
API double acos(double x) { return m1(4, x); }
API double atan(double x) { return m1(5, x); }
API double atan2(double y, double x) { return m2(6, y, x); }
API double exp(double x) { return m1(7, x); }
API double log(double x) { return m1(8, x); }
API double log10(double x) { return m1(9, x); }
API double pow(double x, double y) { return m2(10, x, y); }
API double sqrt(double x) { return m1(11, x); }
API double sinh(double x) { return m1(12, x); }
API double cosh(double x) { return m1(13, x); }
API double tanh(double x) { return m1(14, x); }
API double fmod(double x, double y) { return m2(15, x, y); }
API double floor(double x) { return m1(16, x); }
API double ceil(double x) { return m1(17, x); }
API double round(double x) { return m1(18, x); }
API double trunc(double x) { return m1(19, x); }
API double hypot(double x, double y) { return m2(20, x, y); }
API double log2(double x) { return m1(21, x); }
API double exp2(double x) { return m1(22, x); }
API double cbrt(double x) { return m1(23, x); }
API double fabs(double x) { u64 b; memcpy(&b, &x, 8); b &= ~(1ull << 63); memcpy(&x, &b, 8); return x; }
API float sinf(float x) { return (float)sin(x); }
API float cosf(float x) { return (float)cos(x); }
API float sqrtf(float x) { return (float)sqrt(x); }
API float powf(float x, float y) { return (float)pow(x, y); }
API float floorf(float x) { return (float)floor(x); }
API float fabsf(float x) { return (float)fabs(x); }
API double ldexp(double x, int e) { return x * m2(10, 2.0, (double)e); }

/* ------------------------------------------------------------ time */
typedef i64 time_t;
API time_t _time64(time_t *t) { time_t v = 1767225600 + (time_t)(hc(HC_CLOCK, 0, 0, 0, 0) / 1000000000ull); if (t) *t = v; return v; }
API time_t time(time_t *t) { return _time64(t); }
API long clock(void) { return (long)(hc(HC_CLOCK, 0, 0, 0, 0) / 1000000ull); }
API void Sleep(u32 ms) { hc(HC_SLEEP, ms, 0, 0, 0); }
API u32 GetTickCount(void) { return (u32)(hc(HC_CLOCK, 0, 0, 0, 0) / 1000000ull); }
API u64 GetTickCount64(void) { return hc(HC_CLOCK, 0, 0, 0, 0) / 1000000ull; }
API BOOL QueryPerformanceCounter(i64 *c) { *c = (i64)(hc(HC_CLOCK, 0, 0, 0, 0) / 100); return 1; }
API BOOL QueryPerformanceFrequency(i64 *f) { *f = 10000000; return 1; }
API void GetSystemTimeAsFileTime(u64 *ft) { *ft = 134117856000000000ull + hc(HC_CLOCK, 0, 0, 0, 0) / 100; } /* 2026-01-01 */
API void GetSystemTimePreciseAsFileTime(u64 *ft) { GetSystemTimeAsFileTime(ft); }

/* ------------------------------------------------------------ KERNEL32: handles, files, console */
#define H(fd) ((HANDLE)(u64)(0x100 + (fd)))
#define FD(h) ((u64)(h) - 0x100)
API HANDLE GetStdHandle(u32 n) { return n == (u32)-10 ? H(0) : n == (u32)-11 ? H(1) : n == (u32)-12 ? H(2) : (HANDLE)-1; }
API BOOL WriteFile(HANDLE h, const void *p, u32 n, u32 *done, void *ov) {
    (void)ov;
    u64 r = hc(HC_WRITE, FD(h), (u64)p, n, 0);
    if (done) *done = r == ~0ull ? 0 : (u32)r;
    return r != ~0ull;
}
API BOOL WriteConsoleA(HANDLE h, const void *p, u32 n, u32 *done, void *r) { return WriteFile(h, p, n, done, r); }
API BOOL WriteConsoleW(HANDLE h, const u16 *p, u32 n, u32 *done, void *r) {
    (void)r;
    char buf[512];
    u32 i = 0, total = 0;
    while (i < n) {
        u32 k = 0;
        for (; i < n && k < sizeof buf - 4; i++) {
            u32 c = p[i];
            if (c < 0x80) buf[k++] = (char)c;
            else if (c < 0x800) { buf[k++] = (char)(0xc0 | c >> 6); buf[k++] = (char)(0x80 | (c & 63)); }
            else { buf[k++] = (char)(0xe0 | c >> 12); buf[k++] = (char)(0x80 | ((c >> 6) & 63)); buf[k++] = (char)(0x80 | (c & 63)); }
        }
        hc(HC_WRITE, FD(h), (u64)buf, k, 0);
        total = i;
    }
    if (done) *done = total;
    return 1;
}
API BOOL ReadFile(HANDLE h, void *p, u32 n, u32 *done, void *ov) {
    (void)ov;
    u64 r = hc(HC_FREAD, FD(h), (u64)p, n, 0);
    if (done) *done = r == ~0ull ? 0 : (u32)r;
    return r != ~0ull;
}
API HANDLE CreateFileA(const char *name, u32 access, u32 share, void *sa, u32 disp, u32 flags, HANDLE t) {
    (void)share; (void)sa; (void)flags; (void)t;
    u64 mode = (access & 0x40000000) && disp != 3 /* OPEN_EXISTING */ ? 1 : 0;
    if (disp == 4 /* OPEN_ALWAYS */ && (access & 0x40000000)) mode = 3;
    u64 fd = hc(HC_FOPEN, (u64)name, mode, 0, 0);
    if (fd == ~0ull) { SetLastError(2); return (HANDLE)-1; }
    return H(fd);
}
API BOOL CloseHandle(HANDLE h) { if (FD(h) >= 0x8000 && FD(h) < 0x10000000) return (BOOL)hc(80, FD(h), 0, 0, 0); if (FD(h) >= 3 && FD(h) < 0x8000) hc(HC_FCLOSE, FD(h), 0, 0, 0); return 1; }
API u32 GetFileSize(HANDLE h, u32 *hi) { u64 s = hc(HC_FSIZE, FD(h), 0, 0, 0); if (hi) *hi = (u32)(s >> 32); return (u32)s; }
API BOOL GetFileSizeEx(HANDLE h, i64 *s) { *s = (i64)hc(HC_FSIZE, FD(h), 0, 0, 0); return 1; }
API u32 SetFilePointer(HANDLE h, long lo, long *hi, u32 m) {
    i64 off = hi ? ((i64)*hi << 32) | (u32)lo : lo;
    u64 r = hc(HC_FSEEK, FD(h), (u64)off, m, 0);
    if (hi) *hi = (long)(r >> 32);
    return (u32)r;
}
API u32 GetFileType(HANDLE h) { return FD(h) < 3 ? 2 /* char */ : 1 /* disk */; }
API BOOL FlushFileBuffers(HANDLE h) { (void)h; return 1; }
API BOOL GetConsoleMode(HANDLE h, u32 *m) { (void)h; *m = 3; return 1; }
API BOOL SetConsoleMode(HANDLE h, u32 m) { (void)h; (void)m; return 1; }
API BOOL SetConsoleOutputCP(u32 cp) { (void)cp; return 1; }
API BOOL SetConsoleCP(u32 cp) { (void)cp; return 1; }
API u32 GetConsoleOutputCP(void) { return 65001; }
API u32 GetConsoleCP(void) { return 65001; }
API u32 GetACP(void) { return 65001; }
API u32 GetOEMCP(void) { return 65001; }
API BOOL SetConsoleCtrlHandler(void *f, BOOL add) { (void)f; (void)add; return 1; }
API BOOL SetConsoleTitleA(const char *t) { (void)t; return 1; }
API BOOL IsValidCodePage(u32 cp) { (void)cp; return 1; }

API int MultiByteToWideChar(u32 cp, u32 fl, const char *s, int n, u16 *d, int m) {
    (void)cp; (void)fl;
    if (n < 0) n = (int)strlen(s) + 1;
    int k = 0;
    for (int i = 0; i < n;) {
        u32 c = (u8)s[i++];
        if (c >= 0xc0 && i < n) { int extra = c >= 0xe0 ? 2 : 1; c &= extra == 2 ? 15 : 31; while (extra-- && i < n) c = c << 6 | ((u8)s[i++] & 63); }
        if (m) { if (k >= m) { SetLastError(122); return 0; } d[k] = (u16)c; }
        k++;
    }
    return k;
}
API int WideCharToMultiByte(u32 cp, u32 fl, const u16 *s, int n, char *d, int m, const char *def, BOOL *used) {
    (void)cp; (void)fl; (void)def;
    if (used) *used = 0;
    if (n < 0) n = (int)wcslen(s) + 1;
    int k = 0;
    for (int i = 0; i < n; i++) {
        u32 c = s[i];
        char b[3]; int l;
        if (c < 0x80) { b[0] = (char)c; l = 1; }
        else if (c < 0x800) { b[0] = (char)(0xc0 | c >> 6); b[1] = (char)(0x80 | (c & 63)); l = 2; }
        else { b[0] = (char)(0xe0 | c >> 12); b[1] = (char)(0x80 | ((c >> 6) & 63)); b[2] = (char)(0x80 | (c & 63)); l = 3; }
        for (int j = 0; j < l; j++) { if (m) { if (k >= m) { SetLastError(122); return 0; } d[k] = b[j]; } k++; }
    }
    return k;
}

/* ------------------------------------------------------------ KERNEL32: memory, modules, process */
typedef struct { u64 base, alloc_base; u32 alloc_protect, pad; u64 size; u32 state, protect, type, pad2; } MBI;
API void *VirtualAlloc(void *a, size_t n, u32 type, u32 prot) { (void)type; (void)prot; return (void *)hc(HC_VALLOC, (u64)a, n, 0, 0); }
API BOOL VirtualFree(void *a, size_t n, u32 type) { (void)a; (void)n; (void)type; return 1; }
API BOOL VirtualProtect(void *a, size_t n, u32 prot, u32 *old) { (void)a; (void)n; (void)prot; if (old) *old = 0x40; return 1; }
API size_t VirtualQuery(const void *a, MBI *m, size_t n) { if (n < sizeof(MBI)) return 0; return hc(HC_VQUERY, (u64)a, (u64)m, 0, 0); }
API HANDLE GetProcessHeap(void) { return (HANDLE)1; }
API HANDLE HeapCreate(u32 o, size_t i, size_t m) { (void)o; (void)i; (void)m; return (HANDLE)1; }
API BOOL HeapDestroy(HANDLE h) { (void)h; return 1; }
API void *HeapAlloc(HANDLE h, u32 fl, size_t n) { (void)h; return fl & 8 ? calloc(1, n) : malloc(n); }
API BOOL HeapFree(HANDLE h, u32 fl, void *p) { (void)h; (void)fl; free(p); return 1; }
API void *HeapReAlloc(HANDLE h, u32 fl, void *p, size_t n) {
    (void)h;
    size_t old = _msize(p);
    void *q = realloc(p, n);
    if (q && (fl & 8) && n > old) memset((u8 *)q + old, 0, n - old);
    return q;
}
API size_t HeapSize(HANDLE h, u32 fl, const void *p) { (void)h; (void)fl; return _msize((void *)p); }
API HANDLE LocalAlloc(u32 fl, size_t n) { return HeapAlloc(0, fl & 0x40 ? 8 : 0, n); }
API HANDLE LocalFree(HANDLE p) { free(p); return NULL; }

extern u8 __ImageBase;
static HANDLE exe_base(void) { return *(HANDLE *)(*(u64 *)(teb() + 0x60) + 0x10); }
API HANDLE GetModuleHandleA(const char *n) { return n ? (HANDLE)&__ImageBase : exe_base(); }
API HANDLE GetModuleHandleW(const u16 *n) { return n ? (HANDLE)&__ImageBase : exe_base(); }
API BOOL GetModuleHandleExW(u32 fl, const u16 *n, HANDLE *h) { (void)fl; *h = GetModuleHandleW(n); return 1; }
API u32 GetModuleFileNameA(HANDLE m, char *b, u32 n) {
    (void)m;
    static const char p[] = "C:\\program.exe";
    u32 l = sizeof p - 1 < n ? sizeof p - 1 : n - 1;
    memcpy(b, p, l); b[l] = 0;
    return l;
}
API u32 GetModuleFileNameW(HANDLE m, u16 *b, u32 n) {
    char a[64]; u32 l = GetModuleFileNameA(m, a, n < 64 ? n : 64);
    for (u32 i = 0; i <= l; i++) b[i] = (u8)a[i];
    return l;
}
/* Looks names up in this DLL's own export table. */
API void *GetProcAddress(HANDLE mod, const char *name) {
    (void)mod;
    u8 *b = &__ImageBase;
    u32 pe = *(u32 *)(b + 0x3c);
    u32 ed = *(u32 *)(b + pe + 24 + 112);
    if (!ed || (u64)name < 0x10000) return NULL;
    u32 *names = (u32 *)(b + *(u32 *)(b + ed + 32));
    u16 *ords = (u16 *)(b + *(u32 *)(b + ed + 36));
    u32 *funcs = (u32 *)(b + *(u32 *)(b + ed + 28));
    u32 n = *(u32 *)(b + ed + 24);
    for (u32 i = 0; i < n; i++) if (!strcmp((char *)(b + names[i]), name)) return b + funcs[ords[i]];
    SetLastError(127);
    return NULL;
}
static int served(const char *n) {
    char l[64]; int i = 0;
    for (; n[i] && i < 63; i++) l[i] = (char)tolower(n[i]);
    l[i] = 0;
    return !strncmp(l, "kernel32", 8) || !strncmp(l, "kernelbase", 10) || !strncmp(l, "ucrtbase", 8) || !strncmp(l, "msvcrt", 6) || !strncmp(l, "ntdll", 5) || !strncmp(l, "api-ms-win-", 11);
}
API HANDLE LoadLibraryA(const char *n) { if (served(n)) return (HANDLE)&__ImageBase; SetLastError(126); return NULL; }
API HANDLE LoadLibraryExA(const char *n, HANDLE f, u32 fl) { (void)f; (void)fl; return LoadLibraryA(n); }
API HANDLE LoadLibraryW(const u16 *n) { char a[64]; int i = 0; for (; n[i] && i < 63; i++) a[i] = (char)n[i]; a[i] = 0; return LoadLibraryA(a); }
API HANDLE LoadLibraryExW(const u16 *n, HANDLE f, u32 fl) { (void)f; (void)fl; return LoadLibraryW(n); }
API BOOL FreeLibrary(HANDLE h) { (void)h; return 1; }
API BOOL DisableThreadLibraryCalls(HANDLE h) { (void)h; return 1; }

API u32 GetCurrentProcessId(void) { return 4; }
API u32 GetCurrentThreadId(void) { return (u32)hc(83, 0, 0, 0, 0); }
API HANDLE GetCurrentProcess(void) { return (HANDLE)-1; }
API HANDLE GetCurrentThread(void) { return (HANDLE)-2; }
API BOOL IsDebuggerPresent(void) { return 0; }
API BOOL IsProcessorFeaturePresent(u32 f) { return f == 10 /* SSE2 */ || f == 6 /* SSE */; }
API void *SetUnhandledExceptionFilter(void *f) { (void)f; return NULL; }
API long UnhandledExceptionFilter(void *e) { (void)e; return 1; }
API void *AddVectoredExceptionHandler(u32 f, void *h) { (void)f; return h; }
API void RtlCaptureContext(void *c) { memset(c, 0, 1232); }
API void *RtlLookupFunctionEntry(u64 pc, u64 *base, void *h) { (void)pc; (void)h; *base = 0; return NULL; }
API void *RtlVirtualUnwind(u32 t, u64 b, u64 pc, void *f, void *c, void **d, u64 *e, void *p) { (void)t; (void)b; (void)pc; (void)f; (void)c; (void)d; (void)e; (void)p; return NULL; }
API void RtlUnwindEx(void *a, void *b, void *c, void *d, void *e, void *f) { (void)a; (void)b; (void)c; (void)d; (void)e; (void)f; abort(); }
API void OutputDebugStringA(const char *s) { hc(HC_DEBUG, (u64)s, 0, 0, 0); }
API void GetStartupInfoA(void *si) { memset(si, 0, 104); *(u32 *)si = 104; }
API void GetStartupInfoW(void *si) { GetStartupInfoA(si); }
API void GetSystemInfo(u8 *si) {
    memset(si, 0, 48);
    *(u16 *)si = 9;                         /* AMD64 */
    *(u32 *)(si + 4) = 4096;                /* page size */
    *(u64 *)(si + 8) = 0x10000;             /* min application address */
    *(u64 *)(si + 16) = 0x7ffffffeffffull;  /* max application address */
    *(u64 *)(si + 24) = 1;                  /* active processor mask */
    *(u32 *)(si + 32) = 1;                  /* processors */
    *(u32 *)(si + 36) = 8664;
    *(u32 *)(si + 40) = 0x10000;            /* allocation granularity */
}
API void GetNativeSystemInfo(u8 *si) { GetSystemInfo(si); }
API u32 GetEnvironmentVariableA(const char *n, char *b, u32 s) { (void)n; (void)b; (void)s; SetLastError(203); return 0; }
API u32 GetEnvironmentVariableW(const u16 *n, u16 *b, u32 s) { (void)n; (void)b; (void)s; SetLastError(203); return 0; }
API BOOL SetEnvironmentVariableA(const char *n, const char *v) { (void)n; (void)v; return 1; }
API BOOL SetEnvironmentVariableW(const u16 *n, const u16 *v) { (void)n; (void)v; return 1; }
static u16 empty_env[2];
API u16 *GetEnvironmentStringsW(void) { return empty_env; }
API BOOL FreeEnvironmentStringsW(u16 *e) { (void)e; return 1; }
API char *getenv(const char *n) { (void)n; return NULL; }

/* ------------------------------------------------------------ KERNEL32: threads (single-threaded) */
API BOOL InitOnceExecuteOnce(u64 *once, BOOL (*f)(void *, void *, void **), void *p, void **ctx) {
    if (!*once) { *once = 1; return f(once, p, ctx); }
    return 1;
}
static u32 tls_used;
API u32 TlsAlloc(void) { for (u32 i = 0; i < 64; i++) if (!(tls_used >> i & 1)) { tls_used |= 1u << i; return i; } return 0xffffffff; }
API BOOL TlsFree(u32 i) { if (i < 64) tls_used &= ~(1u << i); return 1; }
API void *TlsGetValue(u32 i) { SetLastError(0); return i < 64 ? ((void **)(teb() + 0x1480))[i] : NULL; }
API BOOL TlsSetValue(u32 i, void *v) { if (i >= 64) return 0; ((void **)(teb() + 0x1480))[i] = v; return 1; }
API u32 FlsAlloc(void *cb) { (void)cb; return TlsAlloc(); }
API BOOL FlsFree(u32 i) { return TlsFree(i); }
API void *FlsGetValue(u32 i) { return TlsGetValue(i); }
API BOOL FlsSetValue(u32 i, void *v) { return TlsSetValue(i, v); }

/* ------------------------------------------------------------ level 2: USER32 and GDI32 */
#include "gui.c"
#include "input.c"

/* Called by the loader before the program starts. */
API BOOL __stdcall DllMainCRTStartup(HANDLE h, u32 reason, void *r) { (void)h; (void)r; if (reason == 1) gui_init(); return 1; }

/* ---- Level 3: threads and synchronisation (host scheduler) ---- */
typedef u32 (*THREAD_START)(void *);
API HANDLE CreateThread(void *sa, size_t stack, THREAD_START f, void *p, u32 flags, u32 *id) {
    (void)sa; u64 r = hc(70, (u64)f, (u64)p, flags, stack ? stack : (1 << 20));
    if (id) *id = (u32)(r >> 32);
    return (HANDLE)(r & 0xffffffff);
}
API size_t _beginthreadex(void *sa, unsigned stack, THREAD_START f, void *p, unsigned flags, unsigned *id) { return (size_t)CreateThread(sa, stack, f, p, flags, id); }
API void ExitThread(u32 code) { hc(71, code, 0, 0, 0); for (;;) {} }
API u32 WaitForMultipleObjects(u32 n, HANDLE *h, BOOL all, u32 ms) {
    u64 hs[64]; if (n > 64) n = 64; for (u32 i = 0; i < n; i++) hs[i] = (u64)h[i];
    return (u32)hc(72, (u64)hs, n, all, ms);
}
API u32 WaitForSingleObject(HANDLE h, u32 ms) { return WaitForMultipleObjects(1, &h, 0, ms); }
API u32 WaitForSingleObjectEx(HANDLE h, u32 ms, BOOL a) { (void)a; return WaitForSingleObject(h, ms); }
API HANDLE CreateEventA(void *a, BOOL m, BOOL s, const char *n) { (void)a; (void)n; return (HANDLE)hc(73, m, s, 0, 0); }
API HANDLE CreateEventW(void *a, BOOL m, BOOL s, const void *n) { (void)a; (void)n; return (HANDLE)hc(73, m, s, 0, 0); }
API BOOL SetEvent(HANDLE h) { return (BOOL)hc(74, (u64)h, 0, 0, 0); }
API BOOL ResetEvent(HANDLE h) { return (BOOL)hc(75, (u64)h, 0, 0, 0); }
API HANDLE CreateMutexA(void *a, BOOL own, const char *n) { (void)a; (void)n; return (HANDLE)hc(76, own, 0, 0, 0); }
API HANDLE CreateMutexW(void *a, BOOL own, const void *n) { (void)a; (void)n; return (HANDLE)hc(76, own, 0, 0, 0); }
API BOOL ReleaseMutex(HANDLE h) { return (BOOL)hc(77, (u64)h, 0, 0, 0); }
API HANDLE CreateSemaphoreA(void *a, long init, long max, const char *n) { (void)a; (void)n; return (HANDLE)hc(78, init, max, 0, 0); }
API HANDLE CreateSemaphoreW(void *a, long init, long max, const void *n) { (void)a; (void)n; return (HANDLE)hc(78, init, max, 0, 0); }
API BOOL ReleaseSemaphore(HANDLE h, long n, long *prev) { return (BOOL)hc(79, (u64)h, n, (u64)prev, 0); }
API BOOL SwitchToThread(void) { hc(81, 0, 0, 0, 0); return 1; }
API u32 ResumeThread(HANDLE h) { return (u32)hc(84, (u64)h, 0, 0, 0); }
API u32 SuspendThread(HANDLE h) { return (u32)hc(85, (u64)h, 0, 0, 0); }
API BOOL GetExitCodeThread(HANDLE h, u32 *c) { u64 r = hc(86, (u64)h, 0, 0, 0); if (r == 0xffffffffu) return 0; *c = (u32)r; return 1; }
API long InterlockedIncrement(long volatile *p) { return __sync_add_and_fetch(p, 1); }
API long InterlockedDecrement(long volatile *p) { return __sync_sub_and_fetch(p, 1); }
API long InterlockedExchange(long volatile *p, long v) { return __sync_lock_test_and_set(p, v); }
API long InterlockedCompareExchange(long volatile *p, long v, long c) { return __sync_val_compare_and_swap(p, c, v); }
/* CRITICAL_SECTION: RecursionCount at +12, OwningThread at +16 */
typedef struct { void *dbg; long lock; long rec; volatile u64 owner; void *sem; u64 spin; } CS;
API void InitializeCriticalSection(void *c) { memset(c, 0, sizeof(CS)); }
API BOOL InitializeCriticalSectionAndSpinCount(void *c, u32 s) { (void)s; InitializeCriticalSection(c); return 1; }
API BOOL InitializeCriticalSectionEx(void *c, u32 s, u32 f) { (void)s; (void)f; InitializeCriticalSection(c); return 1; }
API BOOL TryEnterCriticalSection(void *v) {
    CS *c = v; u64 me = GetCurrentThreadId();
    if (c->owner == me) { c->rec++; return 1; }
    if (__sync_bool_compare_and_swap(&c->owner, 0, me)) { c->rec = 1; return 1; }
    return 0;
}
API void EnterCriticalSection(void *c) { while (!TryEnterCriticalSection(c)) hc(81, 0, 0, 0, 0); }
API void LeaveCriticalSection(void *v) { CS *c = v; if (--c->rec == 0) __sync_lock_release(&c->owner); }
API void DeleteCriticalSection(void *c) { (void)c; }
API void InitializeSRWLock(void *l) { *(volatile u64 *)l = 0; }
API void AcquireSRWLockExclusive(void *l) { while (!__sync_bool_compare_and_swap((volatile u64 *)l, 0, 1)) hc(81, 0, 0, 0, 0); }
API void ReleaseSRWLockExclusive(void *l) { __sync_lock_release((volatile u64 *)l); }
API void AcquireSRWLockShared(void *l) { AcquireSRWLockExclusive(l); }
API void ReleaseSRWLockShared(void *l) { ReleaseSRWLockExclusive(l); }

#include "audio.c"
