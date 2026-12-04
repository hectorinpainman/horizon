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
| 2 | WebAssembly block translator (JIT), ≥3× the interpreter | Done (see CI table) |
| 3 | Virtual computer: paging, interrupts, devices, storage | Next |
| 4 | Graphics IR (WebGPU + WebGL2) and guest networking stack | Planned |
| 5 | PE32+ loader and selected Win32 APIs | Planned |

## Layout

```
core/       Rust engine (cpu.rs, memory.rs), WASM exports in lib.rs
  tests/    instruction tests and end-to-end program tests
programs/   x86-64 test programs (NASM); output goes to debug port 0xE9
web/        browser front end: machine viewer + capability report
  horizon.js  runtime shared by the page and the Node test (JIT dispatch)
  test.mjs    CI check: JIT vs interpreter, correctness and speed
```

## Build locally

```sh
cd programs && for p in fib primes bench smc; do nasm -f bin $p.asm -o $p.bin; done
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
