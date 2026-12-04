//! x86-64 interpreter (Milestone 1).
//!
//! Long mode, flat addressing, user-level integer instructions. Every
//! instruction is decoded and executed directly; the WebAssembly block
//! translator (Milestone 2) will sit in front of this and fall back to it.

use crate::memory::{Fault, Memory};

pub const CF: u64 = 1 << 0;
pub const PF: u64 = 1 << 2;
pub const ZF: u64 = 1 << 6;
pub const SF: u64 = 1 << 7;
pub const OF: u64 = 1 << 11;

/// Port that guest programs write characters to (Bochs/QEMU debug-console convention).
pub const DEBUG_PORT: u16 = 0xE9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Halt,
    PageFault(Fault),
    InvalidOpcode { rip: u64, opcode: u32 },
    DivideError { rip: u64 },
}

impl From<Fault> for Exception {
    fn from(f: Fault) -> Self {
        Exception::PageFault(f)
    }
}

type R<T> = Result<T, Exception>;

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

/// The first four fields are read and written directly by JIT-generated
/// code, so their layout is fixed: regs at 0, rip at 128, rflags at 136,
/// icount at 144.
#[repr(C)]
pub struct Cpu {
    pub regs: [u64; 16],
    pub rip: u64,
    pub rflags: u64,
    pub icount: u64,
    pub output: Vec<u8>,
    /// Set by `step` when the instruction was a jump, call or return.
    pub branched: bool,
    rex: u8,
}

pub const OFF_RIP: u32 = 128;
pub const OFF_RFLAGS: u32 = 136;
pub const OFF_ICOUNT: u32 = 144;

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
        Cpu { regs: [0; 16], rip: 0, rflags: 0x2, icount: 0, output: Vec::new(), branched: false, rex: 0 }
    }

    pub fn reset(&mut self, entry: u64, stack: u64) {
        *self = Cpu::new();
        self.rip = entry;
        self.regs[4] = stack;
    }

    // ---------- fetch ----------
    #[inline]
    fn fetch(&mut self, mem: &Memory, size: u8) -> R<u64> {
        let v = mem.read(self.rip, size)?;
        self.rip = self.rip.wrapping_add(size as u64);
        Ok(v)
    }
    #[inline]
    fn imm(&mut self, mem: &Memory, size: u8) -> R<u64> {
        // immediates are at most 32 bits and sign-extended for 64-bit operands
        let s = if size == 8 { 4 } else { size };
        Ok(sx(self.fetch(mem, s)?, s) & mask(size))
    }

    fn modrm(&mut self, mem: &Memory) -> R<ModRm> {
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
            Rm::Mem(a, true) => a.wrapping_add(self.rip),
            Rm::Mem(a, false) => a,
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
    fn read_rm(&self, mem: &Memory, rm: Rm, size: u8) -> R<u64> {
        match rm {
            Rm::Reg(n) => Ok(self.get_reg(n, size)),
            _ => Ok(mem.read(self.ea(rm), size)?),
        }
    }
    #[inline]
    fn write_rm(&mut self, mem: &mut Memory, rm: Rm, size: u8, v: u64) -> R<()> {
        match rm {
            Rm::Reg(n) => {
                self.set_reg(n, size, v);
                Ok(())
            }
            _ => Ok(mem.write(self.ea(rm), size, v)?),
        }
    }

    // ---------- stack ----------
    fn push(&mut self, mem: &mut Memory, v: u64) -> R<()> {
        self.regs[4] = self.regs[4].wrapping_sub(8);
        Ok(mem.write(self.regs[4], 8, v)?)
    }
    fn pop(&mut self, mem: &Memory) -> R<u64> {
        let v = mem.read(self.regs[4], 8)?;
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
    pub fn run(&mut self, mem: &mut Memory, max: u64) -> Result<u64, Exception> {
        let start = self.icount;
        for _ in 0..max {
            let rip = self.rip;
            if let Err(e) = self.step(mem) {
                if !matches!(e, Exception::Halt) {
                    self.rip = rip; // fault leaves RIP at the faulting instruction
                }
                return Err(e);
            }
        }
        Ok(self.icount - start)
    }

    /// Run until a jump, call or return has executed (or `max` instructions).
    pub fn run_block(&mut self, mem: &mut Memory, max: u64) -> Result<u64, Exception> {
        let start = self.icount;
        for _ in 0..max {
            let rip = self.rip;
            if let Err(e) = self.step(mem) {
                if !matches!(e, Exception::Halt) {
                    self.rip = rip;
                }
                return Err(e);
            }
            if self.branched {
                break;
            }
        }
        Ok(self.icount - start)
    }

    pub fn step(&mut self, mem: &mut Memory) -> R<()> {
        let start = self.rip;
        self.rex = 0;
        self.branched = false;
        let mut op16 = false;
        let mut op = self.fetch(mem, 1)? as u8;
        // legacy prefixes we accept and mostly ignore
        loop {
            match op {
                0x66 => op16 = true,
                0x2e | 0x3e | 0x26 | 0x36 | 0x64 | 0x65 | 0xf0 | 0xf2 | 0xf3 => {}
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
            0xe6 | 0xee => {
                let port = if op == 0xe6 { self.fetch(mem, 1)? as u16 } else { self.regs[2] as u16 };
                if port == DEBUG_PORT {
                    self.output.push(self.regs[0] as u8);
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
                self.icount += 1;
                return Err(Exception::Halt);
            }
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
            0x0f => self.two_byte(mem, osz, start)?,
            _ => return Err(ud(op as u32)),
        }
        self.branched = matches!(op, 0x70..=0x7f | 0xc3 | 0xe8 | 0xe9 | 0xeb | 0xff | 0x0f);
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

    fn two_byte(&mut self, mem: &mut Memory, osz: u8, start: u64) -> R<()> {
        let op = self.fetch(mem, 1)? as u8;
        match op {
            0x1f => {
                self.modrm(mem)?; // multi-byte nop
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
                // cpuid: minimal identification "HorizonVM   "
                let leaf = self.regs[0] as u32;
                let (a, b, c, d) = if leaf == 0 {
                    (1u32, u32::from_le_bytes(*b"Hori"), u32::from_le_bytes(*b"  VM"), u32::from_le_bytes(*b"zon "))
                } else {
                    (0, 0, 0, 0)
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
            _ => return Err(Exception::InvalidOpcode { rip: start, opcode: 0x0f00 | op as u32 }),
        }
        Ok(())
    }
}
