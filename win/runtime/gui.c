/*
 * HORIZON Windows runtime, compatibility level 2: USER32 and GDI32.
 * Included at the end of hzrt.c (same DLL).
 *
 * Window state, input, painting and all drawing live in the host
 * (core/src/gui.rs). This part keeps what must run inside the program's
 * process: window classes, window procedures (called back from
 * DispatchMessage, SendMessage, CreateWindow...), DefWindowProc, and the
 * built-in BUTTON and STATIC controls.
 */
typedef void *HWND;
typedef void *HDC;
typedef i64 LRESULT;
typedef LRESULT (*WNDPROC)(HWND, u32, u64, i64);
typedef struct { int l, t, r, b; } RECT;
typedef struct { int x, y; } POINT;
typedef struct { HWND hwnd; u32 message; u32 pad; u64 wParam; i64 lParam; u32 time; POINT pt; u32 priv; } MSG;
typedef struct { HDC hdc; BOOL fErase; RECT rc; BOOL fRestore, fIncUpdate; u8 reserved[32]; } PAINTSTRUCT;

#define WM_CREATE 0x0001
#define WM_DESTROY 0x0002
#define WM_SIZE 0x0005
#define WM_SETTEXT 0x000C
#define WM_GETTEXT 0x000D
#define WM_GETTEXTLENGTH 0x000E
#define WM_PAINT 0x000F
#define WM_CLOSE 0x0010
#define WM_QUIT 0x0012
#define WM_ERASEBKGND 0x0014
#define WM_SHOWWINDOW 0x0018
#define WM_NCCREATE 0x0081
#define WM_NCDESTROY 0x0082
#define WM_COMMAND 0x0111
#define WM_TIMER 0x0113
#define WM_LBUTTONDOWN 0x0201
#define WM_LBUTTONUP 0x0202
#define WS_VISIBLE 0x10000000u
#define WS_CHILD 0x40000000u
#define WS_CAPTION 0x00C00000u

enum { G_STOCK, G_PEN, G_BRUSH, G_FONT, G_SELECT, G_DELETE, G_TEXTCOLOR, G_BKCOLOR, G_BKMODE, G_MOVETO, G_LINETO, G_RECT,
       G_ELLIPSE, G_FILLRECT, G_FRAMERECT, G_TEXTOUT, G_16, G_DRAWTEXT, G_EXTENT, G_SETPIXEL, G_GETPIXEL, G_MEMDC, G_DELDC,
       G_COMPATBMP, G_DIBSECTION, G_BITBLT, G_STRETCHBLT, G_STRETCHDIB, G_28, G_POLYGON, G_POLYLINE, G_TEXTMETRICS, G_PATBLT,
       G_GETOBJECT, G_DEVCAPS };

static u64 gdi(int op, const u64 *args, int n) { return hc(64, op, (u64)args, n, 0); }
#define GDI(op, ...) ({ u64 a_[] = {__VA_ARGS__}; gdi(op, a_, sizeof a_ / 8); })

/* ---------------------------------------------------------------- UTF-16 helpers */
static char *w2a(const u16 *w, char *buf, int n) {
    if (!w) return NULL;
    if ((u64)w < 0x10000) return (char *)w;
    WideCharToMultiByte(65001, 0, w, -1, buf, n, NULL, NULL);
    buf[n - 1] = 0;
    return buf;
}
static int wlen(const u16 *w, int n) { if (n >= 0) return n; int k = 0; while (w[k]) k++; return k; }

/* ---------------------------------------------------------------- classes and windows */
typedef struct { char name[64]; WNDPROC proc; u32 style; int extra; u64 bg; } Class;
static Class classes[128];
static int nclasses;

typedef struct { u64 hwnd; WNDPROC proc; i64 userdata; int cls; u8 extra[64]; int used; } Win;
static Win wins[1024];

static Win *win_of(HWND h) {
    for (int i = 0; i < 1024; i++) if (wins[i].used && wins[i].hwnd == (u64)h) return &wins[i];
    return NULL;
}
static Class *find_class(const char *name) {
    if ((u64)name < 0x10000) { int i = (int)(u64)name - 0xC000; return i >= 0 && i < nclasses ? &classes[i] : NULL; }
    for (int i = 0; i < nclasses; i++) if (!_stricmp(classes[i].name, name)) return &classes[i];
    return NULL;
}
static u16 add_class(const char *name, WNDPROC proc, u32 style, int extra, u64 bg) {
    Class *c = find_class(name);
    if (!c) { if (nclasses >= 128) return 0; c = &classes[nclasses++]; }
    int i = 0;
    for (; name[i] && i < 63; i++) c->name[i] = name[i];
    c->name[i] = 0;
    c->proc = proc; c->style = style; c->extra = extra; c->bg = bg;
    return (u16)(0xC000 + (c - classes));
}

typedef struct { u32 style; u32 pad; WNDPROC proc; int cls_extra, wnd_extra; HANDLE inst, icon, cursor; u64 bg; const char *menu, *name; } WNDCLASSA;
typedef struct { u32 size, style; WNDPROC proc; int cls_extra, wnd_extra; HANDLE inst, icon, cursor; u64 bg; const char *menu, *name; HANDLE small; } WNDCLASSEXA;
API u16 RegisterClassA(const WNDCLASSA *c) { return add_class(c->name, c->proc, c->style, c->wnd_extra, c->bg); }
API u16 RegisterClassExA(const WNDCLASSEXA *c) { return add_class(c->name, c->proc, c->style, c->wnd_extra, c->bg); }
API u16 RegisterClassW(const WNDCLASSA *c) { char b[64]; return add_class(w2a((const u16 *)c->name, b, 64), c->proc, c->style, c->wnd_extra, c->bg); }
API u16 RegisterClassExW(const WNDCLASSEXA *c) { char b[64]; return add_class(w2a((const u16 *)c->name, b, 64), c->proc, c->style, c->wnd_extra, c->bg); }
API BOOL UnregisterClassA(const char *n, HANDLE i) { (void)n; (void)i; return 1; }
API BOOL UnregisterClassW(const u16 *n, HANDLE i) { (void)n; (void)i; return 1; }
API BOOL GetClassInfoA(HANDLE i, const char *n, WNDCLASSA *c) { (void)i; Class *k = find_class(n); if (!k) return 0; memset(c, 0, sizeof *c); c->proc = k->proc; c->style = k->style; c->bg = k->bg; c->name = n; return 1; }

API LRESULT SendMessageA(HWND h, u32 m, u64 w, i64 l) { Win *x = win_of(h); return x && x->proc ? x->proc(h, m, w, l) : 0; }
API LRESULT SendMessageW(HWND h, u32 m, u64 w, i64 l) { return SendMessageA(h, m, w, l); }
API LRESULT CallWindowProcA(WNDPROC p, HWND h, u32 m, u64 w, i64 l) { return p ? p(h, m, w, l) : 0; }
API LRESULT CallWindowProcW(WNDPROC p, HWND h, u32 m, u64 w, i64 l) { return CallWindowProcA(p, h, m, w, l); }

typedef struct { void *params; HANDLE inst; void *menu; HWND parent; int cy, cx, y, x; long style; const char *name, *cls; u32 exstyle; } CREATESTRUCTA;

API BOOL DestroyWindow(HWND h);
API BOOL ShowWindow(HWND h, int cmd);
API HWND CreateWindowExA(u32 ex, const char *cls, const char *title, u32 style, int x, int y, int w, int h, HWND parent, void *menu, HANDLE inst, void *param) {
    Class *c = find_class(cls);
    if (!c) { SetLastError(1407); return NULL; }
    Win *slot = NULL;
    for (int i = 0; i < 1024; i++) if (!wins[i].used) { slot = &wins[i]; break; }
    if (!slot) return NULL;
    u64 p[10] = {ex, style, (u64)(i64)x, (u64)(i64)y, (u64)(i64)w, (u64)(i64)h, (u64)parent, (u64)menu, (u64)c->name, (u64)title};
    u64 hwnd = hc(32, (u64)p, 0, 0, 0);
    if (!hwnd) return NULL;
    memset(slot, 0, sizeof *slot);
    slot->used = 1; slot->hwnd = hwnd; slot->proc = c->proc; slot->cls = (int)(c - classes);
    HWND hw = (HWND)hwnd;
    CREATESTRUCTA cs = {param, inst, menu, parent, h, w, y, x, (long)style, title, c->name, ex};
    if (!SendMessageA(hw, WM_NCCREATE, 0, (i64)&cs)) { DestroyWindow(hw); return NULL; }
    if (SendMessageA(hw, WM_CREATE, 0, (i64)&cs) == -1) { DestroyWindow(hw); return NULL; }
    RECT r;
    hc(43, hwnd, (u64)&r, 0, 0);
    SendMessageA(hw, WM_SIZE, 0, (i64)((u32)r.r | (u32)r.b << 16));
    if (style & WS_VISIBLE) ShowWindow(hw, 1);
    return hw;
}
API HWND CreateWindowExW(u32 ex, const u16 *cls, const u16 *title, u32 style, int x, int y, int w, int h, HWND parent, void *menu, HANDLE inst, void *param) {
    char c[64], t[512];
    return CreateWindowExA(ex, w2a(cls, c, 64), title ? w2a(title, t, 512) : NULL, style, x, y, w, h, parent, menu, inst, param);
}
API BOOL DestroyWindow(HWND h) {
    Win *x = win_of(h);
    if (!x) return 0;
    SendMessageA(h, WM_DESTROY, 0, 0);
    for (int i = 0; i < 1024; i++)
        if (wins[i].used && hc(53, wins[i].hwnd, 0, 0, 0) == (u64)h) DestroyWindow((HWND)wins[i].hwnd);
    SendMessageA(h, WM_NCDESTROY, 0, 0);
    hc(33, (u64)h, 0, 0, 0);
    x->used = 0;
    return 1;
}
API BOOL IsWindow(HWND h) { return win_of(h) != NULL; }
API BOOL IsWindowVisible(HWND h) { return (hc(55, (u64)h, 0, ~0ull, 0) & WS_VISIBLE) || win_of(h) != NULL; }
API BOOL ShowWindow(HWND h, int cmd) {
    BOOL was = (BOOL)hc(37, (u64)h, cmd != 0, 0, 0);
    if (cmd && !was) SendMessageA(h, WM_SHOWWINDOW, 1, 0);
    return was;
}
API BOOL UpdateWindow(HWND h) { return win_of(h) ? (SendMessageA(h, WM_PAINT, 0, 0), 1) : 0; }
API BOOL InvalidateRect(HWND h, const RECT *r, BOOL erase) { (void)r; hc(38, (u64)h, erase, 0, 0); return 1; }
API BOOL ValidateRect(HWND h, const RECT *r) { (void)r; hc(40, (u64)h, 0, 0, 0); return 1; }
API BOOL RedrawWindow(HWND h, const RECT *r, void *rgn, u32 f) { (void)rgn; (void)f; return InvalidateRect(h, r, 1); }
API HDC BeginPaint(HWND h, PAINTSTRUCT *ps) {
    HDC dc = (HDC)hc(39, (u64)h, (u64)ps, 0, 0);
    if (ps->fErase) ps->fErase = !SendMessageA(h, WM_ERASEBKGND, (u64)dc, 0);
    return dc;
}
API BOOL EndPaint(HWND h, const PAINTSTRUCT *ps) { hc(42, (u64)ps->hdc, 0, 0, 0); (void)h; return 1; }
API HDC GetDC(HWND h) { return (HDC)hc(41, (u64)h, 0, 0, 0); }
API HDC GetWindowDC(HWND h) { return GetDC(h); }
API int ReleaseDC(HWND h, HDC dc) { (void)h; hc(42, (u64)dc, 0, 0, 0); return 1; }
API BOOL GetClientRect(HWND h, RECT *r) { return (BOOL)hc(43, (u64)h, (u64)r, 0, 0); }
API BOOL GetWindowRect(HWND h, RECT *r) { return (BOOL)hc(43, (u64)h, (u64)r, 1, 0); }
API BOOL ClientToScreen(HWND h, POINT *p) { u64 o = hc(57, (u64)h, 0, 0, 0); p->x += (int)(u32)o; p->y += (int)(o >> 32); return 1; }
API BOOL ScreenToClient(HWND h, POINT *p) { u64 o = hc(57, (u64)h, 0, 0, 0); p->x -= (int)(u32)o; p->y -= (int)(o >> 32); return 1; }
API BOOL SetWindowTextA(HWND h, const char *t) { return (BOOL)SendMessageA(h, WM_SETTEXT, 0, (i64)t); }
API BOOL SetWindowTextW(HWND h, const u16 *t) { char b[512]; return SetWindowTextA(h, w2a(t, b, 512)); }
API int GetWindowTextA(HWND h, char *b, int n) { return (int)SendMessageA(h, WM_GETTEXT, n, (i64)b); }
API int GetWindowTextW(HWND h, u16 *b, int n) { char a[512]; int k = GetWindowTextA(h, a, 512); return MultiByteToWideChar(65001, 0, a, k + 1, b, n) - 1; }
API int GetWindowTextLengthA(HWND h) { return (int)SendMessageA(h, WM_GETTEXTLENGTH, 0, 0); }
API BOOL MoveWindow(HWND h, int x, int y, int w, int hh, BOOL rp) { (void)rp; return (BOOL)hc(46, (u64)h, (u32)x | (u64)(u32)y << 32, (u32)w | (u64)(u32)hh << 32, 0); }
API BOOL SetWindowPos(HWND h, HWND after, int x, int y, int w, int hh, u32 f) {
    (void)after;
    if ((f & 3) != 3) hc(46, (u64)h, (u32)x | (u64)(u32)y << 32, (u32)w | (u64)(u32)hh << 32, f & 3);
    if (f & 0x40) ShowWindow(h, 1);
    if (f & 0x80) ShowWindow(h, 0);
    return 1;
}
API HWND GetParent(HWND h) { return (HWND)hc(53, (u64)h, 0, 0, 0); }
API HWND GetDlgItem(HWND h, int id) { return (HWND)hc(58, (u64)h, (u64)id, 0, 0); }
API BOOL SetDlgItemTextA(HWND h, int id, const char *t) { return SetWindowTextA(GetDlgItem(h, id), t); }
API u32 GetDlgItemTextA(HWND h, int id, char *b, int n) { return (u32)GetWindowTextA(GetDlgItem(h, id), b, n); }
API HWND SetFocus(HWND h) { return (HWND)hc(52, (u64)h, 0, 0, 0); }
API HWND GetFocus(void) { u64 f = hc(52, 0, 0, 0, 0); hc(52, f, 0, 0, 0); return (HWND)f; }
API HWND GetActiveWindow(void) { return GetFocus(); }
API HWND GetForegroundWindow(void) { return GetFocus(); }
API BOOL SetForegroundWindow(HWND h) { SetFocus(h); return 1; }
API HWND SetActiveWindow(HWND h) { return SetFocus(h); }
API BOOL BringWindowToTop(HWND h) { (void)h; return 1; }
API HWND SetCapture(HWND h) { return (HWND)hc(54, (u64)h, 0, 0, 0); }
API BOOL ReleaseCapture(void) { hc(54, 0, 0, 0, 0); return 1; }
API HWND GetCapture(void) { u64 c = hc(54, 0, 0, 0, 0); hc(54, c, 0, 0, 0); return (HWND)c; }
API HWND GetDesktopWindow(void) { return (HWND)0x10000; }
API HWND FindWindowA(const char *c, const char *t) { (void)c; (void)t; return NULL; }
API BOOL EnableWindow(HWND h, BOOL e) { (void)h; (void)e; return 0; }
API BOOL IsWindowEnabled(HWND h) { return IsWindow(h); }
API BOOL IsIconic(HWND h) { (void)h; return 0; }
API BOOL IsZoomed(HWND h) { (void)h; return 0; }

API i64 GetWindowLongPtrA(HWND h, int i) {
    Win *x = win_of(h);
    if (!x) return 0;
    switch (i) {
        case -4: return (i64)x->proc;
        case -21: return x->userdata;
        case -16: return (i64)hc(55, (u64)h, 0, ~0ull, 0);
        case -20: return (i64)hc(55, (u64)h, 1, ~0ull, 0);
        case -12: return (i64)hc(55, (u64)h, 2, ~0ull, 0);
        case -6: return (i64)GetModuleHandleA(NULL);
        default: return i >= 0 && i + 8 <= 64 ? *(i64 *)(x->extra + i) : 0;
    }
}
API i64 SetWindowLongPtrA(HWND h, int i, i64 v) {
    Win *x = win_of(h);
    if (!x) return 0;
    i64 old = GetWindowLongPtrA(h, i);
    switch (i) {
        case -4: x->proc = (WNDPROC)v; break;
        case -21: x->userdata = v; break;
        case -16: hc(55, (u64)h, 0, (u64)v, 0); InvalidateRect(h, NULL, 1); break;
        case -20: hc(55, (u64)h, 1, (u64)v, 0); break;
        case -12: hc(55, (u64)h, 2, (u64)v, 0); break;
        default: if (i >= 0 && i + 8 <= 64) *(i64 *)(x->extra + i) = v;
    }
    return old;
}
API i64 GetWindowLongPtrW(HWND h, int i) { return GetWindowLongPtrA(h, i); }
API i64 SetWindowLongPtrW(HWND h, int i, i64 v) { return SetWindowLongPtrA(h, i, v); }
API long GetWindowLongA(HWND h, int i) { return (long)GetWindowLongPtrA(h, i); }
API long SetWindowLongA(HWND h, int i, long v) { return (long)SetWindowLongPtrA(h, i, v); }
API long GetWindowLongW(HWND h, int i) { return GetWindowLongA(h, i); }
API long SetWindowLongW(HWND h, int i, long v) { return SetWindowLongA(h, i, v); }

API BOOL AdjustWindowRectEx(RECT *r, u32 style, BOOL menu, u32 ex) {
    (void)menu; (void)ex;
    if (style & (WS_CAPTION | 0x00800000 | 0x00040000 | 0x00400000)) { r->l -= 2; r->t -= 2; r->r += 2; r->b += 2; }
    if ((style & WS_CAPTION) == WS_CAPTION) r->t -= 22;
    return 1;
}
API BOOL AdjustWindowRect(RECT *r, u32 style, BOOL menu) { return AdjustWindowRectEx(r, style, menu, 0); }

/* ---------------------------------------------------------------- messages */
typedef void (*TIMERPROC)(HWND, u32, u64, u32);
static struct { u64 hwnd, id; TIMERPROC proc; } timer_procs[64];
static u64 next_timer_id = 0x7000;

API BOOL GetMessageA(MSG *m, HWND h, u32 f, u32 l) {
    (void)f; (void)l;
    while (!hc(34, (u64)m, (u64)h, 1, 0)) hc(35, 0, 0, 0, 0);
    return m->message != WM_QUIT;
}
API BOOL GetMessageW(MSG *m, HWND h, u32 f, u32 l) { return GetMessageA(m, h, f, l); }
API BOOL PeekMessageA(MSG *m, HWND h, u32 f, u32 l, u32 rm) { (void)f; (void)l; return (BOOL)hc(34, (u64)m, (u64)h, rm & 1, 0); }
API BOOL PeekMessageW(MSG *m, HWND h, u32 f, u32 l, u32 rm) { return PeekMessageA(m, h, f, l, rm); }
API BOOL WaitMessage(void) { MSG m; while (!hc(34, (u64)&m, 0, 0, 0)) hc(35, 0, 0, 0, 0); return 1; }
API u32 MsgWaitForMultipleObjects(u32 n, void *h, BOOL all, u32 ms, u32 mask) { (void)h; (void)all; (void)mask; if (ms) WaitMessage(); return n; }
API BOOL TranslateMessage(const MSG *m) { (void)m; return 0; } /* the host already posts WM_CHAR */
API LRESULT DispatchMessageA(const MSG *m) {
    if (m->message == WM_TIMER)
        for (int i = 0; i < 64; i++)
            if (timer_procs[i].proc && timer_procs[i].hwnd == (u64)m->hwnd && timer_procs[i].id == m->wParam) {
                timer_procs[i].proc(m->hwnd, WM_TIMER, m->wParam, m->time);
                return 0;
            }
    return SendMessageA(m->hwnd, m->message, m->wParam, m->lParam);
}
API LRESULT DispatchMessageW(const MSG *m) { return DispatchMessageA(m); }
API BOOL PostMessageA(HWND h, u32 m, u64 w, i64 l) { return (BOOL)hc(36, (u64)h, m, w, (u64)l); }
API BOOL PostMessageW(HWND h, u32 m, u64 w, i64 l) { return PostMessageA(h, m, w, l); }
API void PostQuitMessage(int code) { hc(36, 0, WM_QUIT, (u64)(i64)code, 0); }
API u64 SetTimer(HWND h, u64 id, u32 ms, TIMERPROC p) {
    if (!h && !id) id = next_timer_id++;
    if (p) for (int i = 0; i < 64; i++) if (!timer_procs[i].proc || (timer_procs[i].hwnd == (u64)h && timer_procs[i].id == id)) {
        timer_procs[i].hwnd = (u64)h; timer_procs[i].id = id; timer_procs[i].proc = p; break;
    }
    return hc(47, (u64)h, id, ms, 0);
}
API BOOL KillTimer(HWND h, u64 id) {
    for (int i = 0; i < 64; i++) if (timer_procs[i].hwnd == (u64)h && timer_procs[i].id == id) timer_procs[i].proc = NULL;
    return (BOOL)hc(47, (u64)h, id, ~0ull, 0);
}
API u32 RegisterWindowMessageA(const char *s) { (void)s; static u32 n = 0xC100; return n++; }
API u32 RegisterWindowMessageW(const u16 *s) { (void)s; return RegisterWindowMessageA(NULL); }
API int MessageBoxA(HWND h, const char *text, const char *cap, u32 type) {
    (void)h;
    u64 r;
    /* like Windows, keep handling other messages (painting, timers) while
       the message box is up; WM_QUIT is put back for the caller's loop */
    while (!(r = hc(51, (u64)(text ? text : ""), (u64)(cap ? cap : "Error"), type, 0))) {
        MSG m;
        if (hc(34, (u64)&m, 0, 1, 0)) {
            if (m.message == WM_QUIT) { PostQuitMessage((int)m.wParam); hc(35, 0, 0, 0, 0); continue; }
            DispatchMessageA(&m);
        } else {
            hc(35, 0, 0, 0, 0);
        }
    }
    return (int)r;
}
API int MessageBoxW(HWND h, const u16 *text, const u16 *cap, u32 type) {
    char t[1024], c[256];
    return MessageBoxA(h, text ? w2a(text, t, 1024) : NULL, cap ? w2a(cap, c, 256) : NULL, type);
}
API int MessageBoxExA(HWND h, const char *t, const char *c, u32 ty, u16 l) { (void)l; return MessageBoxA(h, t, c, ty); }
API void MessageBeep(u32 t) { (void)t; }

API LRESULT DefWindowProcA(HWND h, u32 m, u64 w, i64 l) {
    switch (m) {
        case WM_NCCREATE: return 1;
        case WM_CLOSE: DestroyWindow(h); return 0;
        case WM_ERASEBKGND: {
            Win *x = win_of(h);
            u64 bg = x ? classes[x->cls].bg : 0;
            if (!bg) return 0;
            RECT r;
            GetClientRect(h, &r);
            GDI(G_FILLRECT, w, (u64)&r, bg);
            return 1;
        }
        case WM_PAINT: { PAINTSTRUCT ps; BeginPaint(h, &ps); EndPaint(h, &ps); return 0; }
        case WM_SETTEXT: hc(44, (u64)h, (u64)(l ? (const char *)l : ""), 0, 0); return 1;
        case WM_GETTEXT: return (LRESULT)hc(45, (u64)h, (u64)l, w, 0);
        case WM_GETTEXTLENGTH: return (LRESULT)hc(45, (u64)h, 0, 0, 0);
        default: return 0;
    }
}
API LRESULT DefWindowProcW(HWND h, u32 m, u64 w, i64 l) {
    if (m == WM_SETTEXT && l) { char b[512]; return DefWindowProcA(h, m, w, (i64)w2a((const u16 *)l, b, 512)); }
    return DefWindowProcA(h, m, w, l);
}

/* ---------------------------------------------------------------- misc USER32 */
API int GetSystemMetrics(int i) { return (int)hc(48, (u64)i, 0, 0, 0); }
API short GetAsyncKeyState(int vk) { return (short)hc(49, (u64)vk, 0, 0, 0); }
API short GetKeyState(int vk) { return (short)hc(49, (u64)vk, 0, 0, 0); }
API BOOL GetCursorPos(POINT *p) { return (BOOL)hc(50, (u64)p, 0, 0, 0); }
API BOOL SetCursorPos(int x, int y) { (void)x; (void)y; return 1; }
API HANDLE LoadCursorA(HANDLE i, const char *n) { (void)i; (void)n; return (HANDLE)1; }
API HANDLE LoadCursorW(HANDLE i, const u16 *n) { (void)i; (void)n; return (HANDLE)1; }
API HANDLE LoadIconA(HANDLE i, const char *n) { (void)i; (void)n; return (HANDLE)2; }
API HANDLE LoadIconW(HANDLE i, const u16 *n) { (void)i; (void)n; return (HANDLE)2; }
API HANDLE SetCursor(HANDLE c) { (void)c; return (HANDLE)1; }
API int ShowCursor(BOOL s) { static int n; n += s ? 1 : -1; return n; }
API HANDLE LoadImageA(HANDLE i, const char *n, u32 t, int w, int h, u32 f) { (void)i; (void)n; (void)t; (void)w; (void)h; (void)f; return (HANDLE)3; }
API u32 GetSysColor(int i) {
    static const u32 c[] = {0xc0c0c0, 0x808000, 0x800000, 0x808080, 0xc0c0c0, 0xffffff, 0, 0, 0, 0xffffff, 0xc0c0c0, 0xc0c0c0, 0x808080,
                            0x800000, 0xffffff, 0xc0c0c0, 0x808080, 0x808080, 0, 0xc0c0c0, 0xffffff, 0x404040, 0xc0c0c0, 0, 0xe1ffff};
    return i >= 0 && i < 25 ? c[i] : 0xc0c0c0;
}
API HANDLE GetSysColorBrush(int i) { return (HANDLE)(u64)(i + 1); }
API BOOL SystemParametersInfoA(u32 a, u32 b, void *p, u32 f) { (void)a; (void)b; (void)f; if (p) { RECT *r = p; r->l = 0; r->t = 0; r->r = 800; r->b = 600; } return 1; }
API u32 GetDoubleClickTime(void) { return 500; }
API int FillRect(HDC dc, const RECT *r, HANDLE b);
API int FrameRect(HDC dc, const RECT *r, HANDLE b);

/* ---------------------------------------------------------------- GDI32 */
API HANDLE GetStockObject(int i) { return (HANDLE)GDI(G_STOCK, (u64)i); }
API HANDLE CreatePen(int style, int w, u32 c) { return (HANDLE)GDI(G_PEN, (u64)style, (u64)w, c); }
API HANDLE CreateSolidBrush(u32 c) { return (HANDLE)GDI(G_BRUSH, c); }
API HANDLE CreateBrushIndirect(const u32 *lb) { return lb[0] == 1 ? GetStockObject(5) : CreateSolidBrush(lb[1]); }
API HANDLE CreateHatchBrush(int s, u32 c) { (void)s; return CreateSolidBrush(c); }
API HANDLE CreateFontA(int h, int w, int e, int o, int weight, u32 it, u32 un, u32 st, u32 cs, u32 op, u32 cp, u32 q, u32 pf, const char *face) {
    (void)w; (void)e; (void)o; (void)it; (void)un; (void)st; (void)cs; (void)op; (void)cp; (void)q; (void)pf; (void)face;
    return (HANDLE)GDI(G_FONT, (u64)(i64)h, (u64)weight);
}
API HANDLE CreateFontW(int h, int w, int e, int o, int weight, u32 it, u32 un, u32 st, u32 cs, u32 op, u32 cp, u32 q, u32 pf, const u16 *face) {
    (void)face; return CreateFontA(h, w, e, o, weight, it, un, st, cs, op, cp, q, pf, NULL);
}
API HANDLE CreateFontIndirectA(const int *lf) { return (HANDLE)GDI(G_FONT, (u64)(i64)lf[0], (u64)(i64)lf[4]); }
API HANDLE CreateFontIndirectW(const int *lf) { return CreateFontIndirectA(lf); }
API HANDLE SelectObject(HDC dc, HANDLE o) { return (HANDLE)GDI(G_SELECT, (u64)dc, (u64)o); }
API BOOL DeleteObject(HANDLE o) { return (BOOL)GDI(G_DELETE, (u64)o); }
API u32 SetTextColor(HDC dc, u32 c) { return (u32)GDI(G_TEXTCOLOR, (u64)dc, c); }
API u32 SetBkColor(HDC dc, u32 c) { return (u32)GDI(G_BKCOLOR, (u64)dc, c); }
API int SetBkMode(HDC dc, int m) { return (int)GDI(G_BKMODE, (u64)dc, (u64)m); }
API u32 SetTextAlign(HDC dc, u32 a) { (void)dc; (void)a; return 0; }
API int SetROP2(HDC dc, int r) { (void)dc; (void)r; return 13; }
API int SetStretchBltMode(HDC dc, int m) { (void)dc; (void)m; return 1; }
API int SetMapMode(HDC dc, int m) { (void)dc; (void)m; return 1; }
API int SaveDC(HDC dc) { (void)dc; return 1; }
API BOOL RestoreDC(HDC dc, int n) { (void)dc; (void)n; return 1; }
API int IntersectClipRect(HDC dc, int l, int t, int r, int b) { (void)dc; (void)l; (void)t; (void)r; (void)b; return 2; }
API int SelectClipRgn(HDC dc, HANDLE r) { (void)dc; (void)r; return 2; }
API HANDLE CreateRectRgn(int l, int t, int r, int b) { (void)l; (void)t; (void)r; (void)b; return (HANDLE)0x1f00; }
API BOOL GdiFlush(void) { return 1; }
API BOOL MoveToEx(HDC dc, int x, int y, POINT *old) { return (BOOL)GDI(G_MOVETO, (u64)dc, (u64)(i64)x, (u64)(i64)y, (u64)old); }
API BOOL LineTo(HDC dc, int x, int y) { return (BOOL)GDI(G_LINETO, (u64)dc, (u64)(i64)x, (u64)(i64)y); }
API BOOL Rectangle(HDC dc, int l, int t, int r, int b) { return (BOOL)GDI(G_RECT, (u64)dc, (u64)(i64)l, (u64)(i64)t, (u64)(i64)r, (u64)(i64)b); }
API BOOL RoundRect(HDC dc, int l, int t, int r, int b, int w, int h) { (void)w; (void)h; return Rectangle(dc, l, t, r, b); }
API BOOL Ellipse(HDC dc, int l, int t, int r, int b) { return (BOOL)GDI(G_ELLIPSE, (u64)dc, (u64)(i64)l, (u64)(i64)t, (u64)(i64)r, (u64)(i64)b); }
API int FillRect(HDC dc, const RECT *r, HANDLE b) { return (int)GDI(G_FILLRECT, (u64)dc, (u64)r, (u64)b); }
API int FrameRect(HDC dc, const RECT *r, HANDLE b) { return (int)GDI(G_FRAMERECT, (u64)dc, (u64)r, (u64)b); }
API BOOL InvertRect(HDC dc, const RECT *r) { return (BOOL)GDI(G_PATBLT, (u64)dc, (u64)(i64)r->l, (u64)(i64)r->t, (u64)(i64)(r->r - r->l), (u64)(i64)(r->b - r->t), 0x550009); }
API BOOL TextOutA(HDC dc, int x, int y, const char *s, int n) { return (BOOL)GDI(G_TEXTOUT, (u64)dc, (u64)(i64)x, (u64)(i64)y, (u64)s, (u64)n); }
API BOOL TextOutW(HDC dc, int x, int y, const u16 *s, int n) { char b[1024]; int k = WideCharToMultiByte(65001, 0, s, n, b, 1023, NULL, NULL); return TextOutA(dc, x, y, b, k); }
API BOOL ExtTextOutA(HDC dc, int x, int y, u32 o, const RECT *r, const char *s, u32 n, const int *dx) { (void)o; (void)r; (void)dx; return TextOutA(dc, x, y, s, (int)n); }
API int DrawTextA(HDC dc, const char *s, int n, RECT *r, u32 f) { if (n < 0) n = (int)strlen(s); return (int)GDI(G_DRAWTEXT, (u64)dc, (u64)s, (u64)n, (u64)r, f); }
API int DrawTextW(HDC dc, const u16 *s, int n, RECT *r, u32 f) { char b[2048]; int k = WideCharToMultiByte(65001, 0, s, wlen(s, n), b, 2047, NULL, NULL); return DrawTextA(dc, b, k, r, f); }
API BOOL GetTextExtentPoint32A(HDC dc, const char *s, int n, int *sz) { return (BOOL)GDI(G_EXTENT, (u64)dc, (u64)s, (u64)n, (u64)sz); }
API BOOL GetTextExtentPoint32W(HDC dc, const u16 *s, int n, int *sz) { char b[1024]; int k = WideCharToMultiByte(65001, 0, s, n, b, 1023, NULL, NULL); return GetTextExtentPoint32A(dc, b, k, sz); }
API BOOL GetTextExtentPointA(HDC dc, const char *s, int n, int *sz) { return GetTextExtentPoint32A(dc, s, n, sz); }
API BOOL GetTextMetricsA(HDC dc, void *tm) { return (BOOL)GDI(G_TEXTMETRICS, (u64)dc, (u64)tm); }
API BOOL GetTextMetricsW(HDC dc, void *tm) { u8 a[56]; GetTextMetricsA(dc, a); memset(tm, 0, 60); memcpy(tm, a, 44); return 1; }
API u32 SetPixel(HDC dc, int x, int y, u32 c) { return (u32)GDI(G_SETPIXEL, (u64)dc, (u64)(i64)x, (u64)(i64)y, c); }
API BOOL SetPixelV(HDC dc, int x, int y, u32 c) { SetPixel(dc, x, y, c); return 1; }
API u32 GetPixel(HDC dc, int x, int y) { return (u32)GDI(G_GETPIXEL, (u64)dc, (u64)(i64)x, (u64)(i64)y); }
API HDC CreateCompatibleDC(HDC dc) { return (HDC)GDI(G_MEMDC, (u64)dc); }
API BOOL DeleteDC(HDC dc) { return (BOOL)GDI(G_DELDC, (u64)dc); }
API HANDLE CreateCompatibleBitmap(HDC dc, int w, int h) { return (HANDLE)GDI(G_COMPATBMP, (u64)dc, (u64)(i64)w, (u64)(i64)h); }
API HANDLE CreateBitmap(int w, int h, u32 p, u32 b, const void *bits) { (void)p; (void)b; (void)bits; return CreateCompatibleBitmap(NULL, w, h); }
API HANDLE CreateDIBSection(HDC dc, const void *bmi, u32 usage, void **bits, HANDLE sec, u32 off) {
    (void)usage; (void)sec; (void)off;
    return (HANDLE)GDI(G_DIBSECTION, (u64)dc, (u64)bmi, (u64)bits);
}
API BOOL BitBlt(HDC d, int x, int y, int w, int h, HDC s, int sx, int sy, u32 rop) {
    return (BOOL)GDI(G_BITBLT, (u64)d, (u64)(i64)x, (u64)(i64)y, (u64)(i64)w, (u64)(i64)h, (u64)s, (u64)(i64)sx, (u64)(i64)sy, rop);
}
API BOOL StretchBlt(HDC d, int x, int y, int w, int h, HDC s, int sx, int sy, int sw, int sh, u32 rop) {
    return (BOOL)GDI(G_STRETCHBLT, (u64)d, (u64)(i64)x, (u64)(i64)y, (u64)(i64)w, (u64)(i64)h, (u64)s, (u64)(i64)sx, (u64)(i64)sy, (u64)(i64)sw, (u64)(i64)sh, rop);
}
API int StretchDIBits(HDC d, int x, int y, int w, int h, int sx, int sy, int sw, int sh, const void *bits, const void *bmi, u32 usage, u32 rop) {
    return (int)GDI(G_STRETCHDIB, (u64)d, (u64)(i64)x, (u64)(i64)y, (u64)(i64)w, (u64)(i64)h, (u64)(i64)sx, (u64)(i64)sy, (u64)(i64)sw, (u64)(i64)sh, (u64)bits, (u64)bmi, usage, rop);
}
API int SetDIBitsToDevice(HDC d, int x, int y, u32 w, u32 h, int sx, int sy, u32 start, u32 lines, const void *bits, const void *bmi, u32 usage) {
    (void)start; (void)lines;
    return StretchDIBits(d, x, y, (int)w, (int)h, sx, sy, (int)w, (int)h, bits, bmi, usage, 0xCC0020);
}
API BOOL PatBlt(HDC dc, int x, int y, int w, int h, u32 rop) { return (BOOL)GDI(G_PATBLT, (u64)dc, (u64)(i64)x, (u64)(i64)y, (u64)(i64)w, (u64)(i64)h, rop); }
API BOOL Polygon(HDC dc, const POINT *p, int n) { return (BOOL)GDI(G_POLYGON, (u64)dc, (u64)p, (u64)n); }
API BOOL Polyline(HDC dc, const POINT *p, int n) { return (BOOL)GDI(G_POLYLINE, (u64)dc, (u64)p, (u64)n); }
API int GetObjectA(HANDLE o, int n, void *buf) { return (int)GDI(G_GETOBJECT, (u64)o, (u64)n, (u64)buf); }
API int GetObjectW(HANDLE o, int n, void *buf) { return GetObjectA(o, n, buf); }
API int GetDeviceCaps(HDC dc, int i) { return (int)GDI(G_DEVCAPS, (u64)dc, (u64)i); }

/* ---------------------------------------------------------------- built-in controls */
#define BTN_PRESSED(x) ((x)->extra[60])
static LRESULT button_proc(HWND h, u32 m, u64 w, i64 l) {
    Win *x = win_of(h);
    switch (m) {
        case WM_PAINT: {
            PAINTSTRUCT ps;
            HDC dc = BeginPaint(h, &ps);
            RECT r;
            GetClientRect(h, &r);
            FillRect(dc, &r, GetSysColorBrush(15));
            int down = x && BTN_PRESSED(x);
            HANDLE light = CreatePen(0, 1, down ? 0x808080 : 0xffffff), dark = CreatePen(0, 1, down ? 0xffffff : 0x404040);
            HANDLE old = SelectObject(dc, light);
            MoveToEx(dc, 0, r.b - 1, NULL); LineTo(dc, 0, 0); LineTo(dc, r.r - 1, 0);
            SelectObject(dc, dark);
            LineTo(dc, r.r - 1, r.b - 1); LineTo(dc, -1, r.b - 1);
            SelectObject(dc, old);
            DeleteObject(light); DeleteObject(dark);
            char t[256];
            GetWindowTextA(h, t, 256);
            SetBkMode(dc, 1);
            SetTextColor(dc, 0);
            if (down) { r.l += 1; r.t += 1; r.r += 1; r.b += 1; }
            DrawTextA(dc, t, -1, &r, 0x25);
            EndPaint(h, &ps);
            return 0;
        }
        case WM_LBUTTONDOWN:
            if (x) BTN_PRESSED(x) = 1;
            SetCapture(h);
            InvalidateRect(h, NULL, 1);
            return 0;
        case WM_LBUTTONUP: {
            int was = x && BTN_PRESSED(x);
            if (x) BTN_PRESSED(x) = 0;
            ReleaseCapture();
            InvalidateRect(h, NULL, 1);
            RECT r;
            GetClientRect(h, &r);
            int px = (short)(l & 0xffff), py = (short)((l >> 16) & 0xffff);
            if (was && px >= 0 && py >= 0 && px < r.r && py < r.b) {
                u64 id = (u64)GetWindowLongPtrA(h, -12);
                SendMessageA(GetParent(h), WM_COMMAND, id & 0xffff, (i64)h); /* BN_CLICKED = 0 */
            }
            return 0;
        }
        case WM_SETTEXT: DefWindowProcA(h, m, w, l); InvalidateRect(h, NULL, 1); return 1;
    }
    return DefWindowProcA(h, m, w, l);
}
static LRESULT static_proc(HWND h, u32 m, u64 w, i64 l) {
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(h, &ps);
        RECT r;
        GetClientRect(h, &r);
        FillRect(dc, &r, GetSysColorBrush(15));
        char t[1024];
        GetWindowTextA(h, t, 1024);
        SetBkMode(dc, 1);
        SetTextColor(dc, 0);
        u32 style = (u32)GetWindowLongPtrA(h, -16);
        DrawTextA(dc, t, -1, &r, 0x10 | ((style & 3) == 1 ? 1 : (style & 3) == 2 ? 2 : 0));
        EndPaint(h, &ps);
        return 0;
    }
    if (m == WM_SETTEXT) { DefWindowProcA(h, m, w, l); InvalidateRect(h, NULL, 1); return 1; }
    return DefWindowProcA(h, m, w, l);
}
static void gui_init(void) {
    add_class("BUTTON", button_proc, 0, 0, 16);
    add_class("STATIC", static_proc, 0, 0, 16);
}

/* Pixel formats and SwapBuffers for OpenGL windows: one format (32-bit
   RGBA, 24-bit depth, 8-bit stencil, double buffered); presenting asks the
   host, which says how long to wait for the next frame (swap interval). */
API int ChoosePixelFormat(HDC dc, const void *pfd) { (void)dc; (void)pfd; return 1; }
API BOOL SetPixelFormat(HDC dc, int f, const void *pfd) { (void)dc; (void)pfd; return f == 1; }
API int GetPixelFormat(HDC dc) { (void)dc; return 1; }
API int DescribePixelFormat(HDC dc, int f, u32 n, void *out) {
    (void)dc; (void)f;
    if (out && n >= 40) {
        u8 *p = out; memset(p, 0, 40);
        *(u16 *)p = 40; *(u16 *)(p + 2) = 1;
        *(u32 *)(p + 4) = 0x4 | 0x20 | 0x1; /* DRAW_TO_WINDOW | SUPPORT_OPENGL | DOUBLEBUFFER */
        p[8] = 0; p[9] = 32;                 /* RGBA, 32 colour bits */
        p[10] = 8; p[11] = 16; p[12] = 8; p[13] = 8; p[14] = 8; p[15] = 0; p[16] = 8; p[17] = 24;
        p[23] = 24; p[24] = 8;               /* depth, stencil */
    }
    return 1;
}
API BOOL SwapBuffers(HDC dc) {
    u64 wait_ns = hc(121, (u64)dc, 0, 0, 0);
    if (wait_ns >= 1000000) Sleep((u32)(wait_ns / 1000000));
    return 1;
}
