/* Files and folders: the program's folder is C:\Games\<name>, surrounded by
   a husk of the usual Windows directories (host hypercalls 100..106). */
static void fw2a(const u16 *w, char *a, int n) { int i = 0; if (w) for (; w[i] && i < n - 1; i++) a[i] = (char)(w[i] < 128 ? w[i] : '_'); a[i] = 0; }
static u32 fa2w(const char *a, u16 *w, u32 n) { u32 i = 0; for (; a[i] && i + 1 < n; i++) w[i] = (u8)a[i]; if (n) w[i] = 0; return i; }

API u32 GetModuleFileNameA(HANDLE m, char *b, u32 n) {
    (void)m; u64 r = hc(106, (u64)b, n, 0, 0);
    if (r >= n && n) { b[n - 1] = 0; SetLastError(122); return n; }
    return (u32)r;
}
API u32 GetModuleFileNameW(HANDLE m, u16 *b, u32 n) { char a[520]; GetModuleFileNameA(m, a, 520); return fa2w(a, b, n); }
API u32 GetFileAttributesA(const char *p) { return (u32)hc(100, (u64)p, 0, 0, 0); }
API u32 GetFileAttributesW(const u16 *p) { char a[520]; fw2a(p, a, 520); return GetFileAttributesA(a); }
API BOOL GetFileAttributesExA(const char *p, int lvl, void *out) {
    (void)lvl; u32 at = GetFileAttributesA(p);
    if (at == 0xffffffff) { SetLastError(2); return 0; }
    memset(out, 0, 36); *(u32 *)out = at;
    if (!(at & 0x10)) { u64 fd = hc(HC_FOPEN, (u64)p, 0, 0, 0); if (fd != ~0ull) { *(u32 *)((u8 *)out + 32) = (u32)hc(HC_FSIZE, fd, 0, 0, 0); hc(HC_FCLOSE, fd, 0, 0, 0); } }
    return 1;
}
API BOOL GetFileAttributesExW(const u16 *p, int lvl, void *out) { char a[520]; fw2a(p, a, 520); return GetFileAttributesExA(a, lvl, out); }
API BOOL SetFileAttributesA(const char *p, u32 a) { (void)a; return GetFileAttributesA(p) != 0xffffffff; }
API BOOL SetFileAttributesW(const u16 *p, u32 a) { (void)a; return GetFileAttributesW(p) != 0xffffffff; }
API BOOL CreateDirectoryA(const char *p, void *sa) { (void)sa; if (hc(101, (u64)p, 0, 0, 0)) return 1; SetLastError(183); return 0; }
API BOOL CreateDirectoryW(const u16 *p, void *sa) { char a[520]; fw2a(p, a, 520); return CreateDirectoryA(a, sa); }
API BOOL RemoveDirectoryA(const char *p) { return (BOOL)hc(102, (u64)p, 1, 0, 0); }
API BOOL RemoveDirectoryW(const u16 *p) { char a[520]; fw2a(p, a, 520); return RemoveDirectoryA(a); }
API BOOL DeleteFileA(const char *p) { if (hc(102, (u64)p, 0, 0, 0)) return 1; SetLastError(2); return 0; }
API BOOL DeleteFileW(const u16 *p) { char a[520]; fw2a(p, a, 520); return DeleteFileA(a); }
API int remove(const char *p) { return DeleteFileA(p) ? 0 : -1; }
API int _mkdir(const char *p) { return CreateDirectoryA(p, 0) ? 0 : -1; }
API int _rmdir(const char *p) { return RemoveDirectoryA(p) ? 0 : -1; }
API int _access(const char *p, int m) { (void)m; return GetFileAttributesA(p) == 0xffffffff ? -1 : 0; }
API int _chdir(const char *p) { return hc(105, (u64)p, 0, 0, 0) ? 0 : -1; }
API u32 GetCurrentDirectoryA(u32 n, char *b) { return (u32)hc(104, (u64)b, n, 0, 0); }
API u32 GetCurrentDirectoryW(u32 n, u16 *b) { char a[520]; u32 r = GetCurrentDirectoryA(520, a); if (r + 1 > n) return r + 1; return fa2w(a, b, n); }
API BOOL SetCurrentDirectoryA(const char *p) { if (hc(105, (u64)p, 0, 0, 0)) return 1; SetLastError(3); return 0; }
API BOOL SetCurrentDirectoryW(const u16 *p) { char a[520]; fw2a(p, a, 520); return SetCurrentDirectoryA(a); }
API char *_getcwd(char *b, int n) { if (!b) { n = 520; b = malloc(n); } return GetCurrentDirectoryA((u32)n, b) < (u32)n ? b : NULL; }

/* FindFirstFile: the handle keeps the pattern and the next index */
typedef struct { char pat[520]; u32 idx; } Find;
typedef struct { u32 attr; u64 size; char name[260]; } __attribute__((packed)) FoundRaw;
static int find_next(Find *f, u8 *out, int wide) {
    FoundRaw r;
    if (!hc(103, (u64)f->pat, f->idx, (u64)&r, 0)) return 0;
    f->idx++;
    memset(out, 0, wide ? 592 : 320);
    *(u32 *)out = r.attr;
    *(u32 *)(out + 28) = (u32)(r.size >> 32); *(u32 *)(out + 32) = (u32)r.size;
    if (wide) fa2w(r.name, (u16 *)(out + 44), 260); else memcpy(out + 44, r.name, strlen(r.name) + 1);
    return 1;
}
static HANDLE find_first(const char *p, void *out, int wide) {
    Find *f = calloc(1, sizeof *f);
    strncpy(f->pat, p, 519);
    if (!find_next(f, out, wide)) { free(f); SetLastError(2); return (HANDLE)-1; }
    return f;
}
API HANDLE FindFirstFileA(const char *p, void *out) { return find_first(p, out, 0); }
API HANDLE FindFirstFileW(const u16 *p, void *out) { char a[520]; fw2a(p, a, 520); return find_first(a, out, 1); }
API HANDLE FindFirstFileExA(const char *p, int l, void *out, int s, void *f, u32 fl) { (void)l; (void)s; (void)f; (void)fl; return FindFirstFileA(p, out); }
API HANDLE FindFirstFileExW(const u16 *p, int l, void *out, int s, void *f, u32 fl) { (void)l; (void)s; (void)f; (void)fl; return FindFirstFileW(p, out); }
API BOOL FindNextFileA(HANDLE h, void *out) { if (find_next(h, out, 0)) return 1; SetLastError(18); return 0; }
API BOOL FindNextFileW(HANDLE h, void *out) { if (find_next(h, out, 1)) return 1; SetLastError(18); return 0; }
API BOOL FindClose(HANDLE h) { free(h); return 1; }

/* the usual places */
static u32 put_path(const char *p, char *b, u32 n) { u32 l = (u32)strlen(p); if (l + 1 > n) return l + 1; memcpy(b, p, l + 1); return l; }
API u32 GetTempPathA(u32 n, char *b) { return put_path("C:\\Users\\Player\\AppData\\Local\\Temp\\", b, n); }
API u32 GetTempPathW(u32 n, u16 *b) { char a[64]; GetTempPathA(64, a); return n > strlen(a) ? fa2w(a, b, n) : (u32)strlen(a) + 1; }
API u32 GetWindowsDirectoryA(char *b, u32 n) { return put_path("C:\\Windows", b, n); }
API u32 GetWindowsDirectoryW(u16 *b, u32 n) { return n > 10 ? fa2w("C:\\Windows", b, n) : 11; }
API u32 GetSystemDirectoryA(char *b, u32 n) { return put_path("C:\\Windows\\System32", b, n); }
API u32 GetSystemDirectoryW(u16 *b, u32 n) { return n > 19 ? fa2w("C:\\Windows\\System32", b, n) : 20; }
API u32 GetSystemWindowsDirectoryA(char *b, u32 n) { return GetWindowsDirectoryA(b, n); }
API u32 GetSystemWindowsDirectoryW(u16 *b, u32 n) { return GetWindowsDirectoryW(b, n); }
API u32 GetTempFileNameA(const char *dir, const char *pre, u32 u, char *out) {
    static u32 k; u32 v = u ? u : ++k;
    int l = (int)strlen(dir); memcpy(out, dir, l); if (l && out[l - 1] != '\\') out[l++] = '\\';
    for (int i = 0; pre && pre[i] && i < 3; i++) out[l++] = pre[i];
    const char *hex = "0123456789ABCDEF"; for (int i = 3; i >= 0; i--) out[l++] = hex[(v >> (i * 4)) & 15];
    memcpy(out + l, ".tmp", 5);
    if (!u) { FILE *f = fopen(out, "w"); if (f) fclose(f); }
    return v;
}
static const char *const env[][2] = {
    { "USERPROFILE", "C:\\Users\\Player" }, { "APPDATA", "C:\\Users\\Player\\AppData\\Roaming" },
    { "LOCALAPPDATA", "C:\\Users\\Player\\AppData\\Local" }, { "TEMP", "C:\\Users\\Player\\AppData\\Local\\Temp" },
    { "TMP", "C:\\Users\\Player\\AppData\\Local\\Temp" }, { "WINDIR", "C:\\Windows" }, { "SYSTEMROOT", "C:\\Windows" },
    { "SYSTEMDRIVE", "C:" }, { "HOMEDRIVE", "C:" }, { "HOMEPATH", "\\Users\\Player" }, { "USERNAME", "Player" },
    { "COMPUTERNAME", "HORIZON" }, { "PROGRAMFILES", "C:\\Program Files" }, { "PROGRAMFILES(X86)", "C:\\Program Files (x86)" },
    { "PROGRAMDATA", "C:\\ProgramData" }, { "ALLUSERSPROFILE", "C:\\ProgramData" }, { "PUBLIC", "C:\\Users\\Public" },
    { "COMMONPROGRAMFILES", "C:\\Program Files\\Common Files" }, { "OS", "Windows_NT" }, { "NUMBER_OF_PROCESSORS", "1" },
    { "PROCESSOR_ARCHITECTURE", "AMD64" },
};
static const char *env_get(const char *n) {
    for (u32 i = 0; i < sizeof env / sizeof env[0]; i++) {
        const char *a = env[i][0], *b = n;
        while (*a && *b && *a == toupper(*b)) a++, b++;
        if (!*a && !*b) return env[i][1];
    }
    return NULL;
}
API u32 GetEnvironmentVariableA(const char *n, char *b, u32 s) { const char *v = env_get(n); if (!v) { SetLastError(203); return 0; } return put_path(v, b, s); }
API u32 GetEnvironmentVariableW(const u16 *n, u16 *b, u32 s) { char a[260]; fw2a(n, a, 260); const char *v = env_get(a); if (!v) { SetLastError(203); return 0; } u32 l = (u32)strlen(v); return s > l ? fa2w(v, b, s) : l + 1; }
API char *getenv(const char *n) { return (char *)env_get(n); }
/* SHGetFolderPath: CSIDL folder numbers */
static const char *csidl(int c) {
    switch (c & 0xff) {
    case 0x05: return "C:\\Users\\Player\\Documents"; case 0x1a: return "C:\\Users\\Player\\AppData\\Roaming";
    case 0x1c: return "C:\\Users\\Player\\AppData\\Local"; case 0x23: return "C:\\ProgramData";
    case 0x00: case 0x10: return "C:\\Users\\Player\\Desktop"; case 0x24: return "C:\\Windows";
    case 0x25: case 0x29: return "C:\\Windows\\System32"; case 0x26: return "C:\\Program Files";
    case 0x2a: return "C:\\Program Files (x86)"; case 0x28: return "C:\\Users\\Player"; case 0x14: return "C:\\Windows\\Fonts";
    case 0x2e: return "C:\\Users\\Public\\Documents";
    default: return NULL;
    }
}
API long SHGetFolderPathA(void *w, int c, HANDLE t, u32 f, char *out) { (void)w; (void)t; (void)f; const char *p = csidl(c); if (!p) return 0x80070057; if (c & 0x8000) CreateDirectoryA(p, 0); strcpy(out, p); return 0; }
API long SHGetFolderPathW(void *w, int c, HANDLE t, u32 f, u16 *out) { char a[260]; long r = SHGetFolderPathA(w, c, t, f, a); if (!r) fa2w(a, out, 260); return r; }
API BOOL SHGetSpecialFolderPathA(void *w, char *out, int c, BOOL make) { return SHGetFolderPathA(w, c | (make ? 0x8000 : 0), 0, 0, out) == 0; }
API BOOL SHGetSpecialFolderPathW(void *w, u16 *out, int c, BOOL make) { return SHGetFolderPathW(w, c | (make ? 0x8000 : 0), 0, 0, out) == 0; }

/* memory as set by the virtual PC's specs */
static int mem_status(u8 *m) {
    u64 total = hc(110, 0, 0, 0, 0), avail = hc(110, 1, 0, 0, 0);
    u64 *q = (u64 *)(m + 8);
    *(u32 *)(m + 4) = (u32)(100 - avail * 100 / (total ? total : 1));
    q[0] = total; q[1] = avail; q[2] = total * 2; q[3] = avail * 2;
    q[4] = 0x7FFFFFFE0000ull; q[5] = 0x7FFF00000000ull;
    return 1;
}
API BOOL GlobalMemoryStatusEx(void *m) { mem_status(m); *(u64 *)((u8 *)m + 56) = 0; return 1; }
API void GlobalMemoryStatus(void *m) { mem_status(m); }
