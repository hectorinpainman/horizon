#!/bin/sh
# Build the HORIZON Windows runtime DLL, all deps/*.c modules, and the Windows test programs.
# Needs zig (pip install ziglang).
set -e
cd "$(dirname "$0")"
ZIG="${ZIG:-python3 -m ziglang}"
$ZIG cc -target x86_64-windows-gnu -O2 -shared -nostdlib -ffreestanding -fno-builtin \
    -fno-stack-protector -fno-stack-check -mno-stack-arg-probe \
    runtime/hzrt.c -o runtime/hzrt.dll
rm -f runtime/hzrt.lib runtime/hzrt.pdb
# HORIZON's own versions of other system DLLs: not built into hzrt.dll but
# published in web/vendor/deps and fetched only when a program imports them
D=../web/vendor/deps
mkdir -p "$D"
base=0x190000000
for src in deps/*.c; do
    [ -e "$src" ] || continue
    out="$(basename "$src" .c)"
    [ "$out" = "xinput" ] && out=xinput1_4
    base=$(printf '0x%x' $((base + 0x1000000)))  # each its own address
    $ZIG cc -target x86_64-windows-gnu -O2 -shared -nostdlib -ffreestanding -fno-builtin \
        -fno-stack-protector -fno-stack-check -mno-stack-arg-probe \
        "$src" -o "$D/$out.dll" -lkernel32 -lucrtbase -luser32 -lgdi32 -Wl,--image-base=$base
done
[ -f "$D/xinput1_4.dll" ] && cp "$D/xinput1_4.dll" "$D/xinput1_3.dll" && cp "$D/xinput1_4.dll" "$D/xinput9_1_0.dll"
[ -f "$D/dinput8.dll" ] && cp "$D/dinput8.dll" "$D/dinput.dll"
rm -f "$D"/*.lib "$D"/*.pdb
# a program with its own DLL and a data file, as it would come in a folder
$ZIG cc -target x86_64-windows-gnu -O2 -shared tests/game/engine.c -o tests/game/engine.dll -Wl,--out-implib,tests/game/engine.lib
$ZIG cc -target x86_64-windows-gnu -O2 tests/game/game.c -o tests/game/game.exe tests/game/engine.lib -lshell32
$ZIG cc -target x86_64-windows-gnu -O2 -shared tests/game/bonus.c -o tests/game/bonus.dll
rm -f tests/game/*.pdb tests/game/*.lib
for t in tests/*.c; do
    [ -e "$t" ] || continue
    $ZIG cc -target x86_64-windows-gnu -O2 "$t" -o "${t%.c}.exe" -luser32 -lgdi32 -lwinmm -ldsound -lddraw -ldinput8 -ldxguid -lxinput1_4 -lopengl32
    rm -f "${t%.c}.pdb"
done
ls -l runtime/hzrt.dll "$D"/*.dll tests/*.exe 2>/dev/null || true
