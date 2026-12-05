#!/bin/sh
# Build the HORIZON Windows runtime DLL and the Windows test programs.
# Needs zig (pip install ziglang).
set -e
cd "$(dirname "$0")"
ZIG="${ZIG:-python3 -m ziglang}"
$ZIG cc -target x86_64-windows-gnu -O2 -shared -nostdlib -ffreestanding -fno-builtin \
    -fno-stack-protector -fno-stack-check -mno-stack-arg-probe \
    runtime/hzrt.c -o runtime/hzrt.dll
rm -f runtime/hzrt.lib runtime/hzrt.pdb
# a program with its own DLL and a data file, as it would come in a folder
$ZIG cc -target x86_64-windows-gnu -O2 -shared tests/game/engine.c -o tests/game/engine.dll -Wl,--out-implib,tests/game/engine.lib
$ZIG cc -target x86_64-windows-gnu -O2 tests/game/game.c -o tests/game/game.exe tests/game/engine.lib -lshell32
$ZIG cc -target x86_64-windows-gnu -O2 -shared tests/game/bonus.c -o tests/game/bonus.dll
rm -f tests/game/*.pdb tests/game/*.lib
for t in tests/*.c; do
    [ -e "$t" ] || continue
    $ZIG cc -target x86_64-windows-gnu -O2 "$t" -o "${t%.c}.exe" -luser32 -lgdi32 -lwinmm -ldsound -lddraw -ldinput8 -ldxguid -lxinput1_4
    rm -f "${t%.c}.pdb"
done
ls -l runtime/hzrt.dll tests/*.exe 2>/dev/null || true
