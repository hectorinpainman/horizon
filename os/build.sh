#!/bin/sh
# Assemble the test kernel and user programs and build os/disk.img.
set -e
cd "$(dirname "$0")"
mkdir -p build
nasm -f bin kernel.asm -o build/kernel.bin
args="kernel=build/kernel.bin"
for p in hello fib fault priv bench gfx cube net; do
    (cd user && nasm -f bin $p.asm -o ../build/$p.bin)
    args="$args $p=build/$p.bin"
done
python3 ../tools/mkdisk.py disk.img $args
