/* Level 3 input: DirectInput 8 (system keyboard and mouse) and XInput. */
typedef long HRES;
#define DI_OK 0
#define DIERR_NOTFOUND ((HRES)0x80070002)
#define DIERR_NOINTERFACE ((HRES)0x80004002)

typedef struct DevObj { void **vt; int kind; u32 refs; u8 prev[256]; int mx, my, mb, seq, buffered; } DevObj; /* kind 1 keyboard, 2 mouse */
typedef struct DIObj { void **vt; u32 refs; } DIObj;

static HRES di_qi(void *t, const void *iid, void **out) { (void)iid; *out = t; return DI_OK; }
static u32 di_addref(void *t) { return ++((DIObj *)t)->refs; }
static u32 dev_release(void *t) { DevObj *d = t; u32 r = --d->refs; if (!r) free(d); return r; }
static HRES di_ok(void) { return DI_OK; }

static void dev_snapshot(DevObj *d, u8 *keys, int *ms) {
    if (d->kind == 1) hc(91, (u64)keys, 0, 0, 0); else hc(92, (u64)ms, 0, 0, 0);
}
static HRES dev_acquire(void *t) {
    DevObj *d = t; int ms[3];
    if (d->kind == 1) hc(91, (u64)d->prev, 0, 0, 0); else { hc(92, (u64)ms, 0, 0, 0); d->mx = ms[0]; d->my = ms[1]; d->mb = ms[2]; }
    return DI_OK;
}
static HRES dev_state(void *t, u32 size, void *out) {
    DevObj *d = t;
    memset(out, 0, size);
    if (d->kind == 1) { u8 k[256]; hc(91, (u64)k, 0, 0, 0); memcpy(out, k, size < 256 ? size : 256); return DI_OK; }
    int ms[3]; hc(92, (u64)ms, 0, 0, 0);
    int *o = out; u8 *b = (u8 *)out + 12;
    if (size >= 12) { o[0] = ms[0] - d->mx; o[1] = ms[1] - d->my; o[2] = 0; }
    for (int i = 0; i < 3 && 12 + i < (int)size; i++) b[i] = ((ms[2] >> i) & 1) ? 0x80 : 0;
    d->mx = ms[0]; d->my = ms[1]; d->mb = ms[2];
    return DI_OK;
}
/* buffered data: keyboard changes since the last call (DIDEVICEOBJECTDATA) */
static HRES dev_data(void *t, u32 stride, void *out, u32 *n, u32 flags) {
    DevObj *d = t; u32 max = *n, k = 0;
    if (d->kind == 1) {
        u8 now[256]; hc(91, (u64)now, 0, 0, 0);
        for (int i = 0; i < 256; i++) if (now[i] != d->prev[i]) {
            if (out && k < max) { u32 *e = (u32 *)((u8 *)out + k * stride); memset(e, 0, stride); e[0] = i; e[1] = now[i]; e[2] = GetTickCount(); e[3] = ++d->seq; }
            if (!(flags & 1)) d->prev[i] = now[i]; /* DIGDD_PEEK = 1 */
            k++; if (out && k >= max) break;
        }
    } else {
        int ms[3]; hc(92, (u64)ms, 0, 0, 0);
        int v[3] = { ms[0] - d->mx, ms[1] - d->my, 0 }; u32 ofs[3] = { 0, 4, 8 };
        for (int i = 0; i < 2; i++) if (v[i] && (!out || k < max)) {
            if (out) { u32 *e = (u32 *)((u8 *)out + k * stride); memset(e, 0, stride); e[0] = ofs[i]; e[1] = (u32)v[i]; e[2] = GetTickCount(); e[3] = ++d->seq; }
            k++;
        }
        for (int i = 0; i < 3; i++) if (((ms[2] ^ d->mb) >> i & 1) && (!out || k < max)) {
            if (out) { u32 *e = (u32 *)((u8 *)out + k * stride); memset(e, 0, stride); e[0] = 12 + i; e[1] = (ms[2] >> i & 1) ? 0x80 : 0; e[2] = GetTickCount(); e[3] = ++d->seq; }
            k++;
        }
        if (!(flags & 1)) { d->mx = ms[0]; d->my = ms[1]; d->mb = ms[2]; }
    }
    *n = k;
    return DI_OK;
}
static HRES dev_caps(void *t, u32 *caps) { /* DIDEVCAPS: size, flags, devtype, axes, buttons, povs */
    DevObj *d = t; caps[1] = 1; caps[2] = d->kind == 1 ? 0x13 : 0x12; caps[3] = d->kind == 1 ? 0 : 3; caps[4] = d->kind == 1 ? 128 : 3; caps[5] = 0;
    return DI_OK;
}
static void *dev_vt[32];
static HRES di_create(void *t, const u32 *guid, void **out, void *outer) {
    (void)t; (void)outer;
    /* GUID_SysMouse 6F1D2B60-..., GUID_SysKeyboard 6F1D2B61-... */
    int kind = guid[0] == 0x6F1D2B61 ? 1 : guid[0] == 0x6F1D2B60 ? 2 : 0;
    if (!kind) { *out = 0; return DIERR_NOTFOUND; }
    DevObj *d = calloc(1, sizeof(DevObj));
    d->vt = dev_vt; d->kind = kind; d->refs = 1;
    dev_acquire(d);
    *out = d;
    return DI_OK;
}
static HRES di_enum(void *t, u32 type, void *cb, void *ref, u32 flags) { (void)t; (void)type; (void)cb; (void)ref; (void)flags; return DI_OK; }
static void *di_vt[11];
static DIObj di_obj = { di_vt, 1 };
static u32 di_release(void *t) { (void)t; return 1; }

API HRES DirectInput8Create(void *inst, u32 ver, const void *iid, void **out, void *outer) {
    (void)inst; (void)ver; (void)iid; (void)outer;
    void *v[11] = { di_qi, di_addref, di_release, di_create, di_enum, di_ok, di_ok, di_ok, di_ok, di_ok, di_ok };
    memcpy(di_vt, v, sizeof v);
    for (int i = 0; i < 32; i++) dev_vt[i] = di_ok;
    dev_vt[0] = di_qi; dev_vt[1] = di_addref; dev_vt[2] = dev_release; dev_vt[3] = dev_caps;
    dev_vt[7] = dev_acquire; dev_vt[9] = dev_state; dev_vt[10] = dev_data;
    *out = &di_obj;
    return DI_OK;
}

/* XInput */
API u32 XInputGetState(u32 i, void *s) { return (u32)hc(90, i, (u64)s, 0, 0); }
API u32 XInputSetState(u32 i, void *v) { (void)v; u8 s[16]; return (u32)hc(90, i, (u64)s, 0, 0); }
API u32 XInputGetCapabilities(u32 i, u32 flags, u8 *c) {
    (void)flags; u8 s[16]; u32 r = (u32)hc(90, i, (u64)s, 0, 0);
    if (r) return r;
    memset(c, 0, 20); c[0] = 1; c[1] = 1; /* gamepad */
    *(u16 *)(c + 4) = 0xf3ff; c[6] = c[7] = 255; for (int k = 0; k < 4; k++) *(short *)(c + 8 + 2 * k) = (short)0xffc0;
    *(u16 *)(c + 16) = *(u16 *)(c + 18) = 0xffff;
    return 0;
}
API void XInputEnable(BOOL on) { (void)on; }
