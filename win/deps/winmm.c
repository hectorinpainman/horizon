#include "common.h"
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

/* Extra independently implemented WinMM exports. Unsupported device classes
   report the documented no-device condition; they are not fake devices. */
typedef struct { u32 type; union { u32 ms, samples, bytes, ticks; struct { u32 pos, cb; } smpte; struct { u32 pos, cb; } midi; } u; } HZ_MMTIME;
API u32 mmsystemGetVersion(void) { return 0x0400; }
API u32 timeGetSystemTime(HZ_MMTIME *t, u32 n) { if (!t || n < 12) return 11; t->type=1; t->u.ms=GetTickCount(); return 0; }
API u32 timeSetEvent(u32 d,u32 r,void *cb,u64 u,u32 f) { (void)d;(void)r;(void)cb;(void)u;(void)f; return 0; }
API u32 timeKillEvent(u32 id) { (void)id; return 0; }
API u32 timeGetErrorTextA(u32 e,char *b,u32 n) { const char *s=e==0?"No error":"Multimedia timer error"; if(!b||!n)return 11;u32 i=0;for(;s[i]&&i+1<n;i++)b[i]=s[i];b[i]=0;return 0; }
API u32 timeGetErrorTextW(u32 e,u16 *b,u32 n) { char a[64];timeGetErrorTextA(e,a,64);if(!b||!n)return 11;u32 i=0;for(;a[i]&&i+1<n;i++)b[i]=(u8)a[i];b[i]=0;return 0; }
#define HZ_ERRTEXT(name, msg) \
API u32 name##A(u32 e,char *b,u32 n){(void)e;const char*s=msg;if(!b||!n)return 11;u32 i=0;for(;s[i]&&i+1<n;i++)b[i]=s[i];b[i]=0;return 0;} \
API u32 name##W(u32 e,u16 *b,u32 n){char a[80];name##A(e,a,80);if(!b||!n)return 11;u32 i=0;for(;a[i]&&i+1<n;i++)b[i]=(u8)a[i];b[i]=0;return 0;}
HZ_ERRTEXT(waveOutGetErrorText,"Wave output error")
HZ_ERRTEXT(waveInGetErrorText,"No wave input device is available")
API u32 midiOutGetNumDevs(void){return 0;} API u32 midiInGetNumDevs(void){return 0;}
API u32 midiOutGetDevCapsA(u64 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;} API u32 midiOutGetDevCapsW(u64 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;}
API u32 midiInGetDevCapsA(u64 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;} API u32 midiInGetDevCapsW(u64 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;}
API u32 midiOutOpen(void**h,u32 i,u64 c,u64 x,u32 f){(void)i;(void)c;(void)x;(void)f;if(h)*h=0;return 2;}
API u32 midiInOpen(void**h,u32 i,u64 c,u64 x,u32 f){(void)i;(void)c;(void)x;(void)f;if(h)*h=0;return 2;}
API u32 midiOutClose(void*h){(void)h;return 5;} API u32 midiInClose(void*h){(void)h;return 5;}
API u32 midiOutShortMsg(void*h,u32 m){(void)h;(void)m;return 5;} API u32 midiOutLongMsg(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;}
API u32 midiOutPrepareHeader(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;} API u32 midiOutUnprepareHeader(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;}
API u32 midiOutReset(void*h){(void)h;return 5;} API u32 midiOutGetVolume(void*h,u32*v){(void)h;if(v)*v=0xffffffffu;return 0;} API u32 midiOutSetVolume(void*h,u32 v){(void)h;(void)v;return 5;}
API u32 midiInStart(void*h){(void)h;return 5;} API u32 midiInStop(void*h){(void)h;return 5;} API u32 midiInReset(void*h){(void)h;return 5;}
API u32 midiInAddBuffer(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;} API u32 midiInPrepareHeader(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;} API u32 midiInUnprepareHeader(void*h,void*m,u32 n){(void)h;(void)m;(void)n;return 5;}
API u32 auxGetNumDevs(void){return 0;} API u32 joyGetNumDevs(void){return 0;} API u32 mixerGetNumDevs(void){return 0;}
API u32 auxGetDevCapsA(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;} API u32 auxGetDevCapsW(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;}
API u32 joyGetDevCapsA(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 165;} API u32 joyGetDevCapsW(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 165;}
API u32 mixerGetDevCapsA(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;} API u32 mixerGetDevCapsW(u32 i,void*c,u32 n){(void)i;(void)c;(void)n;return 2;}
API u32 mciSendCommandA(u32 i,u32 m,u64 a,u64 b){(void)i;(void)m;(void)a;(void)b;return 277;} API u32 mciSendCommandW(u32 i,u32 m,u64 a,u64 b){(void)i;(void)m;(void)a;(void)b;return 277;}
API u32 mciSendStringA(const char*s,char*r,u32 n,void*w){(void)s;(void)r;(void)n;(void)w;return 277;} API u32 mciSendStringW(const u16*s,u16*r,u32 n,void*w){(void)s;(void)r;(void)n;(void)w;return 277;}
API BOOL PlaySoundW(const u16*s,void*m,u32 f){(void)s;(void)m;(void)f;return 0;} API BOOL sndPlaySoundW(const u16*s,u32 f){(void)s;(void)f;return 0;}

API u32 mciGetErrorStringW(u32 e,u16 *b,u32 n){(void)e;if(!b||!n)return 0;const char*s="MCI device unavailable";u32 i=0;for(;s[i]&&i+1<n;i++)b[i]=(u8)s[i];b[i]=0;return 1;}
