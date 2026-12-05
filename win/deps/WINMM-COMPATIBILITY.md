# HORIZON WinMM compatibility surface

All of these exports are original HORIZON code in `win/deps/winmm.c`, built
as HORIZON's own `winmm.dll` into `web/vendor/deps/`. It is not part of the
always-loaded `hzrt.dll`: the page fetches it only when a program imports
`winmm.dll`. No Microsoft DLL is copied, bundled, or required.

## Implemented or deliberately handled

| Area | Exports / behavior | Status |
|---|---|---|
| Wave output | `waveOutGetNumDevs`, A/W caps, open, prepare/unprepare, write, reset, close, pause/restart, volume, position, ID, message, error text | Host audio playback implemented; basic error-text support |
| Wave input | `waveInGetNumDevs`, A/W caps, open/close, prepare/unprepare, add buffer, start/stop/reset, position, ID, message, error text | Explicitly reports zero capture devices; no microphone capture backend |
| Multimedia clock | `timeGetTime`, `timeBeginPeriod`, `timeEndPeriod`, `timeGetDevCaps`, `timeGetSystemTime`, `timeSetEvent`, `timeKillEvent`, error text, `mmsystemGetVersion` | Clock calls work; timer callback scheduling is not implemented (`timeSetEvent` fails cleanly) |
| DirectSound | `DirectSoundCreate`, `DirectSoundCreate8`, `DirectSoundEnumerateA`, secondary-buffer playback/control | Existing HORIZON host-mixer implementation; partial DirectSound 8 surface |
| MIDI | common MIDI input/output enumeration, open/close, messages, headers, volume and state calls | Explicitly reports no MIDI devices |
| Auxiliary / joystick / mixer | device enumeration and A/W capability calls | Explicitly reports no devices |
| MCI | command/string entry points and error text | Fails cleanly; no MCI driver stack |
| Sound helpers | `PlaySoundA/W`, `sndPlaySoundA/W` | Currently return failure; resource playback is not implemented |

## Important limits

This is compatibility work, not a claim that WinMM is complete. In particular,
recording, MIDI, MCI, multimedia timer callbacks, and resource-based sound are
not available in the current browser host. Unsupported calls should be added
with correct ABI, documented result behavior, and a regression test rather
than exported as success-shaped no-ops.

## Build and verification

`win/build.sh` builds `win/deps/winmm.c` (with `dsound.c`, `dinput8.c` and
`xinput.c`) into `web/vendor/deps/`. `core/tests/windows.rs` loads them the
way the page does (into `C:\Windows\System32`) and runs `win/tests/sound.c`
(waveOut with an event callback, DirectSound) and `win/tests/input.c`.
