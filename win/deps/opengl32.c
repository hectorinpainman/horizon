/* HORIZON's opengl32.dll: WGL plus OpenGL 3.3 (core) calls, forwarded to
   the page's WebGL2 through the host (hypercall 120). Original code; loaded
   on demand from vendor/deps. */
#include "common.h"
typedef struct { u32 id, n; u64 a[16]; u64 bp[4], bl[4]; u32 bdir, nb; } HZGLP;
static u64 hz_glcall(HZGLP *p) { return hc(120, (u64)p, 0, 0, 0); }
static u64 hz_fbits(float f) { u32 u; memcpy(&u, &f, 4); return u; }
static u64 hz_dbits(double d) { u64 u; memcpy(&u, &d, 8); return u; }
static u64 hz_strlen(const char *s) { u64 n = 0; while (s[n]) n++; return n; }
static int unpack_align = 4, pack_align = 4;
static u64 hz_comp(unsigned f) {
    switch (f) {
    case 0x1903: case 0x1906: case 0x1909: case 0x1902: case 0x84F9: case 0x8D94: case 0x1901: return 1;
    case 0x8227: case 0x190A: case 0x8228: return 2;
    case 0x1907: case 0x80E0: case 0x8D98: return 3;
    default: return 4;
    }
}
static u64 hz_bpp(unsigned format, unsigned type) {
    switch (type) {
    case 0x1400: case 0x1401: return hz_comp(format);
    case 0x1402: case 0x1403: case 0x140B: return 2 * hz_comp(format);
    case 0x8363: case 0x8033: case 0x8034: case 0x8364: case 0x8365: case 0x8366: return 2;
    case 0x8DAD: return 8;
    case 0x8035: case 0x8367: case 0x8368: case 0x84FA: case 0x8C3B: case 0x8C3E: return 4;
    default: return 4 * hz_comp(format); /* int, unsigned int, float */
    }
}
/* bytes of a w*h*d image in client memory (unpack alignment) */
static u64 hz_tex_a(int w, int h, int d, unsigned format, unsigned type, int align) {
    if (w <= 0 || h <= 0 || d <= 0) return 0;
    u64 px = hz_bpp(format, type), row = ((u64)w * px + align - 1) / align * align;
    return row * ((u64)h * d - 1) + (u64)w * px;
}
#define hz_tex(w, h, d, f, t) hz_tex_a(w, h, d, f, t, unpack_align)
#define hz_texp(w, h, d, f, t) hz_tex_a(w, h, d, f, t, pack_align)
#include "opengl32_gen.h"
#undef hz_tex

API void glPixelStorei(unsigned p, int v) {
    if (p == 0x0CF5) unpack_align = v; /* GL_UNPACK_ALIGNMENT */
    if (p == 0x0D05) pack_align = v;   /* GL_PACK_ALIGNMENT */
    hzPixelStorei(p, v);
}
API void glShaderSource(unsigned sh, int count, const char *const *str, const int *len) {
    u64 total = 1;
    for (int i = 0; i < count; i++) total += len && len[i] >= 0 ? (u64)len[i] : hz_strlen(str[i]);
    char *all = malloc(total), *o = all;
    for (int i = 0; i < count; i++) { u64 n = len && len[i] >= 0 ? (u64)len[i] : hz_strlen(str[i]); memcpy(o, str[i], n); o += n; }
    *o = 0;
    hzShaderSource(sh, all);
    free(all);
}
static const char *const exts[] = {
    "GL_ARB_framebuffer_object", "GL_ARB_vertex_array_object", "GL_ARB_texture_non_power_of_two",
    "GL_ARB_instanced_arrays", "GL_ARB_map_buffer_range", "GL_ARB_vertex_buffer_object", "GL_ARB_shader_objects",
    "GL_ARB_vertex_shader", "GL_ARB_fragment_shader", "GL_ARB_texture_float", "GL_EXT_blend_func_separate",
    "GL_ARB_framebuffer_sRGB", "GL_ARB_half_float_pixel", "GL_ARB_depth_texture", "GL_EXT_framebuffer_blit",
};
#define NEXT (int)(sizeof exts / sizeof exts[0])
static char ext_all[1024];
API void glGetIntegerv(unsigned p, int *v) {
    if (p == 0x821D) { *v = NEXT; return; } /* GL_NUM_EXTENSIONS */
    hzGetIntegerv(p, v);
}
API const unsigned char *glGetString(unsigned name) {
    switch (name) {
    case 0x1F00: return (const unsigned char *)"HORIZON";
    case 0x1F01: return (const unsigned char *)"HORIZON WebGL2";
    case 0x1F02: return (const unsigned char *)"3.3.0 HORIZON";
    case 0x8B8C: return (const unsigned char *)"3.30";
    case 0x1F03:
        if (!ext_all[0]) { char *o = ext_all; for (int i = 0; i < NEXT; i++) { u64 n = hz_strlen(exts[i]); memcpy(o, exts[i], n); o += n; *o++ = ' '; } o[-1] = 0; }
        return (const unsigned char *)ext_all;
    default: return NULL;
    }
}
API const unsigned char *glGetStringi(unsigned name, unsigned i) { return name == 0x1F03 && i < (unsigned)NEXT ? (const unsigned char *)exts[i] : NULL; }

/* Mapped buffers: a shadow copy, uploaded when unmapped. */
static struct { unsigned target; u8 *mem; i64 off, len; unsigned access; } maps[8];
static int map_slot(unsigned t) { for (int i = 0; i < 8; i++) if (maps[i].target == t) return i; for (int i = 0; i < 8; i++) if (!maps[i].target) return i; return 0; }
API void *glMapBufferRange(unsigned t, i64 off, i64 len, unsigned access) {
    int k = map_slot(t);
    free(maps[k].mem);
    maps[k].target = t; maps[k].mem = calloc(1, len ? (u64)len : 1); maps[k].off = off; maps[k].len = len; maps[k].access = access;
    return maps[k].mem;
}
API void *glMapBuffer(unsigned t, unsigned access) {
    int size = 0; glGetBufferParameteriv(t, 0x8764, &size); /* GL_BUFFER_SIZE */
    return glMapBufferRange(t, 0, size, access == 0x88B8 ? 1 : 2); /* READ_ONLY -> MAP_READ_BIT */
}
API unsigned char glUnmapBuffer(unsigned t) {
    for (int i = 0; i < 8; i++) if (maps[i].target == t) {
        if (maps[i].access & 2) glBufferSubData(t, maps[i].off, maps[i].len, maps[i].mem); /* MAP_WRITE_BIT */
        free(maps[i].mem); maps[i].mem = NULL; maps[i].target = 0;
        return 1;
    }
    return 0;
}
API void glFlushMappedBufferRange(unsigned t, i64 off, i64 len) { (void)t; (void)off; (void)len; }

/* ---- WGL ---- */
static HANDLE cur_ctx, cur_dc;
static int interval = 1;
API HANDLE wglCreateContext(HANDLE dc) { (void)dc; static u64 n; return (HANDLE)(0x6c000 + ++n); }
API BOOL wglDeleteContext(HANDLE c) { if (c == cur_ctx) cur_ctx = NULL; return 1; }
API BOOL wglMakeCurrent(HANDLE dc, HANDLE c) { cur_ctx = c; cur_dc = c ? dc : NULL; hc(122, (u64)cur_dc, 0, 0, 0); return 1; }
API HANDLE wglGetCurrentContext(void) { return cur_ctx; }
API HANDLE wglGetCurrentDC(void) { return cur_dc; }
API BOOL wglShareLists(HANDLE a, HANDLE b) { (void)a; (void)b; return 1; }
API HANDLE wglCreateContextAttribsARB(HANDLE dc, HANDLE share, const int *attribs) { (void)share; (void)attribs; return wglCreateContext(dc); }
API BOOL wglChoosePixelFormatARB(HANDLE dc, const int *ia, const float *fa, u32 max, int *fmts, u32 *n) { (void)dc; (void)ia; (void)fa; if (max && fmts) fmts[0] = 1; if (n) *n = 1; return 1; }
API BOOL wglGetPixelFormatAttribivARB(HANDLE dc, int fmt, int layer, u32 n, const int *attrs, int *vals) {
    (void)dc; (void)fmt; (void)layer;
    for (u32 i = 0; i < n; i++) {
        int v = 0;
        switch (attrs[i]) {
        case 0x2000: v = 1; break;                 /* NUMBER_PIXEL_FORMATS */
        case 0x2001: case 0x2010: case 0x2011: v = 1; break; /* DRAW_TO_WINDOW, SUPPORT_OPENGL, DOUBLE_BUFFER */
        case 0x2003: v = 0x2027; break;            /* ACCELERATION: full */
        case 0x2013: v = 0x202B; break;            /* PIXEL_TYPE: RGBA */
        case 0x2014: v = 32; break;                /* COLOR_BITS */
        case 0x2015: case 0x2017: case 0x2019: case 0x201B: v = 8; break; /* R,G,B,A bits */
        case 0x2022: v = 24; break;                /* DEPTH_BITS */
        case 0x2023: v = 8; break;                 /* STENCIL_BITS */
        case 0x20A9: v = 1; break;                 /* FRAMEBUFFER_SRGB_CAPABLE */
        }
        vals[i] = v;
    }
    return 1;
}
API BOOL wglSwapIntervalEXT(int i) { interval = i; hc(123, (u64)(i64)i, 0, 0, 0); return 1; }
API int wglGetSwapIntervalEXT(void) { return interval; }
static const char wgl_exts[] = "WGL_ARB_extensions_string WGL_EXT_extensions_string WGL_ARB_create_context WGL_ARB_create_context_profile WGL_ARB_pixel_format WGL_EXT_swap_control WGL_ARB_framebuffer_sRGB WGL_EXT_framebuffer_sRGB";
API const char *wglGetExtensionsStringARB(HANDLE dc) { (void)dc; return wgl_exts; }
API const char *wglGetExtensionsStringEXT(void) { return wgl_exts; }
IMP BOOL SwapBuffers(HANDLE dc);
IMP int ChoosePixelFormat(HANDLE dc, const void *pfd);
IMP BOOL SetPixelFormat(HANDLE dc, int f, const void *pfd);
IMP int DescribePixelFormat(HANDLE dc, int f, u32 n, void *pfd);
IMP int GetPixelFormat(HANDLE dc);
API BOOL wglSwapLayerBuffers(HANDLE dc, u32 planes) { (void)planes; return SwapBuffers(dc); }
API BOOL wglSwapBuffers(HANDLE dc) { return SwapBuffers(dc); }
API int wglChoosePixelFormat(HANDLE dc, const void *p) { return ChoosePixelFormat(dc, p); }
API BOOL wglSetPixelFormat(HANDLE dc, int f, const void *p) { return SetPixelFormat(dc, f, p); }
API int wglDescribePixelFormat(HANDLE dc, int f, u32 n, void *p) { return DescribePixelFormat(dc, f, n, p); }
API int wglGetPixelFormat(HANDLE dc) { return GetPixelFormat(dc); }
API BOOL wglUseFontBitmapsA(HANDLE dc, u32 a, u32 b, u32 c) { (void)dc; (void)a; (void)b; (void)c; return 0; }

static int streq(const char *a, const char *b) { while (*a && *a == *b) a++, b++; return *a == *b; }
API void *wglGetProcAddress(const char *name) {
    static const struct { const char *name; void *fn; } extra[] = {
        { "glPixelStorei", (void *)glPixelStorei }, { "glShaderSource", (void *)glShaderSource },
        { "glGetIntegerv", (void *)glGetIntegerv }, { "glGetString", (void *)glGetString }, { "glGetStringi", (void *)glGetStringi },
        { "glMapBuffer", (void *)glMapBuffer }, { "glMapBufferRange", (void *)glMapBufferRange },
        { "glUnmapBuffer", (void *)glUnmapBuffer }, { "glFlushMappedBufferRange", (void *)glFlushMappedBufferRange },
        { "wglCreateContextAttribsARB", (void *)wglCreateContextAttribsARB }, { "wglChoosePixelFormatARB", (void *)wglChoosePixelFormatARB },
        { "wglGetPixelFormatAttribivARB", (void *)wglGetPixelFormatAttribivARB }, { "wglSwapIntervalEXT", (void *)wglSwapIntervalEXT },
        { "wglGetSwapIntervalEXT", (void *)wglGetSwapIntervalEXT }, { "wglGetExtensionsStringARB", (void *)wglGetExtensionsStringARB },
        { "wglGetExtensionsStringEXT", (void *)wglGetExtensionsStringEXT },
    };
    if (!name) return NULL;
    for (u32 i = 0; i < sizeof extra / sizeof extra[0]; i++) if (streq(extra[i].name, name)) return extra[i].fn;
    for (u32 i = 0; i < sizeof hz_gl_procs / sizeof hz_gl_procs[0]; i++) if (streq(hz_gl_procs[i].name, name)) return hz_gl_procs[i].fn;
    /* ARB/EXT names of core functions: glGenFramebuffersEXT -> glGenFramebuffers */
    char core[96]; u64 n = hz_strlen(name);
    if (n > 3 && n < 96) {
        memcpy(core, name, n + 1);
        for (const char *suf = "ARB\0EXT\0"; *suf; suf += 4)
            if (streq(core + n - 3, suf)) { core[n - 3] = 0; void *f = wglGetProcAddress(core); if (f) return f; core[n - 3] = suf[0]; }
    }
    return NULL;
}
