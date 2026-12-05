# HORIZON

A browser-native x86-64 virtual computer: a Rust execution engine compiled to
WebAssembly, with virtual hardware, graphics translation and networking as
swappable backends. It must run the same way on desktop browsers and on an iPad.

**Live build:** https://hectorinpainman.github.io/horizon/ (built and deployed by GitHub Actions on every push to `main`).

## Status

| Milestone | Goal | State |
| --- | --- | --- |
| 0 | Browser capability report (WASM, SIMD, WebGPU, WebGL2, memory) | Done |
| 1 | x86-64 interpreter running real 64-bit machine code | Done (integer subset) |
| 2 | WebAssembly block translator (JIT), ≥3× the interpreter | Done (30× on the hot loop) |
| 3 | Virtual computer: paging, interrupts, devices, storage | Done: boots a test OS from disk |
| 4 | Graphics IR (WebGPU + WebGL2) and guest networking stack | Done: textured 3D cube, TCP/UDP loopback |
| 5 | PE32+ loader and selected Win32 APIs | Levels 1 and 2 done: console and simple GUI .exe files run |

## The HORIZON machine (Milestone 3)

HORIZON is its own simple machine rather than a copy of a 1980s PC: the CPU
is x86-64, the devices are a few I/O ports (`core/src/devices.rs`).

- **CPU:** CPL 0/3, 4-level paging (2 MB and 1 GB pages, NX, write protect,
  accessed/dirty bits) with a software TLB, GDT/TSS/IDT, exceptions with
  error codes, double and triple faults, `syscall`/`sysret`, `int`/`iretq`,
  `cli`/`sti`/`hlt`, control registers and MSRs, `rep movs`/`stos`, fs/gs bases.
- **Devices:** timer (counts guest instructions, so runs are repeatable),
  disk with DMA, 32-bit framebuffer, keyboard, host clock, power off.
- **Boot:** firmware loads the file `kernel` from the disk to 1 MB and starts
  it in 64-bit mode, CPL 0, paging off.
- **Test OS** (`os/`): a small kernel that turns on paging, sets up the
  GDT/TSS/IDT and syscalls, then runs every program on the disk in ring 3,
  killing any that touches kernel memory or runs privileged instructions.

The JIT translates addresses through the same TLB, and a full OS run gives
bit-identical results (memory, registers, instruction count) with the JIT
on or off; CI checks this in both the Rust tests and Node.

## Graphics and networking (Milestone 4)

**HorizonGPU** (`core/src/gpu.rs`, `web/gpu.js`) is a virtual graphics card.
Guest code writes a command list (buffers, RGBA textures, clear, draw
indexed triangles with a 4x4 matrix, present) and rings a doorbell; the core
validates it and keeps the GPU state. Three renderers draw that state:
WebGPU, WebGL2 and a software rasteriser in Rust that runs anywhere and is
the reference. Clip space follows Direct3D (depth 0..1), which is what
Windows games will expect. CI renders the test OS's cube in headless
Chromium and requires WebGL2 (and WebGPU where available) to match the
software renderer.

**Networking** (`core/src/net.rs`): the guest's network card is connected to
a virtual router (gateway 10.0.2.2, guest 10.0.2.15) with ARP, ICMP echo,
UDP echo and a TCP echo service with connection-state tracking. Every
IPv4/ICMP/UDP/TCP checksum is verified. Traffic for the internet is refused
with ICMP "administratively prohibited" and a logged reason: a web page
cannot open raw TCP/UDP sockets, so outside connectivity will only exist for
what browser transports (fetch, WebSocket, WebRTC) can carry.

The test OS gains `cube` (spinning textured cube; 16.16 fixed-point maths in
x86 code) and `net` (builds raw frames, computes checksums, pings, UDP echo,
and confirms that UDP to 8.8.8.8 is refused).

## Windows programs (Milestone 5, level 1)

HORIZON runs real 64-bit Windows `.exe` files (PE32+), the way Wine does:
it loads the program into its own address space and provides the Windows
API itself, without running Windows.

- **Loader** (`core/src/win.rs`): maps sections, applies relocations,
  resolves imports, sets up TLS, the TEB/PEB, stack and command line, and
  starts the program in ring 3 with paging on.
- **HORIZON Windows runtime** (`win/runtime/hzrt.c`): a real Windows DLL,
  built with zig, that runs inside the machine and provides the KERNEL32
  and C runtime (UCRT / msvcrt) functions console programs use: console
  and file I/O, heap and virtual memory, printf/scanf-free formatting,
  strings, qsort, maths, time, TLS, startup and exit. It talks to the host
  through hypercalls (the reserved instruction `0F 3F`).
- **Unsupported APIs** get a stub: the program stops with the function's
  name and the level it needs, e.g. `USER32.dll!MessageBoxA (level 2)`.
- **CPU:** SSE/SSE2 (scalar and packed float, integer SIMD, conversions,
  shuffles) and an x87 unit (double precision internally), plus the
  remaining baseline integer instructions. `core/tests/native.rs` runs
  every SSE/SSE2 form and many integer instructions on the real CPU and on
  HORIZON with random inputs (NaNs, infinities, denormals, signed zeros)
  and requires bit-identical registers, flags and memory.

Test programs in `win/tests/` are C sources compiled for Windows with zig;
their expected output comes from compiling the same source natively for
Linux and running it. They cover KERNEL32 I/O, the C runtime, files and
formatting, floating point (n-body), and a level-2 call that must be
reported. CI runs them with and without the JIT and requires identical
results. In the page you can pick one, or load your own `.exe`.

## Windows level 2: windows, messages, GDI

Simple GUI programs run too. The host (`core/src/gui.rs`) is the window
manager: an 800x600 desktop, windows with title bars and close boxes,
z-order, dragging, focus, mouse and keyboard input, timers and the message
queue, plus GDI drawing (pens, brushes, fonts, lines, rectangles, ellipses,
polygons, text, bitmaps, DIB sections, BitBlt/StretchBlt/StretchDIBits).
The runtime (`win/runtime/gui.c`) provides USER32 and GDI32 to the program:
window classes, CreateWindowEx, the message loop, window procedures,
DefWindowProc, BUTTON and STATIC controls, and MessageBox (a dialog in the
page; answered automatically in tests).

Text uses the Spleen 8x16 bitmap font by Frederic Cambus (BSD 2-Clause,
`assets/fonts/`), converted by `tools/bdf2rs.py`.

`win/tests/window.c` exercises all of it; `core/tests/gui.rs` checks its
message trace, exact desktop pixels, input, dragging and closing.

## Windows compatibility levels

Programs are tagged with the level of Windows API coverage they need,
so each game only pays for the emulation it uses:

| Level | Covers |
| --- | --- |
| 1 | Console programs: PE loader, process/thread basics, files, console I/O (provided) |
| 2 | Simple windowed programs: windows, messages, GDI drawing, input, timers (provided) |
| 3 | 2D games: threads, DirectInput 8 + XInput (browser gamepads), waveOut + DirectSound (Web Audio) done; DirectDraw next |

System DLLs beyond kernel32/C runtime/user32/gdi32 are HORIZON's own code built as separate DLLs in `web/vendor/deps` (winmm, dsound, dinput8, xinput), fetched only when a program imports them; see `win/deps/WINMM-COMPATIBILITY.md`.
| 4 | 3D games: Direct3D 9-era graphics through HorizonGPU (WebGPU/WebGL2) |
| 5 | Broad compatibility: DirectX 10/11-era APIs, more of the Win32 surface |

Levels describe API coverage only; HORIZON does not try to make software
believe it is running on real Windows hardware.

## Layout

```
core/       Rust engine (cpu.rs, memory.rs), WASM exports in lib.rs
  tests/    instruction tests and end-to-end program tests
programs/   x86-64 test programs (NASM); output goes to debug port 0xE9
os/         test kernel and ring-3 programs; build.sh makes os/disk.img
win/        Windows runtime DLL (runtime/hzrt.c) and test programs (tests/);
            build.sh needs zig (pip install ziglang)
tools/      mkdisk.py (disk images), gen_sintab.py, browser_test.py (GPU check)
web/        browser front end: machine viewer + capability report
  horizon.js  runtime shared by the page and the Node test (JIT dispatch)
  test.mjs    CI check: JIT vs interpreter, correctness and speed
```

## Build locally

```sh
cd programs && for p in fib primes bench smc; do nasm -f bin $p.asm -o $p.bin; done
cd .. && os/build.sh && win/build.sh
cd core && cargo test --release
cargo build --release --target wasm32-unknown-unknown
```

Then serve `web/` with `horizon_core.wasm` and `programs/*.bin` beside it.

## Ground rules

- Every milestone has tests; nothing counts as working until they pass.
- Program results are checked against values computed outside the emulator.
- Benchmarks record the device and browser they ran on.
- Known limits are stated, not hidden: ordinary browsers cannot send raw
  TCP/UDP, and anti-cheat or anti-tamper systems are left alone.

## How the JIT works (Milestone 2)

`core/src/jit.rs` turns a run of guest instructions into a small WebAssembly
module that the browser compiles to native code:

- guest registers live in WebAssembly locals while a block runs;
- a block that jumps back to its own start becomes a native loop, so hot
  loops stay inside WebAssembly;
- arithmetic flags are computed lazily, only when something reads them;
- every memory access is bounds-checked, and a write to a page holding
  translated code hands control back so the cache can be flushed
  (self-modifying code stays correct);
- anything the translator does not handle runs in the interpreter.

Correctness is checked by running every program, plus a fuzzer of random
instruction blocks (3,000 per CI run; `HORIZON_FUZZ=cases:seed` for more),
through both the interpreter and the JIT and requiring identical registers,
flags, memory, instruction counts and output. CI also runs the programs in
Node (V8) and fails if the JIT is under 3× the interpreter on `bench`.

## Implemented instructions (Milestone 1)

ALU (`add or adc sbb and sub xor cmp`, all forms), `test`, `inc dec not neg`,
`mul imul div idiv`, shifts and rotates (`shl shr sar rol ror`), `mov` (all
integer forms incl. 64-bit immediates), `movzx movsx movsxd lea xchg`,
`push pop call ret jmp jcc setcc cmovcc`, `cbw/cwde/cdqe cwd/cdq/cqo`,
`cpuid` (minimal), `hlt`, `nop`, `out` to port 0xE9. REX, operand-size
prefix, SIB and RIP-relative addressing are supported.
