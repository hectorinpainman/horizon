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
| 2 | WebAssembly block translator (JIT), ≥3× the interpreter | Next |
| 3 | Virtual computer: paging, interrupts, devices, storage | Planned |
| 4 | Graphics IR (WebGPU + WebGL2) and guest networking stack | Planned |
| 5 | PE32+ loader and selected Win32 APIs | Planned |

## Layout

```
core/       Rust engine (cpu.rs, memory.rs), WASM exports in lib.rs
  tests/    instruction tests and end-to-end program tests
programs/   x86-64 test programs (NASM); output goes to debug port 0xE9
web/        browser front end: machine viewer + capability report
```

## Build locally

```sh
cd programs && for p in fib primes bench; do nasm -f bin $p.asm -o $p.bin; done
cd ../core && cargo test --release
cargo build --release --target wasm32-unknown-unknown
```

Then serve `web/` with `horizon_core.wasm` and `programs/*.bin` beside it.

## Ground rules

- Every milestone has tests; nothing counts as working until they pass.
- Program results are checked against values computed outside the emulator.
- Benchmarks record the device and browser they ran on.
- Known limits are stated, not hidden: ordinary browsers cannot send raw
  TCP/UDP, and anti-cheat or anti-tamper systems are left alone.

## Implemented instructions (Milestone 1)

ALU (`add or adc sbb and sub xor cmp`, all forms), `test`, `inc dec not neg`,
`mul imul div idiv`, shifts and rotates (`shl shr sar rol ror`), `mov` (all
integer forms incl. 64-bit immediates), `movzx movsx movsxd lea xchg`,
`push pop call ret jmp jcc setcc cmovcc`, `cbw/cwde/cdqe cwd/cdq/cqo`,
`cpuid` (minimal), `hlt`, `nop`, `out` to port 0xE9. REX, operand-size
prefix, SIB and RIP-relative addressing are supported.
