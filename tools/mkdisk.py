#!/usr/bin/env python3
"""Build a HORIZON disk image.

    mkdisk.py out.img kernel=build/kernel.bin hello=build/hello.bin ...

Sector 0 is the directory: b"HZDISK1\\0", u32 count, 4 bytes padding, then
32-byte entries (name[24], first sector u32, size u32). Files follow,
each starting on a sector boundary. At most 15 files.
"""
import struct
import sys

SECTOR = 512


def main(out, specs):
    files = []
    for spec in specs:
        name, path = spec.split("=", 1)
        if len(name.encode()) >= 24:
            sys.exit(f"name too long: {name}")
        files.append((name, open(path, "rb").read()))
    if len(files) > 15:
        sys.exit("at most 15 files")
    directory = bytearray(b"HZDISK1\0" + struct.pack("<II", len(files), 0))
    body = bytearray()
    sector = 1
    for name, data in files:
        directory += name.encode().ljust(24, b"\0") + struct.pack("<II", sector, len(data))
        padded = data + b"\0" * (-len(data) % SECTOR)
        body += padded
        sector += len(padded) // SECTOR
    image = directory.ljust(SECTOR, b"\0") + body
    open(out, "wb").write(image)
    print(f"{out}: {len(files)} files, {len(image) // SECTOR} sectors")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
