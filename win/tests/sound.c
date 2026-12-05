/* waveOut with an event callback, then a looping DirectSound buffer. */
#include <windows.h>
#include <mmsystem.h>
#include <dsound.h>
#include <stdio.h>
static short pcm[2][4410]; /* two 100 ms mono buffers at 44.1 kHz */
int main(void) {
    WAVEFORMATEX f = { WAVE_FORMAT_PCM, 1, 44100, 88200, 2, 16, 0 };
    HANDLE ev = CreateEventA(0, FALSE, FALSE, 0);
    HWAVEOUT w;
    if (waveOutOpen(&w, WAVE_MAPPER, &f, (DWORD_PTR)ev, 0, CALLBACK_EVENT)) return 1;
    WAVEHDR h[2] = { 0 };
    DWORD t0 = timeGetTime();
    for (int i = 0; i < 2; i++) {
        for (int k = 0; k < 4410; k++) pcm[i][k] = (short)((k % 100) * 300 - 15000);
        h[i].lpData = (char *)pcm[i]; h[i].dwBufferLength = sizeof pcm[i];
        waveOutPrepareHeader(w, &h[i], sizeof h[i]);
        waveOutWrite(w, &h[i], sizeof h[i]);
    }
    int done = 0;
    while (!(h[0].dwFlags & WHDR_DONE) || !(h[1].dwFlags & WHDR_DONE)) { WaitForSingleObject(ev, 1000); done++; }
    DWORD ms = timeGetTime() - t0;
    printf("waveOut: both buffers done, %s\n", ms >= 195 && ms <= 260 ? "on time" : "wrong time");
    waveOutClose(w);

    IDirectSound8 *ds; IDirectSoundBuffer *b;
    if (DirectSoundCreate8(0, &ds, 0)) return 2;
    ds->lpVtbl->SetCooperativeLevel(ds, GetDesktopWindow(), DSSCL_PRIORITY);
    DSBUFFERDESC d = { sizeof d, DSBCAPS_GLOBALFOCUS, 44100 * 2, 0, &f };
    if (ds->lpVtbl->CreateSoundBuffer(ds, &d, &b, 0)) return 3;
    void *p1, *p2; DWORD n1, n2;
    b->lpVtbl->Lock(b, 0, 0, &p1, &n1, &p2, &n2, DSBLOCK_ENTIREBUFFER);
    memset(p1, 0x10, n1);
    b->lpVtbl->Unlock(b, p1, n1, p2, n2);
    b->lpVtbl->SetVolume(b, -600);
    b->lpVtbl->Play(b, 0, 0, DSBPLAY_LOOPING);
    Sleep(250);
    DWORD play, write, st;
    b->lpVtbl->GetCurrentPosition(b, &play, &write);
    b->lpVtbl->GetStatus(b, &st);
    printf("dsound: playing %lu looping %lu, cursor moved %s\n", st & 1, (st >> 2) & 1, play >= 2 * 44100 * 2 / 10 && play <= 2 * 44100 * 3 / 10 ? "ok" : "wrong");
    b->lpVtbl->Stop(b);
    b->lpVtbl->Release(b);
    return 0;
}
