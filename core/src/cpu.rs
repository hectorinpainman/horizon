//! x86-64 CPU: interpreter (Milestone 1) plus system architecture
//! (Milestone 3): privilege levels, 4-level paging with a software TLB,
//! interrupts and exceptions through the IDT, syscall/sysret, port I/O.
//!
//! The machine starts in 64-bit mode at CPL 0 with paging off (addresses
//! are physical). Setting CR0.PG turns on x86-64 4-level paging.

use crate::memory::{Fault, Memory};

mod sse;
mod x87;
pub use x87::Fpu;

pub const CF: u64 = 1 << 0;
pub const PF: u64 = 1 << 2;
pub const ZF: u64 = 1 << 6;
pub const SF: u64 = 1 << 7;
pub const OF: u64 = 1 << 11;

/// Port that guest programs write characters to (Bochs/QEMU debug-console convention).
pub const DEBUG_PORT: u16 = 0xE9;

pub const IF: u64 = 1 << 9;
pub const DF: u64 = 1 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    /// `hlt` with interrupts off, or power off.
    Halt,
    /// Physical address outside RAM (a machine error, not a guest #PF).
    Bus(Fault),
    PageFault { addr: u64, code: u32 },
    InvalidOpcode { rip: u64, opcode: u32 },
    DivideError { rip: u64 },
    GeneralProtection { code: u32 },
    /// An exception could not be delivered even as a double fault.
    TripleFault,
    /// The HORIZON hypercall instruction (0F 3F), handled by the host.
    Hypercall,
}

impl Exception {
    /// Interrupt vector and optional error code, for delivery to the guest.
    pub fn vector(&self) -> Option<(u8, Option<u32>)> {
        match *self {
            Exception::DivideError { .. } => Some((0, None)),
            Exception::InvalidOpcode { .. } => Some((6, None)),
            Exception::GeneralProtection { code } => Some((13, Some(code))),
            Exception::PageFault { code, .. } => Some((14, Some(code))),
            _ => None,
        }
    }
}

impl From<Fault> for Exception {
    fn from(f: Fault) -> Self {
        Exception::Bus(f)
    }
}

/// Port I/O devices (everything except the debug console on 0xE9).
pub trait Io {
    fn port_in(&mut self, port: u16, size: u8) -> u64;
    /// `now` is the guest instruction count at this instruction.
    fn port_out(&mut self, port: u16, size: u8, val: u64, mem: &mut Memory, now: u64);
}

/// No devices (used by tests that only need a CPU).
pub struct NoIo;
impl Io for NoIo {
    fn port_in(&mut self, _: u16, _: u8) -> u64 {
        0
    }
    fn port_out(&mut self, _: u16, _: u8, _: u64, _: &mut Memory, _: u64) {}
}

// ---- software TLB, shared with JIT-generated code ----

pub const TLB_SIZE: usize = 1024;
pub const TLB_W: u32 = 8 * TLB_SIZE as u32;
pub const TLB_X: u32 = 16 * TLB_SIZE as u32;
pub const TLB_PHYS: u32 = 24 * TLB_SIZE as u32;

/// Entry i covers virtual page `vpn` when `tag == tlb_key(vpn, user)`.
/// Separate tag arrays say whether reads, writes and instruction fetches are
/// allowed; `phys` is the physical page address.
#[repr(C)]
pub struct Tlb {
    pub r: [u64; TLB_SIZE],
    pub w: [u64; TLB_SIZE],
    pub x: [u64; TLB_SIZE],
    pub phys: [u64; TLB_SIZE],
}

/// The TLB, either owned or placed in memory the host provides (tests put
/// it inside a WebAssembly memory so generated code can see it).
pub struct TlbRef {
    ptr: *mut Tlb,
    _own: Option<Box<Tlb>>,
}

impl TlbRef {
    fn new() -> Self {
        let mut b = Box::new(Tlb { r: [0; TLB_SIZE], w: [0; TLB_SIZE], x: [0; TLB_SIZE], phys: [0; TLB_SIZE] });
        TlbRef { ptr: &mut *b, _own: Some(b) }
    }
    /// # Safety
    /// `ptr` must stay valid, aligned and unmoved while the CPU uses it.
    pub unsafe fn from_raw(ptr: *mut Tlb) -> Self {
        TlbRef { ptr, _own: None }
    }
    pub fn addr(&self) -> usize {
        self.ptr as usize
    }
}

impl std::ops::Deref for TlbRef {
    type Target = Tlb;
    fn deref(&self) -> &Tlb {
        unsafe { &*self.ptr }
    }
}
impl std::ops::DerefMut for TlbRef {
    fn deref_mut(&mut self) -> &mut Tlb {
        unsafe { &mut *self.ptr }
    }
}

#[inline]
pub fn tlb_key(vpn: u64, user: bool) -> u64 {
    ((vpn << 1) | user as u64) + 1
}

#[derive(Clone, Copy, PartialEq)]
pub enum Acc {
    Read,
    Write,
    Exec,
}

pub const MSR_EFER: u32 = 0xC000_0080;
pub const MSR_STAR: u32 = 0xC000_0081;
pub const MSR_LSTAR: u32 = 0xC000_0082;
pub const MSR_SFMASK: u32 = 0xC000_0084;
pub const MSR_FS_BASE: u32 = 0xC000_0100;
pub const MSR_GS_BASE: u32 = 0xC000_0101;
pub const MSR_KGS_BASE: u32 = 0xC000_0102;

pub const CR0_PG: u64 = 1 << 31;
pub const CR0_WP: u64 = 1 << 16;
pub const EFER_SCE: u64 = 1;
pub const EFER_NXE: u64 = 1 << 11;

type R<T> = Result<T, Exception>;

const GP0: Exception = Exception::GeneralProtection { code: 0 };

#[derive(Clone, Copy)]
enum Rm {
    Reg(u8),
    /// Effective address without RIP; `bool` = RIP-relative.
    Mem(u64, bool),
}

#[derive(Clone, Copy)]
struct ModRm {
    reg: u8,
    rm: Rm,
}

/// The first five fields are read and written directly by JIT-generated
/// code, so their layout is fixed: regs at 0, rip at 128, rflags at 136,
/// icount at 144, cpl at 152.
#[repr(C)]
pub struct Cpu {
    pub regs: [u64; 16],
    pub rip: u64,
    pub rflags: u64,
    pub icount: u64,
    pub cpl: u64,
    pub output: Vec<u8>,
    /// Set by `step` when the instruction was a jump, call or return.
    pub branched: bool,
    /// `hlt` executed with interrupts on: waiting for an interrupt.
    pub idle: bool,
    /// Interrupts are held off for one instruction after `sti`.
    pub inhibit: bool,
    pub cr0: u64,
    pub cr2: u64,
    pub cr3: u64,
    pub cr4: u64,
    pub efer: u64,
    pub star: u64,
    pub lstar: u64,
    pub sfmask: u64,
    pub fs_base: u64,
    pub gs_base: u64,
    pub kgs_base: u64,
    pub gdt: (u64, u16),
    pub idt: (u64, u16),
    pub tr_base: u64,
    pub cs: u16,
    pub ss: u16,
    /// Bumped whenever address translation changes (CR3 write, invlpg,
    /// paging switched); translated blocks must then be discarded.
    pub map_gen: u64,
    pub tlb: TlbRef,
    rex: u8,
    seg: u64,
    /// The last instruction may have made an interrupt deliverable (device
    /// write, or interrupts switched on): the run loop must stop and check.
    pub recheck: bool,
    /// SSE registers and control/status.
    pub xmm: [u128; 16],
    pub mxcsr: u32,
    /// x87 floating-point unit.
    pub fpu: Fpu,
    /// Last code page used by fetch: (virtual page | 1, physical page, map_gen, cpl).
    fcache: (u64, u64, u64, u64),
}

pub const OFF_RIP: u32 = 128;
pub const OFF_RFLAGS: u32 = 136;
pub const OFF_ICOUNT: u32 = 144;
pub const OFF_CPL: u32 = 152;

#[inline]
fn mask(size: u8) -> u64 {
    if size == 8 { u64::MAX } else { (1u64 << (size as u32 * 8)) - 1 }
}

#[inline]
fn sign_bit(size: u8) -> u64 {
    1u64 << (size as u32 * 8 - 1)
}

#[inline]
fn sx(v: u64, size: u8) -> u64 {
    match size {
        1 => v as u8 as i8 as i64 as u64,
        2 => v as u16 as i16 as i64 as u64,
        4 => v as u32 as i32 as i64 as u64,
        _ => v,
    }
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Cpu {
            regs: [0; 16],
            rip: 0,
            rflags: 0x2,
            icount: 0,
            cpl: 0,
            output: Vec::new(),
            branched: false,
            idle: false,
            inhibit: false,
            cr0: 0,
            cr2: 0,
            cr3: 0,
            cr4: 0,
            efer: 0,
            star: 0,
            lstar: 0,
            sfmask: 0,
            fs_base: 0,
            gs_base: 0,
            kgs_base: 0,
            gdt: (0, 0),
            idt: (0, 0),
            tr_base: 0,
            cs: 0x08,
            ss: 0x10,
            map_gen: 0,
            tlb: TlbRef::new(),
            rex: 0,
            seg: 0,
            recheck: false,
            xmm: [0; 16],
            mxcsr: 0x1f80,
            fpu: Fpu::default(),
            fcache: (0, 0, 0, 0),
        }
    }

    /// Reset to the power-on state, keeping the TLB allocation (and so its
    /// address, which translated code refers to).
    pub fn reset(&mut self, entry: u64, stack: u64) {
        let tlb = std::mem::replace(&mut self.tlb, unsafe { TlbRef::from_raw(std::ptr::null_mut()) });
        let gen = self.map_gen + 1;
        *self = Cpu::new();
        self.tlb = tlb;
        self.flush_tlb();
        self.map_gen = gen;
        self.rip = entry;
        self.regs[4] = stack;
    }

    // ---------- fetch ----------
    #[inline]
    fn fetch(&mut self, mem: &mut Memory, size: u8) -> R<u64> {
        let off = self.rip & 0xfff;
        let tag = (self.rip & !0xfff) | 1;
        let v = if off + size as u64 <= 4096 && self.fcache.0 == tag && self.fcache.2 == self.map_gen && self.fcache.3 == self.cpl {
            mem.read(self.fcache.1 + off, size)?
        } else {
            let pa = self.translate(mem, self.rip, Acc::Exec)?;
            if off + size as u64 <= 4096 {
                self.fcache = (tag, pa & !0xfff, self.map_gen, self.cpl);
                mem.read(pa, size)?
            } else {
                self.vread(mem, self.rip, size, Acc::Exec)?
            }
        };
        self.rip = self.rip.wrapping_add(size as u64);
        Ok(v)
    }
    #[inline]
    fn imm(&mut self, mem: &mut Memory, size: u8) -> R<u64> {
        // immediates are at most 32 bits and sign-extended for 64-bit operands
        let s = if size == 8 { 4 } else { size };
        Ok(sx(self.fetch(mem, s)?, s) & mask(size))
    }

    fn modrm(&mut self, mem: &mut Memory) -> R<ModRm> {
        let b = self.fetch(mem, 1)? as u8;
        let md = b >> 6;
        let reg = ((b >> 3) & 7) | ((self.rex & 4) << 1);
        let rm = b & 7;
        if md == 3 {
            return Ok(ModRm { reg, rm: Rm::Reg(rm | ((self.rex & 1) << 3)) });
        }
        let mut addr: u64 = 0;
        let mut riprel = false;
        if rm == 4 {
            let sib = self.fetch(mem, 1)? as u8;
            let scale = sib >> 6;
            let index = ((sib >> 3) & 7) | ((self.rex & 2) << 2);
            let base = sib & 7;
            if index != 4 {
                addr = self.regs[index as usize] << scale;
            }
            if base == 5 && md == 0 {
                addr = addr.wrapping_add(sx(self.fetch(mem, 4)?, 4));
            } else {
                addr = addr.wrapping_add(self.regs[(base | ((self.rex & 1) << 3)) as usize]);
            }
        } else if rm == 5 && md == 0 {
            addr = sx(self.fetch(mem, 4)?, 4);
            riprel = true;
        } else {
            addr = self.regs[(rm | ((self.rex & 1) << 3)) as usize];
        }
        match md {
            1 => addr = addr.wrapping_add(sx(self.fetch(mem, 1)?, 1)),
            2 => addr = addr.wrapping_add(sx(self.fetch(mem, 4)?, 4)),
            _ => {}
        }
        Ok(ModRm { reg, rm: Rm::Mem(addr, riprel) })
    }

    /// Effective address. Called after the whole instruction is fetched,
    /// so `self.rip` already points at the next instruction.
    #[inline]
    fn ea(&self, rm: Rm) -> u64 {
        match rm {
            Rm::Mem(a, true) => a.wrapping_add(self.rip).wrapping_add(self.seg),
            Rm::Mem(a, false) => a.wrapping_add(self.seg),
            Rm::Reg(_) => 0,
        }
    }

    // ---------- registers ----------
    #[inline]
    pub fn get_reg(&self, n: u8, size: u8) -> u64 {
        if size == 1 && self.rex == 0 && (4..8).contains(&n) {
            return (self.regs[(n - 4) as usize] >> 8) & 0xff;
        }
        self.regs[n as usize] & mask(size)
    }
    #[inline]
    pub fn set_reg(&mut self, n: u8, size: u8, v: u64) {
        let r = &mut self.regs;
        match size {
            1 if self.rex == 0 && (4..8).contains(&n) => {
                let x = &mut r[(n - 4) as usize];
                *x = (*x & !0xff00) | ((v & 0xff) << 8);
            }
            1 => r[n as usize] = (r[n as usize] & !0xff) | (v & 0xff),
            2 => r[n as usize] = (r[n as usize] & !0xffff) | (v & 0xffff),
            4 => r[n as usize] = v & 0xffff_ffff,
            _ => r[n as usize] = v,
        }
    }
    #[inline]
    fn read_rm(&mut self, mem: &mut Memory, rm: Rm, size: u8) -> R<u64> {
        match rm {
            Rm::Reg(n) => Ok(self.get_reg(n, size)),
            _ => self.vread(mem, self.ea(rm), size, Acc::Read),
        }
    }
    #[inline]
    fn write_rm(&mut self, mem: &mut Memory, rm: Rm, size: u8, v: u64) -> R<()> {
        match rm {
            Rm::Reg(n) => {
                self.set_reg(n, size, v);
                Ok(())
            }
            _ => self.vwrite(mem, self.ea(rm), size, v),
        }
    }

    // ---------- stack ----------
    fn push(&mut self, mem: &mut Memory, v: u64) -> R<()> {
        let sp = self.regs[4].wrapping_sub(8);
        self.vwrite(mem, sp, 8, v)?;
        self.regs[4] = sp;
        Ok(())
    }
    fn pop(&mut self, mem: &mut Memory) -> R<u64> {
        let v = self.vread(mem, self.regs[4], 8, Acc::Read)?;
        self.regs[4] = self.regs[4].wrapping_add(8);
        Ok(v)
    }

    // ---------- flags ----------
    #[inline]
    fn set_szp(&mut self, res: u64, size: u8) {
        let r = res & mask(size);
        let mut f = self.rflags & !(ZF | SF | PF);
        if r == 0 { f |= ZF; }
        if r & sign_bit(size) != 0 { f |= SF; }
        if (r as u8).count_ones() % 2 == 0 { f |= PF; }
        self.rflags = f;
    }
    #[inline]
    fn set_cf_of(&mut self, cf: bool, of: bool) {
        self.rflags = (self.rflags & !(CF | OF)) | if cf { CF } else { 0 } | if of { OF } else { 0 };
    }
    #[inline]
    fn flag(&self, f: u64) -> bool {
        self.rflags & f != 0
    }

    pub fn cond(&self, cc: u8) -> bool {
        let r = match cc >> 1 {
            0 => self.flag(OF),
            1 => self.flag(CF),
            2 => self.flag(ZF),
            3 => self.flag(CF) || self.flag(ZF),
            4 => self.flag(SF),
            5 => self.flag(PF),
            6 => self.flag(SF) != self.flag(OF),
            _ => self.flag(ZF) || (self.flag(SF) != self.flag(OF)),
        };
        r ^ (cc & 1 != 0)
    }

    /// op: 0 add, 1 or, 2 adc, 3 sbb, 4 and, 5 sub, 6 xor, 7 cmp.
    /// Returns the result to write back, or None for cmp.
    fn alu(&mut self, op: u8, a: u64, b: u64, size: u8) -> Option<u64> {
        let m = mask(size);
        let sb = sign_bit(size);
        match op {
            0 | 2 => {
                let c = if op == 2 && self.flag(CF) { 1 } else { 0 };
                let full = a as u128 + b as u128 + c as u128;
                let r = (full as u64) & m;
                self.set_szp(r, size);
                self.set_cf_of(full > m as u128, (a ^ r) & (b ^ r) & sb != 0);
                Some(r)
            }
            3 | 5 | 7 => {
                let c = if op == 3 && self.flag(CF) { 1 } else { 0 };
                let r = a.wrapping_sub(b).wrapping_sub(c) & m;
                self.set_szp(r, size);
                self.set_cf_of((a as u128) < b as u128 + c as u128, (a ^ b) & (a ^ r) & sb != 0);
                if op == 7 { None } else { Some(r) }
            }
            _ => {
                let r = match op { 1 => a | b, 4 => a & b, _ => a ^ b } & m;
                self.set_szp(r, size);
                self.set_cf_of(false, false);
                Some(r)
            }
        }
    }

    fn shift(&mut self, op: u8, v: u64, count: u64, size: u8) -> u64 {
        let bits = size as u32 * 8;
        let c = (count & if size == 8 { 63 } else { 31 }) as u32;
        if c == 0 {
            return v;
        }
        let m = mask(size);
        let sb = sign_bit(size);
        let (r, cf) = match op {
            0 => {
                let k = c % bits;
                let r = if k == 0 { v } else { ((v << k) | (v >> (bits - k))) & m };
                (r, r & 1 != 0)
            }
            1 => {
                let k = c % bits;
                let r = if k == 0 { v } else { ((v >> k) | (v << (bits - k))) & m };
                (r, r & sb != 0)
            }
            4 | 6 => {
                let r = if c >= bits { 0 } else { (v << c) & m };
                let cf = c <= bits && (v >> (bits - c)) & 1 != 0;
                (r, cf)
            }
            5 => {
                let r = if c >= bits { 0 } else { v >> c };
                (r, (v >> (c - 1).min(63)) & 1 != 0)
            }
            _ => {
                let s = sx(v, size) as i64;
                let r = (s >> c.min(63)) as u64 & m;
                (r, (s >> (c - 1).min(63)) & 1 != 0)
            }
        };
        if op >= 4 {
            self.set_szp(r, size);
        }
        let of = match op {
            4 | 6 => ((r & sb != 0) as u8 ^ cf as u8) != 0,
            5 => v & sb != 0,
            7 => false,
            _ => self.flag(OF),
        };
        self.set_cf_of(cf, of);
        r
    }

    // ---------- execution ----------
    /// Run up to `max` instructions.
    pub fn run(&mut self, mem: &mut Memory, io: &mut dyn Io, max: u64) -> Result<u64, Exception> {
        let start = self.icount;
        for _ in 0..max {
            let rip = self.rip;
            if let Err(e) = self.step(mem, io) {
                if !matches!(e, Exception::Halt) {
                    self.rip = rip; // fault leaves RIP at the faulting instruction
                }
                return Err(e);
            }
            if self.idle || self.inhibit || self.recheck {
                break;
            }
        }
        Ok(self.icount - start)
    }

    /// Run until a jump, call or return has executed (or `max` instructions).
    pub fn run_block(&mut self, mem: &mut Memory, io: &mut dyn Io, max: u64) -> Result<u64, Exception> {
        let start = self.icount;
        for _ in 0..max {
            let rip = self.rip;
            if let Err(e) = self.step(mem, io) {
                if !matches!(e, Exception::Halt) {
                    self.rip = rip;
                }
                return Err(e);
            }
            if self.branched || self.idle || self.inhibit || self.recheck {
                break;
            }
        }
        Ok(self.icount - start)
    }

    pub fn step(&mut self, mem: &mut Memory, io: &mut dyn Io) -> R<()> {
        let start = self.rip;
        self.rex = 0;
        self.seg = 0;
        self.branched = false;
        self.inhibit = false;
        let if_before = self.rflags & IF;
        self.recheck = false;
        let mut op16 = false;
        let mut rep = false;
        let mut pfx = 0u8; // last of 66 / F2 / F3 (selects the SSE variant)
        let mut op = self.fetch(mem, 1)? as u8;
        loop {
            match op {
                0x66 => {
                    op16 = true;
                    pfx = 0x66;
                }
                0x64 => self.seg = self.fs_base,
                0x65 => self.seg = self.gs_base,
                0xf2 | 0xf3 => {
                    rep = true;
                    pfx = op;
                }
                0x2e | 0x3e | 0x26 | 0x36 | 0xf0 => {}
                _ => break,
            }
            op = self.fetch(mem, 1)? as u8;
        }
        if op & 0xf0 == 0x40 {
            self.rex = op;
            op = self.fetch(mem, 1)? as u8;
        }
        let w = self.rex & 8 != 0;
        let osz: u8 = if w { 8 } else if op16 { 2 } else { 4 };
        let ud = |opcode: u32| Exception::InvalidOpcode { rip: start, opcode };

        match op {
            // ALU r/m,r  r,r/m  acc,imm
            0x00..=0x3f if op & 7 < 6 && !matches!(op, 0x26 | 0x2e | 0x36 | 0x3e) => {
                let aop = op >> 3;
                let size = if op & 1 == 0 { 1 } else { osz };
                match op & 7 {
                    0 | 1 => {
                        let m = self.modrm(mem)?;
                        let a = self.read_rm(mem, m.rm, size)?;
                        let b = self.get_reg(m.reg, size);
                        if let Some(r) = self.alu(aop, a, b, size) {
                            self.write_rm(mem, m.rm, size, r)?;
                        }
                    }
                    2 | 3 => {
                        let m = self.modrm(mem)?;
                        let a = self.get_reg(m.reg, size);
                        let b = self.read_rm(mem, m.rm, size)?;
                        if let Some(r) = self.alu(aop, a, b, size) {
                            self.set_reg(m.reg, size, r);
                        }
                    }
                    _ => {
                        let b = self.imm(mem, size)?;
                        let a = self.get_reg(0, size);
                        if let Some(r) = self.alu(aop, a, b, size) {
                            self.set_reg(0, size, r);
                        }
                    }
                }
            }
            0x50..=0x57 => {
                let v = self.regs[((op & 7) | ((self.rex & 1) << 3)) as usize];
                self.push(mem, v)?;
            }
            0x58..=0x5f => {
                let v = self.pop(mem)?;
                self.regs[((op & 7) | ((self.rex & 1) << 3)) as usize] = v;
            }
            0x63 => {
                let m = self.modrm(mem)?;
                let v = sx(self.read_rm(mem, m.rm, 4)?, 4);
                self.set_reg(m.reg, osz, v);
            }
            0x68 => {
                let v = sx(self.fetch(mem, 4)?, 4);
                self.push(mem, v)?;
            }
            0x6a => {
                let v = sx(self.fetch(mem, 1)?, 1);
                self.push(mem, v)?;
            }
            0x69 | 0x6b => {
                let m = self.modrm(mem)?;
                let b = if op == 0x6b { sx(self.fetch(mem, 1)?, 1) } else { sx(self.fetch(mem, 4)?, 4) };
                let a = self.read_rm(mem, m.rm, osz)?;
                let r = self.imul2(a, b, osz);
                self.set_reg(m.reg, osz, r);
            }
            0x70..=0x7f => {
                let d = sx(self.fetch(mem, 1)?, 1);
                if self.cond(op & 0xf) {
                    self.rip = self.rip.wrapping_add(d);
                }
            }
            0x80 | 0x81 | 0x83 => {
                let size = if op == 0x80 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let b = if op == 0x83 { sx(self.fetch(mem, 1)?, 1) & mask(size) } else { self.imm(mem, size)? };
                let a = self.read_rm(mem, m.rm, size)?;
                if let Some(r) = self.alu(m.reg & 7, a, b, size) {
                    self.write_rm(mem, m.rm, size, r)?;
                }
            }
            0x84 | 0x85 => {
                let size = if op == 0x84 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let a = self.read_rm(mem, m.rm, size)?;
                let b = self.get_reg(m.reg, size);
                self.alu(4, a, b, size);
            }
            0x86 | 0x87 => {
                let size = if op == 0x86 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let a = self.read_rm(mem, m.rm, size)?;
                let b = self.get_reg(m.reg, size);
                self.write_rm(mem, m.rm, size, b)?;
                self.set_reg(m.reg, size, a);
            }
            0x88..=0x8b => {
                let size = if op & 1 == 0 { 1 } else { osz };
                let m = self.modrm(mem)?;
                if op & 2 == 0 {
                    let v = self.get_reg(m.reg, size);
                    self.write_rm(mem, m.rm, size, v)?;
                } else {
                    let v = self.read_rm(mem, m.rm, size)?;
                    self.set_reg(m.reg, size, v);
                }
            }
            0x8d => {
                let m = self.modrm(mem)?;
                if let Rm::Reg(_) = m.rm {
                    return Err(ud(0x8d));
                }
                let a = self.ea(m.rm);
                self.set_reg(m.reg, osz, a);
            }
            0x8f => {
                let m = self.modrm(mem)?;
                let v = self.pop(mem)?;
                self.write_rm(mem, m.rm, 8, v)?;
            }
            0x90 => {}
            0x98 => {
                let v = match osz { 8 => sx(self.regs[0], 4), 4 => sx(self.regs[0], 2), _ => sx(self.regs[0], 1) };
                self.set_reg(0, osz, v);
            }
            0x99 => {
                let neg = self.regs[0] & sign_bit(osz) != 0;
                self.set_reg(2, osz, if neg { u64::MAX } else { 0 });
            }
            0xa8 | 0xa9 => {
                let size = if op == 0xa8 { 1 } else { osz };
                let b = self.imm(mem, size)?;
                let a = self.get_reg(0, size);
                self.alu(4, a, b, size);
            }
            0xb0..=0xb7 => {
                let v = self.fetch(mem, 1)?;
                self.set_reg((op & 7) | ((self.rex & 1) << 3), 1, v);
            }
            0xb8..=0xbf => {
                let v = if w { self.fetch(mem, 8)? } else { self.fetch(mem, osz)? };
                self.set_reg((op & 7) | ((self.rex & 1) << 3), osz, v);
            }
            0xc0 | 0xc1 | 0xd0 | 0xd1 | 0xd2 | 0xd3 => {
                let size = if op & 1 == 0 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let count = match op {
                    0xc0 | 0xc1 => self.fetch(mem, 1)?,
                    0xd0 | 0xd1 => 1,
                    _ => self.regs[1] & 0xff,
                };
                let v = self.read_rm(mem, m.rm, size)?;
                let r = self.shift(m.reg & 7, v, count, size);
                self.write_rm(mem, m.rm, size, r)?;
            }
            0xc3 => self.rip = self.pop(mem)?,
            0xc6 | 0xc7 => {
                let size = if op == 0xc6 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let v = self.imm(mem, size)?;
                self.write_rm(mem, m.rm, size, v)?;
            }
            0xe4 | 0xe5 | 0xec | 0xed | 0xe6 | 0xe7 | 0xee | 0xef => {
                let port = if op & 8 == 0 { self.fetch(mem, 1)? as u16 } else { self.regs[2] as u16 };
                if self.cpl != 0 {
                    return Err(GP0);
                }
                let size = if op & 1 == 0 { 1 } else if op16 { 2 } else { 4 };
                if op & 2 == 0 {
                    let v = io.port_in(port, size);
                    self.set_reg(0, size, v);
                } else if port == DEBUG_PORT {
                    self.output.push(self.regs[0] as u8);
                } else {
                    let v = self.regs[0] & mask(size);
                    io.port_out(port, size, v, mem, self.icount);
                    self.recheck = true;
                }
            }
            0xe8 => {
                let d = sx(self.fetch(mem, 4)?, 4);
                let ret = self.rip;
                self.push(mem, ret)?;
                self.rip = self.rip.wrapping_add(d);
            }
            0xe9 => {
                let d = sx(self.fetch(mem, 4)?, 4);
                self.rip = self.rip.wrapping_add(d);
            }
            0xeb => {
                let d = sx(self.fetch(mem, 1)?, 1);
                self.rip = self.rip.wrapping_add(d);
            }
            0xf4 => {
                if self.cpl != 0 {
                    return Err(GP0);
                }
                self.icount += 1;
                if self.rflags & IF == 0 {
                    return Err(Exception::Halt);
                }
                self.idle = true;
                return Ok(());
            }
            0xfa | 0xfb => {
                if self.cpl != 0 {
                    return Err(GP0);
                }
                if op == 0xfa {
                    self.rflags &= !IF;
                } else {
                    self.inhibit = self.rflags & IF == 0;
                    self.rflags |= IF;
                }
            }
            0xfc => self.rflags &= !DF,
            0xfd => self.rflags |= DF,
            0x9c => {
                let f = self.rflags;
                self.push(mem, f & 0x3f_7fd5)?;
            }
            0x9d => {
                let v = self.pop(mem)?;
                let keep = if self.cpl == 0 { 0 } else { IF | 0x3000 };
                self.rflags = ((v & 0x3f_7fd5 & !keep) | (self.rflags & keep)) | 2;
            }
            0xcd => {
                let v = self.fetch(mem, 1)? as u8;
                self.icount += 1;
                self.software_interrupt(mem, v)?;
                self.branched = true;
                return Ok(());
            }
            0xcf => {
                if self.cpl != 0 {
                    return Err(GP0);
                }
                self.iret(mem)?;
            }
            0x8c => {
                let m = self.modrm(mem)?;
                let v = match m.reg & 7 { 1 => self.cs, 2 => self.ss, _ => 0 } as u64;
                self.write_rm(mem, m.rm, 2, v)?;
            }
            0x8e => {
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, 2)? as u16;
                if m.reg & 7 == 2 {
                    self.ss = v;
                }
            }
            0xa4..=0xa7 | 0xaa..=0xaf => self.string_op(mem, op, osz, if rep { pfx } else { 0 })?,
            0x9e => {
                // sahf
                let ah = (self.regs[0] >> 8) & 0xd5;
                self.rflags = (self.rflags & !0xd5) | ah;
            }
            0x9f => {
                // lahf
                let f = (self.rflags & 0xd5) | 2;
                self.regs[0] = (self.regs[0] & !0xff00) | (f << 8);
            }
            0xc9 => {
                // leave
                self.regs[4] = self.regs[5];
                self.regs[5] = self.pop(mem)?;
            }
            0xc2 => {
                let n = self.fetch(mem, 2)?;
                self.rip = self.pop(mem)?;
                self.regs[4] = self.regs[4].wrapping_add(n);
                self.branched = true;
            }
            0xe2 | 0xe3 => {
                let d = sx(self.fetch(mem, 1)?, 1);
                let take = if op == 0xe2 {
                    self.regs[1] = self.regs[1].wrapping_sub(1);
                    self.regs[1] != 0
                } else {
                    self.regs[1] == 0
                };
                if take {
                    self.rip = self.rip.wrapping_add(d);
                }
                self.branched = true;
            }
            0xcc => return Err(ud(0xcc)),
            0xf5 => self.rflags ^= CF,
            0xf8 => self.rflags &= !CF,
            0xf9 => self.rflags |= CF,
            0xf6 | 0xf7 => self.group3(mem, op, osz, start)?,
            0xfe | 0xff => {
                let size = if op == 0xfe { 1 } else { osz };
                let m = self.modrm(mem)?;
                match m.reg & 7 {
                    0 | 1 => {
                        let v = self.read_rm(mem, m.rm, size)?;
                        let cf = self.flag(CF);
                        let r = self.alu(if m.reg & 7 == 0 { 0 } else { 5 }, v, 1, size).unwrap();
                        let of = self.flag(OF);
                        self.set_cf_of(cf, of); // inc/dec preserve CF
                        self.write_rm(mem, m.rm, size, r)?;
                    }
                    2 if op == 0xff => {
                        let t = self.read_rm(mem, m.rm, 8)?;
                        let ret = self.rip;
                        self.push(mem, ret)?;
                        self.rip = t;
                    }
                    4 if op == 0xff => self.rip = self.read_rm(mem, m.rm, 8)?,
                    6 if op == 0xff => {
                        let v = self.read_rm(mem, m.rm, 8)?;
                        self.push(mem, v)?;
                    }
                    _ => return Err(ud(op as u32)),
                }
            }
            0x0f => self.two_byte(mem, osz, start, pfx)?,
            0xd8..=0xdf => self.x87(mem, op, start)?,
            _ => return Err(ud(op as u32)),
        }
        self.branched = matches!(op, 0x70..=0x7f | 0xc3 | 0xcf | 0xe8 | 0xe9 | 0xeb | 0xff | 0x0f);
        if self.rflags & IF > if_before {
            self.recheck = true;
        }
        self.icount += 1;
        Ok(())
    }

    fn imul2(&mut self, a: u64, b: u64, size: u8) -> u64 {
        let full = sx(a, size) as i64 as i128 * sx(b, size) as i64 as i128;
        let r = full as u64 & mask(size);
        let over = sx(r, size) as i64 as i128 != full;
        self.set_szp(r, size);
        self.set_cf_of(over, over);
        r
    }

    fn group3(&mut self, mem: &mut Memory, op: u8, osz: u8, start: u64) -> R<()> {
        let size = if op == 0xf6 { 1 } else { osz };
        let m = self.modrm(mem)?;
        let sub = m.reg & 7;
        if sub == 0 || sub == 1 {
            let b = self.imm(mem, size)?;
            let a = self.read_rm(mem, m.rm, size)?;
            self.alu(4, a, b, size);
            return Ok(());
        }
        let v = self.read_rm(mem, m.rm, size)?;
        let bits = size as u32 * 8;
        let msk = mask(size);
        match sub {
            2 => self.write_rm(mem, m.rm, size, !v & msk)?,
            3 => {
                let r = self.alu(5, 0, v, size).unwrap();
                self.write_rm(mem, m.rm, size, r)?;
            }
            4 | 5 => {
                let (lo, hi, over) = if sub == 4 {
                    let full = (self.get_reg(0, size) as u128) * (v as u128);
                    let hi = (full >> bits) as u64 & msk;
                    (full as u64 & msk, hi, hi != 0)
                } else {
                    let full = sx(self.get_reg(0, size), size) as i64 as i128 * sx(v, size) as i64 as i128;
                    let lo = full as u64 & msk;
                    ((lo), (full >> bits) as u64 & msk, sx(lo, size) as i64 as i128 != full)
                };
                if size == 1 {
                    self.set_reg(0, 2, (hi << 8) | lo);
                } else {
                    self.set_reg(0, size, lo);
                    self.set_reg(2, size, hi);
                }
                self.set_szp(lo, size);
                self.set_cf_of(over, over);
            }
            _ => {
                let de = Exception::DivideError { rip: start };
                if v == 0 {
                    return Err(de);
                }
                let (hi, lo) = if size == 1 {
                    ((self.regs[0] >> 8) & 0xff, self.regs[0] & 0xff)
                } else {
                    (self.get_reg(2, size), self.get_reg(0, size))
                };
                let dividend = ((hi as u128) << bits) | lo as u128;
                let (q, r) = if sub == 6 {
                    let q = dividend / v as u128;
                    if q > msk as u128 {
                        return Err(de);
                    }
                    (q as u64, (dividend % v as u128) as u64)
                } else {
                    // sign-extend the double-width dividend
                    let sh = 128 - 2 * bits;
                    let d = ((dividend << sh) as i128) >> sh;
                    let dv = sx(v, size) as i64 as i128;
                    let q = d / dv;
                    let lim = 1i128 << (bits - 1);
                    if q >= lim || q < -lim {
                        return Err(de);
                    }
                    (q as u64 & msk, (d % dv) as u64 & msk)
                };
                if size == 1 {
                    self.set_reg(0, 2, (r << 8) | q);
                } else {
                    self.set_reg(0, size, q);
                    self.set_reg(2, size, r);
                }
            }
        }
        Ok(())
    }

    fn two_byte(&mut self, mem: &mut Memory, osz: u8, start: u64, pfx: u8) -> R<()> {
        let op = self.fetch(mem, 1)? as u8;
        let priv_ok = self.cpl == 0;
        match op {
            0x1f => {
                self.modrm(mem)?; // multi-byte nop
            }
            0x0b => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f0b }),
            0x3f => return Err(Exception::Hypercall),
            0x00 => {
                let m = self.modrm(mem)?;
                if m.reg & 7 != 3 {
                    return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f00 });
                }
                if !priv_ok {
                    return Err(GP0);
                }
                let sel = self.read_rm(mem, m.rm, 2)?;
                self.load_tr(mem, sel as u16)?;
            }
            0x01 => {
                let m = self.modrm(mem)?;
                if !priv_ok {
                    return Err(GP0);
                }
                let sub = m.reg & 7;
                match (sub, m.rm) {
                    (2 | 3, Rm::Mem(..)) => {
                        let a = self.ea(m.rm);
                        let limit = self.vread(mem, a, 2, Acc::Read)? as u16;
                        let base = self.vread(mem, a + 2, 8, Acc::Read)?;
                        if sub == 2 { self.gdt = (base, limit) } else { self.idt = (base, limit) }
                    }
                    (0 | 1, Rm::Mem(..)) => {
                        let (base, limit) = if sub == 0 { self.gdt } else { self.idt };
                        let a = self.ea(m.rm);
                        self.vwrite(mem, a, 2, limit as u64)?;
                        self.vwrite(mem, a + 2, 8, base)?;
                    }
                    (7, Rm::Mem(..)) => {
                        let a = self.ea(m.rm);
                        self.invlpg(a);
                    }
                    (7, Rm::Reg(_)) => {
                        // swapgs (0f 01 f8)
                        std::mem::swap(&mut self.gs_base, &mut self.kgs_base);
                    }
                    _ => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f01 }),
                }
            }
            0x05 => {
                self.syscall()?;
                self.branched = true;
            }
            0x07 => {
                if !priv_ok {
                    return Err(GP0);
                }
                self.sysret();
                self.branched = true;
            }
            0x20 | 0x22 => {
                let m = self.modrm(mem)?;
                if !priv_ok {
                    return Err(GP0);
                }
                let gpr = match m.rm { Rm::Reg(n) => n, _ => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f00 | op as u32 }) };
                let cr = m.reg;
                if op == 0x20 {
                    let v = match cr { 0 => self.cr0, 2 => self.cr2, 3 => self.cr3, 4 => self.cr4, _ => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f20 }) };
                    self.regs[gpr as usize] = v;
                } else {
                    let v = self.regs[gpr as usize];
                    match cr {
                        0 => { self.cr0 = v; self.flush_tlb(); }
                        2 => self.cr2 = v,
                        3 => { self.cr3 = v; self.flush_tlb(); }
                        4 => { self.cr4 = v; self.flush_tlb(); }
                        _ => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f22 }),
                    }
                }
            }
            0x30 | 0x32 => {
                if !priv_ok {
                    return Err(GP0);
                }
                let msr = self.regs[1] as u32;
                if op == 0x30 {
                    let v = (self.regs[2] << 32) | (self.regs[0] & 0xffff_ffff);
                    self.wrmsr(msr, v)?;
                } else {
                    let v = self.rdmsr(msr)?;
                    self.regs[0] = v & 0xffff_ffff;
                    self.regs[2] = v >> 32;
                }
            }
            0x31 => {
                // rdtsc: instruction count stands in for the time-stamp counter
                self.regs[0] = self.icount & 0xffff_ffff;
                self.regs[2] = self.icount >> 32;
            }
            0x40..=0x4f => {
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, osz)?;
                if self.cond(op & 0xf) {
                    self.set_reg(m.reg, osz, v);
                } else if osz == 4 {
                    let cur = self.get_reg(m.reg, 4);
                    self.set_reg(m.reg, 4, cur); // 32-bit cmov always zero-extends
                }
            }
            0x80..=0x8f => {
                let d = sx(self.fetch(mem, 4)?, 4);
                if self.cond(op & 0xf) {
                    self.rip = self.rip.wrapping_add(d);
                }
            }
            0x90..=0x9f => {
                let m = self.modrm(mem)?;
                let v = self.cond(op & 0xf) as u64;
                self.write_rm(mem, m.rm, 1, v)?;
            }
            0xa2 => {
                // cpuid: "HorizonVM   "; leaf 1 reports FPU, TSC, CX8, CMOV,
                // FXSR, SSE, SSE2 and CX16 (the x86-64 baseline)
                let leaf = self.regs[0] as u32;
                let (a, b, c, d) = match leaf {
                    0 => (1u32, u32::from_le_bytes(*b"Hori"), u32::from_le_bytes(*b"  VM"), u32::from_le_bytes(*b"zon ")),
                    1 => (0x0006_0f00, 0x0001_0800, 1 << 13, (1 << 0) | (1 << 4) | (1 << 8) | (1 << 15) | (1 << 24) | (1 << 25) | (1 << 26)),
                    0x8000_0000 => (0x8000_0001, 0, 0, 0),
                    0x8000_0001 => (0, 0, 1, (1 << 29) | (1 << 20) | (1 << 11)), // LM, NX, SYSCALL, LAHF
                    _ => (0, 0, 0, 0),
                };
                self.regs[0] = a as u64;
                self.regs[3] = b as u64;
                self.regs[1] = c as u64;
                self.regs[2] = d as u64;
            }
            0xaf => {
                let m = self.modrm(mem)?;
                let a = self.get_reg(m.reg, osz);
                let b = self.read_rm(mem, m.rm, osz)?;
                let r = self.imul2(a, b, osz);
                self.set_reg(m.reg, osz, r);
            }
            0xb6 | 0xb7 | 0xbe | 0xbf => {
                let m = self.modrm(mem)?;
                let src = if op & 1 == 0 { 1 } else { 2 };
                let mut v = self.read_rm(mem, m.rm, src)?;
                if op >= 0xbe {
                    v = sx(v, src) & mask(osz);
                }
                self.set_reg(m.reg, osz, v);
            }
            0x18..=0x1e => {
                self.modrm(mem)?; // prefetch / hint nops / endbr64
            }
            0x0d => {
                self.modrm(mem)?;
            }
            0xb0 | 0xb1 => {
                // cmpxchg
                let size = if op == 0xb0 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, size)?;
                let acc = self.get_reg(0, size);
                self.alu(7, acc, v, size);
                if acc == v {
                    let r = self.get_reg(m.reg, size);
                    self.write_rm(mem, m.rm, size, r)?;
                } else {
                    if let Rm::Mem(..) = m.rm {
                        self.write_rm(mem, m.rm, size, v)?; // memory is always written back
                    }
                    self.set_reg(0, size, v);
                }
            }
            0xc0 | 0xc1 => {
                // xadd
                let size = if op == 0xc0 { 1 } else { osz };
                let m = self.modrm(mem)?;
                let a = self.read_rm(mem, m.rm, size)?;
                let b = self.get_reg(m.reg, size);
                let r = self.alu(0, a, b, size).unwrap();
                if let Rm::Mem(..) = m.rm {
                    self.write_rm(mem, m.rm, size, r)?; // may fault: before touching the register
                    self.set_reg(m.reg, size, a);
                } else {
                    self.set_reg(m.reg, size, a);
                    self.write_rm(mem, m.rm, size, r)?; // destination last, as the CPU does
                }
            }
            0xc7 => {
                // cmpxchg8b / cmpxchg16b
                let m = self.modrm(mem)?;
                if m.reg & 7 != 1 || matches!(m.rm, Rm::Reg(_)) {
                    return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0fc7 });
                }
                let a = self.ea(m.rm);
                let w = self.rex & 8 != 0;
                let (lo, hi) = if w {
                    (self.vread(mem, a, 8, Acc::Read)?, self.vread(mem, a + 8, 8, Acc::Read)?)
                } else {
                    let v = self.vread(mem, a, 8, Acc::Read)?;
                    (v & 0xffff_ffff, v >> 32)
                };
                let size = if w { 8 } else { 4 };
                let (eax, edx) = (self.get_reg(0, size), self.get_reg(2, size));
                if lo == eax && hi == edx {
                    let (bl, ch) = (self.get_reg(3, size), self.get_reg(1, size));
                    if w {
                        self.vwrite(mem, a, 8, bl)?;
                        self.vwrite(mem, a + 8, 8, ch)?;
                    } else {
                        self.vwrite(mem, a, 8, bl | (ch << 32))?;
                    }
                    self.rflags |= ZF;
                } else {
                    self.set_reg(0, size, lo);
                    self.set_reg(2, size, hi);
                    self.rflags &= !ZF;
                }
            }
            0xa3 | 0xab | 0xb3 | 0xbb | 0xba => {
                // bt / bts / btr / btc
                let m = self.modrm(mem)?;
                let (kind, bit) = if op == 0xba {
                    let k = m.reg & 7;
                    if k < 4 {
                        return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0fba });
                    }
                    (k - 4, self.fetch(mem, 1)? & (osz as u64 * 8 - 1))
                } else {
                    ([0, 1, 2, 3][((op >> 3) & 3) as usize], self.get_reg(m.reg, osz))
                };
                let kind = if op == 0xba { kind } else { match op { 0xa3 => 0, 0xab => 1, 0xb3 => 2, _ => 3 } };
                let (addr_rm, bitpos) = match m.rm {
                    Rm::Reg(_) => (m.rm, bit & (osz as u64 * 8 - 1)),
                    Rm::Mem(..) if op == 0xba => (m.rm, bit),
                    Rm::Mem(a, rr) => {
                        // register bit offsets can reach outside the operand
                        let bits = osz as i64 * 8;
                        let signed = sx(bit, osz) as i64;
                        let off = signed.div_euclid(bits) * (osz as i64);
                        (Rm::Mem(a.wrapping_add(off as u64), rr), signed.rem_euclid(bits) as u64)
                    }
                };
                let v = self.read_rm(mem, addr_rm, osz)?;
                let cf = (v >> bitpos) & 1 != 0;
                let nv = match kind {
                    1 => v | (1 << bitpos),
                    2 => v & !(1 << bitpos),
                    3 => v ^ (1 << bitpos),
                    _ => v,
                };
                if kind != 0 {
                    self.write_rm(mem, addr_rm, osz, nv)?;
                }
                self.rflags = (self.rflags & !CF) | cf as u64;
            }
            0xbc | 0xbd => {
                // bsf / bsr (also the rep forms: on CPUs without BMI they act the same)
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, osz)?;
                if v == 0 {
                    self.rflags |= ZF;
                } else {
                    self.rflags &= !ZF;
                    let r = if op == 0xbc { v.trailing_zeros() as u64 } else { 63 - v.leading_zeros() as u64 };
                    self.set_reg(m.reg, osz, r);
                }
            }
            0xc8..=0xcf => {
                let r = (op & 7) | ((self.rex & 1) << 3);
                let v = self.get_reg(r, osz);
                let sw = if osz == 8 { v.swap_bytes() } else { (v as u32).swap_bytes() as u64 };
                self.set_reg(r, osz, sw);
            }
            0xa4 | 0xa5 | 0xac | 0xad => {
                // shld / shrd
                let m = self.modrm(mem)?;
                let count = if op & 1 == 0 { self.fetch(mem, 1)? } else { self.regs[1] } & if osz == 8 { 63 } else { 31 };
                let dst = self.read_rm(mem, m.rm, osz)?;
                let src = self.get_reg(m.reg, osz);
                if count != 0 {
                    let bits = osz as u32 * 8;
                    let c = count as u32;
                    let wide = if op < 0xac {
                        ((dst as u128) << bits | src as u128) << c >> bits
                    } else {
                        ((src as u128) << bits | dst as u128) >> c
                    };
                    let r = wide as u64 & mask(osz);
                    let cf = if op < 0xac { (dst >> (bits - c)) & 1 != 0 } else { (dst >> (c - 1)) & 1 != 0 };
                    self.set_szp(r, osz);
                    let of = (r ^ dst) & sign_bit(osz) != 0;
                    self.set_cf_of(cf, of);
                    self.write_rm(mem, m.rm, osz, r)?;
                }
            }
            _ => return self.sse(mem, op, pfx, start),
        }
        Ok(())
    }
}

// ===================================================================
// System architecture: MMU, privilege, interrupts (Milestone 3)
// ===================================================================

const PTE_P: u64 = 1;
const PTE_W: u64 = 2;
const PTE_U: u64 = 4;
const PTE_A: u64 = 1 << 5;
const PTE_D: u64 = 1 << 6;
const PTE_PS: u64 = 1 << 7;
const PTE_NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

impl Cpu {
    pub fn paging(&self) -> bool {
        self.cr0 & CR0_PG != 0
    }

    pub fn flush_tlb(&mut self) {
        let t = &mut *self.tlb;
        t.r.fill(0);
        t.w.fill(0);
        t.x.fill(0);
        self.map_gen += 1;
    }

    pub fn invlpg(&mut self, va: u64) {
        let i = ((va >> 12) as usize) & (TLB_SIZE - 1);
        self.tlb.r[i] = 0;
        self.tlb.w[i] = 0;
        self.tlb.x[i] = 0;
        self.map_gen += 1;
    }

    /// Translate a virtual address. Uses the TLB, walking the page tables
    /// (and filling the TLB) on a miss.
    #[inline]
    pub fn translate(&mut self, mem: &mut Memory, va: u64, acc: Acc) -> R<u64> {
        let vpn = va >> 12;
        let i = (vpn as usize) & (TLB_SIZE - 1);
        let key = tlb_key(vpn, self.cpl == 3);
        let hit = match acc {
            Acc::Read => self.tlb.r[i] == key,
            Acc::Write => self.tlb.w[i] == key,
            Acc::Exec => self.tlb.x[i] == key,
        };
        if hit {
            return Ok(self.tlb.phys[i] | (va & 0xfff));
        }
        self.walk(mem, va, acc)
    }

    fn walk(&mut self, mem: &mut Memory, va: u64, acc: Acc) -> R<u64> {
        let vpn = va >> 12;
        let user = self.cpl == 3;
        let i = (vpn as usize) & (TLB_SIZE - 1);
        let key = tlb_key(vpn, user);
        if !self.paging() {
            let page = va & !0xfff;
            if page.checked_add(4096).map_or(true, |e| e > mem.size() as u64) {
                return Err(Exception::Bus(Fault { addr: va }));
            }
            self.tlb_fill(i, key, page, true, true, true);
            return Ok(va);
        }
        // canonical address check
        if ((va as i64) << 16 >> 16) as u64 != va {
            return Err(GP0);
        }
        let pf = |present: bool, cpu: &Cpu| Exception::PageFault {
            addr: va,
            code: present as u32
                | ((acc == Acc::Write) as u32) << 1
                | (user as u32) << 2
                | ((acc == Acc::Exec && cpu.efer & EFER_NXE != 0) as u32) << 4,
        };
        let mut table = self.cr3 & ADDR_MASK;
        let (mut can_w, mut can_u, mut nx) = (true, true, false);
        let mut level = 4;
        let (leaf_addr, leaf, page) = loop {
            let idx = (va >> (12 + 9 * (level - 1))) & 511;
            let ea = table + idx * 8;
            let e = mem.read(ea, 8)?;
            if e & PTE_P == 0 {
                self.cr2 = va;
                return Err(pf(false, self));
            }
            can_w &= e & PTE_W != 0;
            can_u &= e & PTE_U != 0;
            nx |= e & PTE_NX != 0 && self.efer & EFER_NXE != 0;
            if e & PTE_A == 0 {
                mem.write(ea, 8, e | PTE_A)?;
            }
            if level == 1 || (e & PTE_PS != 0 && level <= 3) {
                let span = 12 + 9 * (level - 1);
                let base = e & ADDR_MASK & !((1u64 << span) - 1);
                break (ea, e | PTE_A, base | (va & ((1u64 << span) - 1) & !0xfff));
            }
            table = e & ADDR_MASK;
            level -= 1;
        };
        let wp = self.cr0 & CR0_WP != 0;
        let ok = match acc {
            Acc::Read => !user || can_u,
            Acc::Write => (!user || can_u) && (can_w || (!user && !wp)),
            Acc::Exec => (!user || can_u) && !nx,
        };
        if !ok {
            self.cr2 = va;
            return Err(pf(true, self));
        }
        if page.checked_add(4096).map_or(true, |e| e > mem.size() as u64) {
            return Err(Exception::Bus(Fault { addr: page }));
        }
        let mut dirty = leaf & PTE_D != 0;
        if acc == Acc::Write && !dirty {
            mem.write(leaf_addr, 8, leaf | PTE_D)?;
            dirty = true;
        }
        let r = !user || can_u;
        let w = r && (can_w || (!user && !wp)) && dirty;
        let x = r && !nx;
        self.tlb_fill(i, key, page, r, w, x);
        Ok(page | (va & 0xfff))
    }

    fn tlb_fill(&mut self, i: usize, key: u64, page: u64, r: bool, w: bool, x: bool) {
        let t = &mut *self.tlb;
        t.r[i] = if r { key } else { 0 };
        t.w[i] = if w { key } else { 0 };
        t.x[i] = if x { key } else { 0 };
        t.phys[i] = page;
    }

    /// Read through the MMU. Accesses that cross a page are split.
    pub fn vread(&mut self, mem: &mut Memory, va: u64, size: u8, acc: Acc) -> R<u64> {
        if (va & 0xfff) + size as u64 <= 4096 {
            let pa = self.translate(mem, va, acc)?;
            return Ok(mem.read(pa, size)?);
        }
        let mut v = 0u64;
        for k in 0..size as u64 {
            let pa = self.translate(mem, va.wrapping_add(k), acc)?;
            v |= mem.read(pa, 1)? << (8 * k);
        }
        Ok(v)
    }

    pub fn vwrite(&mut self, mem: &mut Memory, va: u64, size: u8, v: u64) -> R<()> {
        if (va & 0xfff) + size as u64 <= 4096 {
            let pa = self.translate(mem, va, Acc::Write)?;
            return Ok(mem.write(pa, size, v)?);
        }
        // translate both pages first so a fault leaves memory untouched
        let last = va.wrapping_add(size as u64 - 1);
        self.translate(mem, va, Acc::Write)?;
        self.translate(mem, last, Acc::Write)?;
        for k in 0..size as u64 {
            let pa = self.translate(mem, va.wrapping_add(k), Acc::Write)?;
            mem.write(pa, 1, (v >> (8 * k)) & 0xff)?;
        }
        Ok(())
    }

    fn load_tr(&mut self, mem: &mut Memory, sel: u16) -> R<()> {
        let d = self.gdt.0 + (sel as u64 & !7);
        let lo = self.vread(mem, d, 8, Acc::Read)?;
        let hi = self.vread(mem, d + 8, 8, Acc::Read)?;
        self.tr_base = ((lo >> 16) & 0xff_ffff) | (((lo >> 56) & 0xff) << 24) | ((hi & 0xffff_ffff) << 32);
        Ok(())
    }

    fn wrmsr(&mut self, msr: u32, v: u64) -> R<()> {
        match msr {
            MSR_EFER => self.efer = v,
            MSR_STAR => self.star = v,
            MSR_LSTAR => self.lstar = v,
            MSR_SFMASK => self.sfmask = v,
            MSR_FS_BASE => self.fs_base = v,
            MSR_GS_BASE => self.gs_base = v,
            MSR_KGS_BASE => self.kgs_base = v,
            _ => return Err(GP0),
        }
        self.flush_tlb();
        Ok(())
    }

    fn rdmsr(&self, msr: u32) -> R<u64> {
        Ok(match msr {
            MSR_EFER => self.efer,
            MSR_STAR => self.star,
            MSR_LSTAR => self.lstar,
            MSR_SFMASK => self.sfmask,
            MSR_FS_BASE => self.fs_base,
            MSR_GS_BASE => self.gs_base,
            MSR_KGS_BASE => self.kgs_base,
            _ => return Err(GP0),
        })
    }

    fn set_cpl(&mut self, cpl: u64) {
        self.cpl = cpl;
    }

    fn syscall(&mut self) -> R<()> {
        if self.efer & EFER_SCE == 0 {
            return Err(Exception::InvalidOpcode { rip: self.rip, opcode: 0x0f05 });
        }
        self.regs[1] = self.rip;
        self.regs[11] = self.rflags;
        self.rflags &= !self.sfmask;
        self.rflags |= 2;
        self.cs = ((self.star >> 32) & 0xfffc) as u16;
        self.ss = self.cs + 8;
        self.set_cpl(0);
        self.rip = self.lstar;
        Ok(())
    }

    fn sysret(&mut self) {
        self.rip = self.regs[1];
        self.rflags = (self.regs[11] & 0x3f_7fd5) | 2;
        let base = ((self.star >> 48) & 0xffff) as u16;
        self.cs = (base + 16) | 3;
        self.ss = (base + 8) | 3;
        self.set_cpl(3);
    }

    fn iret(&mut self, mem: &mut Memory) -> R<()> {
        let rip = self.pop(mem)?;
        let cs = self.pop(mem)?;
        let fl = self.pop(mem)?;
        let sp = self.pop(mem)?;
        let ss = self.pop(mem)?;
        self.rip = rip;
        self.cs = cs as u16;
        self.ss = ss as u16;
        self.rflags = (fl & 0x3f_7fd5) | 2;
        self.regs[4] = sp;
        self.set_cpl(cs & 3);
        Ok(())
    }

    fn software_interrupt(&mut self, mem: &mut Memory, v: u8) -> R<()> {
        let gate = self.gate(mem, v)?;
        let dpl = (gate.attr >> 5) & 3;
        if (dpl as u64) < self.cpl {
            return Err(Exception::GeneralProtection { code: v as u32 * 8 + 2 });
        }
        self.deliver(mem, gate, None)
    }

    /// Read with supervisor rights: the CPU's own accesses to the IDT, GDT
    /// and TSS are allowed whatever the current privilege level.
    fn sys_read(&mut self, mem: &mut Memory, va: u64) -> R<u64> {
        let cpl = self.cpl;
        self.cpl = 0;
        let r = self.vread(mem, va, 8, Acc::Read);
        self.cpl = cpl;
        r
    }

    fn gate(&mut self, mem: &mut Memory, v: u8) -> R<Gate> {
        let ext = v as u32 * 8 + 2;
        if (v as u64) * 16 + 15 > self.idt.1 as u64 {
            return Err(Exception::GeneralProtection { code: ext });
        }
        let a = self.idt.0 + v as u64 * 16;
        let lo = self.sys_read(mem, a)?;
        let hi = self.sys_read(mem, a + 8)?;
        let attr = ((lo >> 40) & 0xff) as u8;
        if attr & 0x80 == 0 {
            return Err(Exception::GeneralProtection { code: ext });
        }
        Ok(Gate {
            target: (lo & 0xffff) | ((lo >> 32) & 0xffff_0000) | ((hi & 0xffff_ffff) << 32),
            sel: ((lo >> 16) & 0xffff) as u16,
            ist: (lo >> 32) as u8 & 7,
            attr,
        })
    }

    /// Deliver a hardware interrupt or an exception to the guest.
    pub fn interrupt(&mut self, mem: &mut Memory, v: u8, code: Option<u32>) -> R<()> {
        self.idle = false;
        let gate = self.gate(mem, v)?;
        self.deliver(mem, gate, code)
    }

    fn deliver(&mut self, mem: &mut Memory, g: Gate, code: Option<u32>) -> R<()> {
        let new_cpl = (g.sel & 3) as u64;
        let (old_ss, old_sp, old_fl, old_cs, old_ip) = (self.ss, self.regs[4], self.rflags, self.cs, self.rip);
        let mut sp = old_sp;
        if g.ist != 0 {
            sp = self.sys_read(mem, self.tr_base + 0x24 + 8 * (g.ist as u64 - 1))?;
        } else if new_cpl < self.cpl {
            sp = self.sys_read(mem, self.tr_base + 4)?;
        }
        sp &= !15;
        // switch privilege before pushing (the new stack is a kernel stack)
        let saved_cpl = self.cpl;
        self.set_cpl(new_cpl);
        let mut frame = vec![old_ss as u64, old_sp, old_fl, old_cs as u64, old_ip];
        if let Some(c) = code {
            frame.push(c as u64);
        }
        let mut p = sp;
        for v in &frame {
            p = p.wrapping_sub(8);
            if let Err(e) = self.vwrite(mem, p, 8, *v) {
                self.set_cpl(saved_cpl);
                return Err(e);
            }
        }
        self.regs[4] = p;
        self.cs = g.sel;
        if new_cpl < saved_cpl {
            self.ss = 0;
        }
        self.rip = g.target;
        if g.attr & 0xf == 0xe {
            self.rflags &= !IF;
        }
        self.rflags &= !(1 << 8); // TF
        Ok(())
    }

    /// movs / stos / lods / cmps / scas. `rep` is 0, 0xF3 (rep/repe) or 0xF2 (repne).
    fn string_op(&mut self, mem: &mut Memory, op: u8, osz: u8, rep: u8) -> R<()> {
        let size = if op & 1 == 0 { 1 } else { osz };
        let step = if self.rflags & DF != 0 { (size as u64).wrapping_neg() } else { size as u64 };
        let kind = op & 0xfe;
        loop {
            if rep != 0 && self.regs[1] == 0 {
                break;
            }
            match kind {
                0xa4 => {
                    let v = self.vread(mem, self.regs[6].wrapping_add(self.seg), size, Acc::Read)?;
                    self.vwrite(mem, self.regs[7], size, v)?;
                    self.regs[6] = self.regs[6].wrapping_add(step);
                    self.regs[7] = self.regs[7].wrapping_add(step);
                }
                0xaa => {
                    let v = self.regs[0] & mask(size);
                    self.vwrite(mem, self.regs[7], size, v)?;
                    self.regs[7] = self.regs[7].wrapping_add(step);
                }
                0xac => {
                    let v = self.vread(mem, self.regs[6].wrapping_add(self.seg), size, Acc::Read)?;
                    self.set_reg(0, size, v);
                    self.regs[6] = self.regs[6].wrapping_add(step);
                }
                0xa6 => {
                    let a = self.vread(mem, self.regs[6].wrapping_add(self.seg), size, Acc::Read)?;
                    let b = self.vread(mem, self.regs[7], size, Acc::Read)?;
                    self.alu(7, a, b, size);
                    self.regs[6] = self.regs[6].wrapping_add(step);
                    self.regs[7] = self.regs[7].wrapping_add(step);
                }
                _ => {
                    let b = self.vread(mem, self.regs[7], size, Acc::Read)?;
                    let a = self.get_reg(0, size);
                    self.alu(7, a, b, size);
                    self.regs[7] = self.regs[7].wrapping_add(step);
                }
            }
            if rep == 0 {
                break;
            }
            self.regs[1] -= 1;
            if matches!(kind, 0xa6 | 0xae) {
                let zf = self.rflags & ZF != 0;
                if (rep == 0xf3 && !zf) || (rep == 0xf2 && zf) {
                    break;
                }
            }
        }
        Ok(())
    }

}

#[derive(Clone, Copy)]
struct Gate {
    target: u64,
    sel: u16,
    ist: u8,
    attr: u8,
}
