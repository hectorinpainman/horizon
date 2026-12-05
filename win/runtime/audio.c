/* Level 3 audio: winmm waveOut (plus timers) and DirectSound 8, on the
   host mixer (hypercalls 93 open, 94 write, 95 finished buffer, 96 control). */
typedef struct { u16 tag, ch; u32 rate, bps; u16 align, bits, extra; } WFX;
typedef struct WHDR { char *data; u32 len, rec; u64 user; u32 flags, loops; struct WHDR *next; u64 res; } WHDR;
enum { WHDR_DONE = 1, WHDR_PREPARED = 2, WHDR_INQUEUE = 0x10 };
enum { WOM_OPEN = 0x3BB, WOM_CLOSE = 0x3BC, WOM_DONE = 0x3BD };

API u32 timeGetTime(void) { return GetTickCount(); }
API u32 timeBeginPeriod(u32 p) { (void)p; return 0; }
API u32 timeEndPeriod(u32 p) { (void)p; return 0; }
API u32 timeGetDevCaps(u32 *c, u32 n) { if (n >= 8) { c[0] = 1; c[1] = 1000000; } return 0; }

typedef struct { u32 stream; u32 flags; u64 cb, inst; void *dev; } WaveOut;
typedef void (*WAVECB)(void *, u32, u64, u64, u64);
static void wave_notify(WaveOut *w, u32 msg, u64 p1) {
    u32 kind = w->flags & 0x70000;
    if (kind == 0x30000 && w->cb) ((WAVECB)w->cb)(w, msg, w->inst, p1, 0);
    else if (kind == 0x50000 && w->cb) SetEvent((HANDLE)w->cb);
    else if (kind == 0x10000 && w->cb) PostMessageA((HWND)w->cb, msg, (u64)w, p1);
}
/* one thread per device: waits for finished buffers and reports them */
static u32 wave_thread(void *p) {
    WaveOut *w = p;
    for (;;) {
        u64 t = hc(95, w->stream, 0, 0, 0);
        if (t == ~0ull) break;
        if (!t) continue;
        WHDR *h = (WHDR *)t;
        h->flags = (h->flags & ~WHDR_INQUEUE) | WHDR_DONE;
        wave_notify(w, WOM_DONE, t);
    }
    wave_notify(w, WOM_CLOSE, 0);
    free(w);
    return 0;
}
API u32 waveOutGetNumDevs(void) { return 1; }
API u32 waveOutGetDevCapsA(u64 id, u8 *c, u32 n) { (void)id; memset(c, 0, n); if (n >= 52) { memcpy(c + 8, "HORIZON audio", 14); *(u32 *)(c + 40) = 0xfff; *(u16 *)(c + 44) = 2; } return 0; }
API u32 waveOutOpen(void **out, u32 dev, const WFX *f, u64 cb, u64 inst, u32 flags) {
    (void)dev;
    if (f->tag != 1 && f->tag != 0xFFFE) return 32; /* WAVERR_BADFORMAT */
    if (f->bits != 8 && f->bits != 16) return 32;
    if (flags & 1) return 0; /* WAVE_FORMAT_QUERY */
    WaveOut *w = calloc(1, sizeof *w);
    w->stream = (u32)hc(93, f->rate, f->ch, f->bits, 0);
    w->flags = flags; w->cb = cb; w->inst = inst;
    if (out) *out = w;
    wave_notify(w, WOM_OPEN, 0);
    CloseHandle(CreateThread(0, 64 << 10, wave_thread, w, 0, 0));
    return 0;
}
API u32 waveOutPrepareHeader(void *w, WHDR *h, u32 n) { (void)w; (void)n; h->flags |= WHDR_PREPARED; h->flags &= ~WHDR_DONE; return 0; }
API u32 waveOutUnprepareHeader(void *w, WHDR *h, u32 n) { (void)w; (void)n; if (h->flags & WHDR_INQUEUE) return 33; h->flags &= ~WHDR_PREPARED; return 0; }
API u32 waveOutWrite(void *v, WHDR *h, u32 n) {
    (void)n; WaveOut *w = v;
    if (!(h->flags & WHDR_PREPARED)) return 34; /* WAVERR_UNPREPARED */
    h->flags = (h->flags & ~WHDR_DONE) | WHDR_INQUEUE;
    u32 loops = (h->flags & 4) ? (h->loops ? h->loops : 1) : 1;
    for (u32 i = 1; i < loops; i++) hc(94, w->stream, (u64)h->data, h->len, 0);
    hc(94, w->stream, (u64)h->data, h->len, (u64)h);
    return 0;
}
API u32 waveOutReset(void *v) { hc(96, ((WaveOut *)v)->stream, 2, 0, 0); return 0; }
API u32 waveOutClose(void *v) { hc(96, ((WaveOut *)v)->stream, 0, 0, 0); return 0; }
API u32 waveOutPause(void *v) { (void)v; return 0; }
API u32 waveOutRestart(void *v) { (void)v; return 0; }
API u32 waveOutSetVolume(void *v, u32 vol) { if (v) hc(96, ((WaveOut *)v)->stream, 1, (vol & 0xffff) + 1, 0); return 0; }
API u32 waveOutGetVolume(void *v, u32 *vol) { (void)v; *vol = 0xffffffff; return 0; }
API u32 waveOutGetPosition(void *v, u32 *mmt, u32 n) {
    (void)n; u64 f = hc(96, ((WaveOut *)v)->stream, 3, 0, 0);
    if (mmt[0] == 2) mmt[1] = (u32)f; /* TIME_SAMPLES (at 44.1 kHz) */
    else { mmt[0] = 4; mmt[1] = (u32)(f * 4); } /* TIME_BYTES */
    return 0;
}
API BOOL PlaySoundA(const char *s, void *m, u32 f) { (void)s; (void)m; (void)f; return 0; }
API BOOL sndPlaySoundA(const char *s, u32 f) { (void)s; (void)f; return 0; }

/* ---- DirectSound 8: secondary buffers are rings the mixer thread feeds
   to the host as their play cursor moves on (10 ms steps). ---- */
typedef long HRES;
typedef struct DSBuf { void **vt; u32 refs, primary, stream, size, block, rate, bps; u8 *mem; volatile u32 play, playing, looping; u64 t0, sent; struct DSBuf *next; long vol; } DSBuf;
typedef struct { void **vt; u32 refs; } DSObj;
static DSBuf *ds_list;
static CS ds_lock;
static int ds_started;
static void *dsb_vt[21], *ds_vt[12];

static u32 ds_thread(void *p) {
    (void)p;
    for (;;) {
        Sleep(10);
        EnterCriticalSection(&ds_lock);
        u64 now = hc(HC_CLOCK, 0, 0, 0, 0);
        for (DSBuf *b = ds_list; b; b = b->next) {
            if (!b->playing || b->primary) continue;
            u64 want = (now - b->t0) * b->rate / 1000000000ull; /* frames due */
            u64 bytes = (want - b->sent) * b->block;
            if (bytes > b->size) bytes = b->size;
            while (bytes) {
                u32 n = b->size - b->play; if (n > bytes) n = (u32)bytes;
                hc(94, b->stream, (u64)(b->mem + b->play), n, 0);
                b->play = (b->play + n) % b->size; bytes -= n;
                if (b->play == 0 && !b->looping) { b->playing = 0; break; }
            }
            b->sent = want;
        }
        LeaveCriticalSection(&ds_lock);
    }
    return 0;
}
static HRES ds_qi(void *t, const void *iid, void **o) { (void)iid; *o = t; ((DSObj *)t)->refs++; return 0; }
static u32 ds_addref(void *t) { return ++((DSObj *)t)->refs; }
static u32 ds_release(void *t) { u32 r = ((DSObj *)t)->refs; if (r > 1) ((DSObj *)t)->refs = r - 1; return r - 1; }
static HRES ds_ok(void) { return 0; }
static HRES dsb_caps(DSBuf *b, u32 *c) { c[1] = b->primary ? 1 : 0xc0; c[2] = b->size; return 0; }
static HRES dsb_pos(DSBuf *b, u32 *play, u32 *write) {
    u32 ahead = b->rate / 100 * b->block; /* writes stay 10 ms ahead */
    if (play) *play = b->play;
    if (write) *write = b->size ? (b->play + ahead) % b->size : 0;
    return 0;
}
static HRES dsb_format(DSBuf *b, WFX *f, u32 n, u32 *got) { (void)n; if (f) { f->tag = 1; f->ch = 2; f->rate = b->rate ? b->rate : 44100; f->bits = 16; f->align = 4; f->bps = f->rate * 4; f->extra = 0; } if (got) *got = 18; return 0; }
static HRES dsb_volume(DSBuf *b, long *v) { *v = b->vol; return 0; }
static HRES dsb_status(DSBuf *b, u32 *s) { *s = b->playing ? (1 | (b->looping ? 4 : 0)) : 0; return 0; }
static HRES dsb_lock(DSBuf *b, u32 ofs, u32 n, void **p1, u32 *n1, void **p2, u32 *n2, u32 flags) {
    if (flags & 1) dsb_pos(b, 0, &ofs); /* DSBLOCK_FROMWRITECURSOR */
    if (flags & 2) n = b->size;          /* DSBLOCK_ENTIREBUFFER */
    if (!b->size) return 0x88780096;     /* DSERR_INVALIDCALL for primary */
    ofs %= b->size; if (n > b->size) n = b->size;
    *p1 = b->mem + ofs; *n1 = n < b->size - ofs ? n : b->size - ofs;
    if (p2) { *p2 = *n1 < n ? b->mem : 0; *n2 = n - *n1; }
    return 0;
}
static HRES dsb_play(DSBuf *b, u32 r1, u32 r2, u32 flags) {
    (void)r1; (void)r2;
    EnterCriticalSection(&ds_lock);
    if (!b->playing) { b->t0 = hc(HC_CLOCK, 0, 0, 0, 0); b->sent = 0; }
    b->playing = 1; b->looping = flags & 1;
    LeaveCriticalSection(&ds_lock);
    return 0;
}
static HRES dsb_setpos(DSBuf *b, u32 p) { if (b->size) b->play = (p / (b->block ? b->block : 1) * b->block) % b->size; return 0; }
static HRES dsb_setvolume(DSBuf *b, long v) {
    /* hundredths of a dB, -10000..0 -> 16.16 gain */
    b->vol = v; double g = v <= -10000 ? 0 : pow(10.0, v / 2000.0);
    if (b->stream) hc(96, b->stream, 1, (u64)(g * 65536.0), 0);
    return 0;
}
static HRES dsb_stop(DSBuf *b) { b->playing = 0; return 0; }
static u32 dsb_release(DSBuf *b) {
    if (--b->refs) return b->refs;
    EnterCriticalSection(&ds_lock);
    for (DSBuf **pp = &ds_list; *pp; pp = &(*pp)->next) if (*pp == b) { *pp = b->next; break; }
    LeaveCriticalSection(&ds_lock);
    if (b->stream) hc(96, b->stream, 0, 0, 0);
    free(b->mem); free(b);
    return 0;
}
typedef struct { u32 size, flags, bytes, res; WFX *fmt; } DSBDESC;
static HRES ds_create_buffer(void *t, const DSBDESC *d, DSBuf **out, void *outer) {
    (void)t; (void)outer;
    DSBuf *b = calloc(1, sizeof *b);
    b->vt = dsb_vt; b->refs = 1;
    if (d->flags & 1) b->primary = 1; /* DSBCAPS_PRIMARYBUFFER */
    else {
        const WFX *f = d->fmt;
        if (!f || (f->bits != 8 && f->bits != 16) || !d->bytes) { free(b); return 0x80070057; }
        b->size = d->bytes; b->mem = calloc(1, d->bytes); b->rate = f->rate; b->block = f->align ? f->align : f->ch * f->bits / 8;
        b->stream = (u32)hc(93, f->rate, f->ch, f->bits, 0);
    }
    EnterCriticalSection(&ds_lock);
    b->next = ds_list; ds_list = b;
    LeaveCriticalSection(&ds_lock);
    if (!ds_started) { ds_started = 1; CloseHandle(CreateThread(0, 64 << 10, ds_thread, 0, 0, 0)); }
    *out = b;
    return 0;
}
static HRES ds_caps(void *t, u32 *c) { (void)t; memset(c + 1, 0, c[0] > 4 ? c[0] - 4 : 0); return 0; }
static DSObj ds_obj = { ds_vt, 1 };
API HRES DirectSoundCreate8(const void *guid, void **out, void *outer) {
    (void)guid; (void)outer;
    static int init;
    if (!init) {
        init = 1; InitializeCriticalSection(&ds_lock);
        void *v[12] = { ds_qi, ds_addref, ds_release, ds_create_buffer, ds_caps, ds_ok, ds_ok, ds_ok, ds_ok, ds_ok, ds_ok, ds_ok };
        memcpy(ds_vt, v, sizeof v);
        void *w[21] = { ds_qi, ds_addref, dsb_release, dsb_caps, dsb_pos, dsb_format, dsb_volume, ds_ok, ds_ok, dsb_status, ds_ok,
                        dsb_lock, dsb_play, dsb_setpos, ds_ok, dsb_setvolume, ds_ok, ds_ok, dsb_stop, ds_ok, ds_ok };
        memcpy(dsb_vt, w, sizeof w);
    }
    *out = &ds_obj;
    return 0;
}
API HRES DirectSoundCreate(const void *g, void **o, void *u) { return DirectSoundCreate8(g, o, u); }
API HRES DirectSoundEnumerateA(void *cb, void *ctx) { ((BOOL (*)(void *, const char *, const char *, void *))cb)(0, "HORIZON audio", "", ctx); return 0; }

/* Recording (waveIn): no microphone is offered; programs see zero devices
   and every open fails cleanly with "bad device". */
API u32 waveInGetNumDevs(void) { return 0; }
API u32 waveInGetDevCapsA(u64 id, void *c, u32 n) { (void)id; (void)c; (void)n; return 2; }
API u32 waveInGetDevCapsW(u64 id, void *c, u32 n) { (void)id; (void)c; (void)n; return 2; }
API u32 waveInOpen(void **h, u32 dev, const void *f, u64 cb, u64 inst, u32 fl) { (void)dev; (void)f; (void)cb; (void)inst; (void)fl; if (h) *h = 0; return 2; }
API u32 waveInClose(void *h) { (void)h; return 5; }
API u32 waveInPrepareHeader(void *h, void *w, u32 n) { (void)h; (void)w; (void)n; return 5; }
API u32 waveInUnprepareHeader(void *h, void *w, u32 n) { (void)h; (void)w; (void)n; return 5; }
API u32 waveInAddBuffer(void *h, void *w, u32 n) { (void)h; (void)w; (void)n; return 5; }
API u32 waveInStart(void *h) { (void)h; return 5; }
API u32 waveInStop(void *h) { (void)h; return 5; }
API u32 waveInReset(void *h) { (void)h; return 5; }
API u32 waveInGetPosition(void *h, void *t, u32 n) { (void)h; (void)t; (void)n; return 5; }
API u32 waveInGetID(void *h, u32 *id) { (void)h; (void)id; return 5; }
API u32 waveInMessage(void *h, u32 m, u64 a, u64 b) { (void)h; (void)m; (void)a; (void)b; return 8; }
API u32 waveOutGetDevCapsW(u64 id, u8 *c, u32 n) { (void)id; memset(c, 0, n); if (n >= 84) { const char *s = "HORIZON audio"; for (int i = 0; s[i]; i++) c[8 + 2 * i] = (u8)s[i]; *(u32 *)(c + 72) = 0xfff; *(u16 *)(c + 76) = 2; } return 0; }
API u32 waveOutMessage(void *h, u32 m, u64 a, u64 b) { (void)h; (void)m; (void)a; (void)b; return 8; }
API u32 waveOutGetID(void *h, u32 *id) { (void)h; if (id) *id = 0; return 0; }
