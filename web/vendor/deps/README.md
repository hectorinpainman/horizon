# Dependency DLLs (fetched on demand)

This folder holds HORIZON's own versions of system DLLs that only some
programs need: `winmm`, `dsound`, `dinput8`/`dinput`, `xinput1_4`/`1_3`/
`9_1_0`. They are built by `win/build.sh` from `win/deps/*.c` (original code;
see `win/deps/WINMM-COMPATIBILITY.md`). Only kernel32, the C runtime, user32
and gdi32 stay in the always-loaded `hzrt.dll`.

When a Windows program starts, HORIZON reads which DLLs it imports (also
delay-loaded ones). Each DLL that HORIZON does not provide itself and that is
not in the program's own folder is fetched from here, only then, as
`vendor/deps/<name in lower case>` (e.g. `msvcp140.dll`), and placed in
`C:\Windows\System32`. The DLLs it imports are fetched the same way.

Rules for what goes here:

- File names in lower case, exactly as programs import them.
- 64-bit (x86-64) DLLs only.
- Only DLLs you are allowed to redistribute: open-source builds, or your own.
  Microsoft's runtime DLLs (Visual C++, DirectX extras) have licences that
  only allow shipping them inside an application's installer, and this folder
  is published on a public website. Games usually include those in their own
  folder, which HORIZON already uses.
