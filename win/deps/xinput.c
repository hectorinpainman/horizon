#include "common.h"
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

