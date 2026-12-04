//! Differential testing against real hardware: each instruction runs on the
//! x86-64 CPU this test runs on and on HORIZON's CPU with the same random
//! inputs (including NaNs, infinities, denormals, signed zeros and integer
//! edge cases); registers, flags and memory must match bit for bit.
//!
//! Only flags the architecture defines for each instruction are compared.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use horizon_core::cpu::{Cpu, NoIo};
use horizon_core::memory::Memory;

const PRE: &[u8] = &[
    0x53, 0x41, 0x54, 0x49, 0x89, 0xfc, 0xf3, 0x41, 0x0f, 0x6f, 0x04, 0x24, 0xf3, 0x41, 0x0f, 0x6f, 0x4c, 0x24, 0x10, 0xf3, 0x41, 0x0f, 0x6f, 0x54,
    0x24, 0x20, 0xf3, 0x41, 0x0f, 0x6f, 0x5c, 0x24, 0x30, 0x49, 0x8b, 0x44, 0x24, 0x40, 0x49, 0x8b, 0x5c, 0x24, 0x48, 0x49, 0x8b, 0x4c, 0x24, 0x50,
    0x49, 0x8b, 0x54, 0x24, 0x58, 0x49, 0x8d, 0xb4, 0x24, 0x80, 0x00, 0x00, 0x00, 0x41, 0xff, 0x74, 0x24, 0x60, 0x9d,
];
const POST: &[u8] = &[
    0x9c, 0x41, 0x8f, 0x44, 0x24, 0x60, 0xf3, 0x41, 0x0f, 0x7f, 0x04, 0x24, 0xf3, 0x41, 0x0f, 0x7f, 0x4c, 0x24, 0x10, 0xf3, 0x41, 0x0f, 0x7f, 0x54,
    0x24, 0x20, 0xf3, 0x41, 0x0f, 0x7f, 0x5c, 0x24, 0x30, 0x49, 0x89, 0x44, 0x24, 0x40, 0x49, 0x89, 0x5c, 0x24, 0x48, 0x49, 0x89, 0x4c, 0x24, 0x50,
    0x49, 0x89, 0x54, 0x24, 0x58, 0x41, 0x5c, 0x5b, 0xc3,
];

/// Layout shared with PRE/POST: xmm0-3, rax rbx rcx rdx, rflags, pad, 64-byte buffer.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Debug)]
struct State {
    xmm: [u128; 4],
    gpr: [u64; 4],
    flags: u64,
    pad: [u64; 3],
    buf: [u8; 64],
}

struct Native {
    page: *mut u8,
}

impl Native {
    fn new() -> Self {
        let page = unsafe {
            libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0)
        };
        assert_ne!(page, libc::MAP_FAILED);
        Native { page: page as *mut u8 }
    }
    fn run(&self, insn: &[u8], s: &mut State) {
        let code: Vec<u8> = [PRE, insn, POST].concat();
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), self.page, code.len());
            let f: extern "C" fn(*mut State) = std::mem::transmute(self.page);
            f(s);
        }
    }
}

fn emulate(insn: &[u8], s: &mut State) {
    let mut mem = Memory::new(1 << 16);
    let mut cpu = Cpu::new();
    mem.load(0x1000, insn).unwrap();
    mem.load(0x8000, &s.buf).unwrap();
    cpu.reset(0x1000, 0xf000);
    cpu.xmm[..4].copy_from_slice(&s.xmm);
    cpu.regs[0] = s.gpr[0];
    cpu.regs[3] = s.gpr[1];
    cpu.regs[1] = s.gpr[2];
    cpu.regs[2] = s.gpr[3];
    cpu.regs[6] = 0x8000;
    cpu.rflags = s.flags;
    cpu.step(&mut mem, &mut NoIo).unwrap_or_else(|e| panic!("emulator raised {e:?} for {insn:02x?}"));
    s.xmm.copy_from_slice(&cpu.xmm[..4]);
    s.gpr = [cpu.regs[0], cpu.regs[3], cpu.regs[1], cpu.regs[2]];
    s.flags = cpu.rflags;
    s.buf.copy_from_slice(mem.slice(0x8000, 64).unwrap());
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[(self.next() % v.len() as u64) as usize]
    }
}

const F64S: &[u64] = &[
    0, 1 << 63, 0x3ff0_0000_0000_0000, 0xbff0_0000_0000_0000, 0x3ff8_0000_0000_0000, 0xc004_0000_0000_0000, 0x7e45_d8b9_0a85_6e8c,
    0x8000_0000_0000_0001, 0x0008_0000_0000_0000, 0x7ff0_0000_0000_0000, 0xfff0_0000_0000_0000, 0x7ff8_0000_0000_0000, 0x7ff0_0000_0000_0001,
    0xfff8_0000_0000_1234, 0x41e0_0000_0000_0000, 0xc1e0_0000_0000_0000, 0x43e0_0000_0000_0000, 0x4202_a05f_2000_0000, 0x3fe0_0000_0000_0000,
    0x4004_0000_0000_0000, 0xbff8_0000_0000_0000, 0x40fe_240c_9fbe_76c9, 0x3fd5_5555_5555_5555, 0x4330_0000_0000_0001,
];
const F32S: &[u32] = &[
    0, 0x8000_0000, 0x3f80_0000, 0xbf80_0000, 0x3fc0_0000, 0xc020_0000, 0x7f7f_ffff, 0x0000_0001, 0x8040_0000, 0x7f80_0000, 0xff80_0000,
    0x7fc0_0000, 0x7f80_0001, 0xffc0_1234, 0x4f00_0000, 0xcf00_0000, 0x3f00_0000, 0x4020_0000, 0xbfc0_0000, 0x4b00_0001, 0x3eaa_aaab,
];
const INTS: &[u64] = &[0, 1, u64::MAX, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x7fff_ffff_ffff_ffff, 1 << 63, 0x8000, 0x7f, 0x80, 0xff, 63, 64, 31, 32];

fn rand_xmm(r: &mut Rng) -> u128 {
    match r.next() % 5 {
        0 => r.next() as u128 | (r.next() as u128) << 64,
        1 => (0..4).map(|i| (r.pick(F32S) as u128) << (32 * i)).sum(),
        2 => r.pick(F64S) as u128 | (r.pick(F64S) as u128) << 64,
        3 => (0..8).map(|i| ((r.pick(INTS) & 0xffff) as u128) << (16 * i)).sum(),
        _ => (0..2).map(|i| (r.pick(INTS) as u128) << (64 * i)).sum(),
    }
}

fn rand_state(r: &mut Rng) -> State {
    let mut buf = [0u8; 64];
    for c in buf.chunks_mut(16) {
        c.copy_from_slice(&rand_xmm(r).to_le_bytes());
    }
    State {
        xmm: [rand_xmm(r), rand_xmm(r), rand_xmm(r), rand_xmm(r)],
        gpr: [0; 4].map(|_| if r.next() % 2 == 0 { r.pick(INTS) } else { r.next() >> (r.next() % 64) }),
        flags: 0x202 | (r.next() & 0x8d5),
        pad: [0; 3],
        buf,
    }
}

const CF: u64 = 1;
const PF: u64 = 4;
const ZF: u64 = 0x40;
const SF: u64 = 0x80;
const OF: u64 = 0x800;
const ALL: u64 = CF | PF | ZF | SF | OF;

#[derive(Clone, Copy)]
enum Src {
    /// xmm register or 16-byte-aligned memory of this many bytes
    X(u8),
    /// xmm register only
    XReg,
    /// general register (or memory of this many bytes)
    G(#[allow(dead_code)] u8),
    /// memory only (stores)
    Mem,
    /// general register only
    GReg,
}

/// (prefix, opcode bytes, source kind, has imm8, REX.W variants, flags compared)
type T = (u8, &'static [u8], Src, bool, bool, u64);

fn templates() -> Vec<T> {
    use Src::*;
    let mut t: Vec<T> = vec![
        (0, &[0x0f, 0x10], X(16), false, false, 0),
        (0x66, &[0x0f, 0x10], X(16), false, false, 0),
        (0xf3, &[0x0f, 0x10], X(4), false, false, 0),
        (0xf2, &[0x0f, 0x10], X(8), false, false, 0),
        (0, &[0x0f, 0x28], X(16), false, false, 0),
        (0x66, &[0x0f, 0x6f], X(16), false, false, 0),
        (0xf3, &[0x0f, 0x6f], X(16), false, false, 0),
        (0, &[0x0f, 0x11], Mem, false, false, 0),
        (0xf3, &[0x0f, 0x11], Mem, false, false, 0),
        (0xf2, &[0x0f, 0x11], Mem, false, false, 0),
        (0xf3, &[0x0f, 0x11], XReg, false, false, 0),
        (0xf2, &[0x0f, 0x11], XReg, false, false, 0),
        (0, &[0x0f, 0x29], Mem, false, false, 0),
        (0x66, &[0x0f, 0x7f], Mem, false, false, 0),
        (0x66, &[0x0f, 0xd6], Mem, false, false, 0),
        (0x66, &[0x0f, 0xd6], XReg, false, false, 0),
        (0, &[0x0f, 0x12], XReg, false, false, 0),
        (0, &[0x0f, 0x16], XReg, false, false, 0),
        (0, &[0x0f, 0x12], Mem, false, false, 0),
        (0x66, &[0x0f, 0x16], Mem, false, false, 0),
        (0, &[0x0f, 0x13], Mem, false, false, 0),
        (0x66, &[0x0f, 0x17], Mem, false, false, 0),
        (0xf3, &[0x0f, 0x7e], X(8), false, false, 0),
        (0x66, &[0x0f, 0x6e], G(4), false, true, 0),
        (0x66, &[0x0f, 0x7e], G(4), false, true, 0),
        (0, &[0x0f, 0x50], XReg, false, false, 0),
        (0x66, &[0x0f, 0x50], XReg, false, false, 0),
        (0x66, &[0x0f, 0xd7], XReg, false, false, 0),
        (0x66, &[0x0f, 0xc4], G(2), true, false, 0),
        (0x66, &[0x0f, 0xc5], XReg, true, false, 0),
        (0xf3, &[0x0f, 0x2a], G(4), false, true, 0),
        (0xf2, &[0x0f, 0x2a], G(4), false, true, 0),
        (0xf3, &[0x0f, 0x2c], X(4), false, true, 0),
        (0xf2, &[0x0f, 0x2c], X(8), false, true, 0),
        (0xf3, &[0x0f, 0x2d], X(4), false, true, 0),
        (0xf2, &[0x0f, 0x2d], X(8), false, true, 0),
        (0, &[0x0f, 0x2e], X(4), false, false, ALL),
        (0, &[0x0f, 0x2f], X(4), false, false, ALL),
        (0x66, &[0x0f, 0x2e], X(8), false, false, ALL),
        (0x66, &[0x0f, 0x2f], X(8), false, false, ALL),
        (0xf3, &[0x0f, 0x5a], X(4), false, false, 0),
        (0xf2, &[0x0f, 0x5a], X(8), false, false, 0),
        (0, &[0x0f, 0x5a], X(8), false, false, 0),
        (0x66, &[0x0f, 0x5a], X(16), false, false, 0),
        (0, &[0x0f, 0x5b], X(16), false, false, 0),
        (0x66, &[0x0f, 0x5b], X(16), false, false, 0),
        (0xf3, &[0x0f, 0x5b], X(16), false, false, 0),
        (0x66, &[0x0f, 0xe6], X(16), false, false, 0),
        (0xf2, &[0x0f, 0xe6], X(16), false, false, 0),
        (0xf3, &[0x0f, 0xe6], X(8), false, false, 0),
        (0, &[0x0f, 0x14], X(16), false, false, 0),
        (0, &[0x0f, 0x15], X(16), false, false, 0),
        (0x66, &[0x0f, 0x14], X(16), false, false, 0),
        (0x66, &[0x0f, 0x15], X(16), false, false, 0),
        (0, &[0x0f, 0xc6], X(16), true, false, 0),
        (0x66, &[0x0f, 0xc6], X(16), true, false, 0),
        (0x66, &[0x0f, 0x70], X(16), true, false, 0),
        (0xf2, &[0x0f, 0x70], X(16), true, false, 0),
        (0xf3, &[0x0f, 0x70], X(16), true, false, 0),
    ];
    for op in [0x51u8, 0x58, 0x59, 0x5c, 0x5d, 0x5e, 0x5f] {
        let o: &'static [u8] = Box::leak(Box::new([0x0f, op]));
        t.push((0, o, Src::X(16), false, false, 0));
        t.push((0x66, o, Src::X(16), false, false, 0));
        t.push((0xf3, o, Src::X(4), false, false, 0));
        t.push((0xf2, o, Src::X(8), false, false, 0));
    }
    for op in [0x54u8, 0x55, 0x56, 0x57] {
        let o: &'static [u8] = Box::leak(Box::new([0x0f, op]));
        t.push((0, o, Src::X(16), false, false, 0));
        t.push((0x66, o, Src::X(16), false, false, 0));
    }
    for (p, n) in [(0u8, 16u8), (0x66, 16), (0xf3, 4), (0xf2, 8)] {
        t.push((p, &[0x0f, 0xc2], Src::X(n), true, false, 0));
    }
    for op in (0x60u8..=0x6d)
        .chain(0x74..=0x76)
        .chain(0xd1..=0xd5)
        .chain(0xd8..=0xdf)
        .chain(0xe0..=0xe5)
        .chain(0xe8..=0xef)
        .chain(0xf1..=0xf6)
        .chain(0xf8..=0xfe)
    {
        if matches!(op, 0xd6 | 0xd7 | 0xe6 | 0xe7) {
            continue;
        }
        let o: &'static [u8] = Box::leak(Box::new([0x0f, op]));
        t.push((0x66, o, Src::X(16), false, false, 0));
    }
    // integer instructions (flags: only those the architecture defines)
    let int: Vec<(&'static [u8], u64)> = vec![
        (&[0x01], ALL), (&[0x09], ALL), (&[0x11], ALL), (&[0x19], ALL), (&[0x21], ALL), (&[0x29], ALL), (&[0x31], ALL), (&[0x39], ALL),
        (&[0x85], ALL), (&[0x87], ALL), (&[0x0f, 0xaf], CF | OF), (&[0x0f, 0xb1], ALL), (&[0x0f, 0xc1], ALL), (&[0x0f, 0xa3], CF),
        (&[0x0f, 0xab], CF), (&[0x0f, 0xb3], CF), (&[0x0f, 0xbb], CF), (&[0x0f, 0x44], 0), (&[0x0f, 0x4f], 0), (&[0x0f, 0x42], 0),
    ];
    for (o, f) in int {
        // bit-test with a memory operand can address far outside the buffer
        let src = if o.len() == 2 && matches!(o[1], 0xa3 | 0xab | 0xb3 | 0xbb) { Src::GReg } else { Src::G(8) };
        t.push((0, o, src, false, true, f));
    }
    t
}

/// Encode one random instance of template `t`.
fn instance(r: &mut Rng, t: &T) -> (Vec<u8>, u64) {
    let &(pfx, op, src, imm, wvar, flags) = t;
    let reg = (r.next() % 4) as u8;
    let mut b = Vec::new();
    if pfx != 0 {
        b.push(pfx);
    }
    let w = wvar && r.next() % 2 == 0;
    if w {
        b.push(0x48);
    }
    b.extend_from_slice(op);
    let mem = match src {
        Src::Mem => true,
        Src::XReg | Src::GReg => false,
        _ => r.next() % 3 == 0,
    };
    let rm = (r.next() % 4) as u8;
    if mem {
        b.push(0x40 | reg << 3 | 6); // [rsi + disp8]
        b.push((r.next() % 4) as u8 * 16);
    } else {
        b.push(0xc0 | reg << 3 | rm);
    }
    if imm {
        b.push(r.next() as u8);
    }
    (b, flags)
}

#[test]
fn matches_real_cpu() {
    let n: usize = std::env::var("HORIZON_NATIVE").ok().and_then(|s| s.parse().ok()).unwrap_or(200);
    let native = Native::new();
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let ts = templates();
    let mut checked = 0;
    for t in &ts {
        for _ in 0..n {
            let (insn, fmask) = instance(&mut r, t);
            let start = rand_state(&mut r);
            let (mut a, mut b) = (start, start);
            native.run(&insn, &mut a);
            emulate(&insn, &mut b);
            a.flags &= fmask | 0;
            b.flags &= fmask;
            if a != b {
                let diff = |x: u128, y: u128| if x == y { String::new() } else { format!("{x:032x} (cpu) vs {y:032x} (horizon)") };
                panic!(
                    "{insn:02x?} differs\ninput {start:x?}\nxmm: {:?}\ngpr cpu {:x?} horizon {:x?}\nflags cpu {:x} horizon {:x}\nmem equal: {}",
                    (0..4).map(|i| diff(a.xmm[i], b.xmm[i])).collect::<Vec<_>>(),
                    a.gpr, b.gpr, a.flags, b.flags, a.buf == b.buf
                );
            }
            checked += 1;
        }
    }
    eprintln!("{checked} instructions matched the real CPU ({} forms)", ts.len());
}
