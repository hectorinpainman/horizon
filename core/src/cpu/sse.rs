//! SSE and SSE2 (the x86-64 baseline): scalar and packed float, integer
//! SIMD, moves, shuffles, conversions and compares.
//!
//! NaN results are built explicitly the way x86 produces them (first NaN
//! operand, quietened; otherwise the "indefinite" NaN with the sign bit
//! set), because WebAssembly leaves NaN bit patterns unspecified. That keeps
//! results bit-identical with real hardware in the browser too.

use super::*;

const NAN64: u64 = 0xfff8_0000_0000_0000;
const NAN32: u32 = 0xffc0_0000;

fn q64(x: u64) -> u64 {
    x | (1 << 51)
}
fn q32(x: u32) -> u32 {
    x | (1 << 22)
}
fn is_nan64(x: u64) -> bool {
    f64::from_bits(x).is_nan()
}
fn is_nan32(x: u32) -> bool {
    f32::from_bits(x).is_nan()
}

/// Binary arithmetic with x86 NaN rules.
fn ar64(a: u64, b: u64, f: impl Fn(f64, f64) -> f64) -> u64 {
    if is_nan64(a) {
        return q64(a);
    }
    if is_nan64(b) {
        return q64(b);
    }
    let r = f(f64::from_bits(a), f64::from_bits(b));
    if r.is_nan() { NAN64 } else { r.to_bits() }
}
fn ar32(a: u32, b: u32, f: impl Fn(f32, f32) -> f32) -> u32 {
    if is_nan32(a) {
        return q32(a);
    }
    if is_nan32(b) {
        return q32(b);
    }
    let r = f(f32::from_bits(a), f32::from_bits(b));
    if r.is_nan() { NAN32 } else { r.to_bits() }
}

/// op: 0x51 sqrt, 0x58 add, 0x59 mul, 0x5c sub, 0x5d min, 0x5e div, 0x5f max
fn fop64(op: u8, a: u64, b: u64) -> u64 {
    let (x, y) = (f64::from_bits(a), f64::from_bits(b));
    match op {
        0x58 => ar64(a, b, |x, y| x + y),
        0x59 => ar64(a, b, |x, y| x * y),
        0x5c => ar64(a, b, |x, y| x - y),
        0x5e => ar64(a, b, |x, y| x / y),
        0x5d => {
            if x < y { a } else { b }
        }
        0x5f => {
            if x > y { a } else { b }
        }
        _ => {
            // sqrt of b
            if is_nan64(b) {
                q64(b)
            } else if y < 0.0 {
                NAN64
            } else {
                y.sqrt().to_bits()
            }
        }
    }
}
fn fop32(op: u8, a: u32, b: u32) -> u32 {
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    match op {
        0x58 => ar32(a, b, |x, y| x + y),
        0x59 => ar32(a, b, |x, y| x * y),
        0x5c => ar32(a, b, |x, y| x - y),
        0x5e => ar32(a, b, |x, y| x / y),
        0x5d => {
            if x < y { a } else { b }
        }
        0x5f => {
            if x > y { a } else { b }
        }
        _ => {
            if is_nan32(b) {
                q32(b)
            } else if y < 0.0 {
                NAN32
            } else {
                y.sqrt().to_bits()
            }
        }
    }
}

fn cmp_pred(p: u8, x: f64, y: f64) -> bool {
    let un = x.is_nan() || y.is_nan();
    match p & 7 {
        0 => x == y,
        1 => x < y,
        2 => x <= y,
        3 => un,
        4 => x != y,
        5 => !(x < y),
        6 => !(x <= y),
        _ => !un,
    }
}

/// f32 -> f64 keeping NaN payloads (as cvtss2sd does).
fn widen(a: u32) -> u64 {
    if is_nan32(a) {
        ((a as u64 >> 31) << 63) | 0x7ff8_0000_0000_0000 | (((a as u64) & 0x3f_ffff) << 29)
    } else {
        (f32::from_bits(a) as f64).to_bits()
    }
}
/// f64 -> f32 keeping NaN payloads (as cvtsd2ss does).
fn narrow(a: u64) -> u32 {
    if is_nan64(a) {
        (((a >> 63) as u32) << 31) | 0x7fc0_0000 | (((a >> 29) as u32) & 0x3f_ffff)
    } else {
        (f64::from_bits(a) as f32).to_bits()
    }
}

/// Float -> integer with x86 overflow behaviour (the "integer indefinite").
fn f2i(x: f64, bits: u32, trunc: bool, rc: u32) -> u64 {
    let r = if trunc {
        x.trunc()
    } else {
        match rc {
            1 => x.floor(),
            2 => x.ceil(),
            3 => x.trunc(),
            _ => x.round_ties_even(),
        }
    };
    let lim = 2f64.powi(bits as i32 - 1);
    if r.is_nan() || r >= lim || r < -lim {
        1u64 << (bits - 1)
    } else {
        (r as i64 as u64) & if bits == 64 { u64::MAX } else { (1 << bits) - 1 }
    }
}

fn lane(x: u128, bits: u32, i: u32) -> u64 {
    ((x >> (bits * i)) & ((1u128 << bits) - 1)) as u64
}
fn set_lane(x: &mut u128, bits: u32, i: u32, v: u64) {
    let m = ((1u128 << bits) - 1) << (bits * i);
    *x = (*x & !m) | (((v as u128) << (bits * i)) & m);
}
fn map2(a: u128, b: u128, bits: u32, f: impl Fn(u64, u64) -> u64) -> u128 {
    let mut r = 0u128;
    for i in 0..128 / bits {
        set_lane(&mut r, bits, i, f(lane(a, bits, i), lane(b, bits, i)));
    }
    r
}
fn sxl(v: u64, bits: u32) -> i64 {
    ((v << (64 - bits)) as i64) >> (64 - bits)
}
fn sat_s(v: i64, bits: u32) -> u64 {
    let (lo, hi) = (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1);
    (v.clamp(lo, hi) as u64) & ((1u64 << bits) - 1)
}
fn sat_u(v: i64, bits: u32) -> u64 {
    v.clamp(0, (1i64 << bits) - 1) as u64
}

impl Cpu {
    fn xreg(&self, n: u8) -> u128 {
        self.xmm[n as usize]
    }

    /// Read an xmm/memory operand of `bytes` bytes (zero-extended).
    fn xsrc(&mut self, mem: &mut Memory, rm: Rm, bytes: u8) -> R<u128> {
        match rm {
            Rm::Reg(n) => Ok(self.xmm[n as usize]),
            _ => {
                let a = self.ea(rm);
                Ok(match bytes {
                    16 => self.vread(mem, a, 8, Acc::Read)? as u128 | (self.vread(mem, a + 8, 8, Acc::Read)? as u128) << 64,
                    n => self.vread(mem, a, n, Acc::Read)? as u128,
                })
            }
        }
    }

    fn xstore(&mut self, mem: &mut Memory, rm: Rm, bytes: u8, v: u128) -> R<()> {
        match rm {
            Rm::Reg(n) => {
                self.xmm[n as usize] = v;
                Ok(())
            }
            _ => {
                let a = self.ea(rm);
                if bytes == 16 {
                    // check both halves first so a fault writes nothing
                    self.translate(mem, a, Acc::Write)?;
                    self.translate(mem, a + 15, Acc::Write)?;
                    self.vwrite(mem, a, 8, v as u64)?;
                    self.vwrite(mem, a + 8, 8, (v >> 64) as u64)
                } else {
                    self.vwrite(mem, a, bytes, v as u64)
                }
            }
        }
    }

    pub(super) fn sse(&mut self, mem: &mut Memory, op: u8, pfx: u8, start: u64) -> R<()> {
        let ud = Exception::InvalidOpcode { rip: start, opcode: 0x0f00 | op as u32 };
        let w = self.rex & 8 != 0;
        let (ps, pd, ss, sd) = (pfx == 0, pfx == 0x66, pfx == 0xf3, pfx == 0xf2);
        match op {
            // ---------------- moves
            0x10 | 0x11 => {
                let m = self.modrm(mem)?;
                let d = m.reg;
                match (op, pfx) {
                    (0x10, 0xf3) | (0x10, 0xf2) => {
                        let n = if ss { 4 } else { 8 };
                        let v = self.xsrc(mem, m.rm, n)?;
                        let lowmask = if ss { 0xffff_ffffu128 } else { u64::MAX as u128 };
                        self.xmm[d as usize] = match m.rm {
                            Rm::Reg(_) => (self.xmm[d as usize] & !lowmask) | (v & lowmask),
                            _ => v,
                        };
                    }
                    (0x11, 0xf3) | (0x11, 0xf2) => {
                        let n = if ss { 4 } else { 8 };
                        let lowmask = if ss { 0xffff_ffffu128 } else { u64::MAX as u128 };
                        let v = self.xreg(d) & lowmask;
                        match m.rm {
                            Rm::Reg(r) => self.xmm[r as usize] = (self.xmm[r as usize] & !lowmask) | v,
                            _ => self.xstore(mem, m.rm, n, v)?,
                        }
                    }
                    (0x10, _) => self.xmm[d as usize] = self.xsrc(mem, m.rm, 16)?,
                    _ => {
                        let v = self.xreg(d);
                        self.xstore(mem, m.rm, 16, v)?
                    }
                }
            }
            0x28 | 0x6f | 0x7f | 0x29 | 0x2b | 0xe7 if !sd => {
                // movaps/movapd, movdqa/movdqu, stores, non-temporal stores
                if matches!(op, 0x6f | 0x7f | 0xe7) && ps {
                    return Err(ud); // MMX forms are not supported
                }
                let m = self.modrm(mem)?;
                if matches!(op, 0x28 | 0x6f) {
                    self.xmm[m.reg as usize] = self.xsrc(mem, m.rm, 16)?;
                } else {
                    let v = self.xreg(m.reg);
                    self.xstore(mem, m.rm, 16, v)?;
                }
            }
            0x12 | 0x13 | 0x16 | 0x17 if ps || pd => {
                let m = self.modrm(mem)?;
                let d = m.reg as usize;
                let high = op >= 0x16;
                match (op & 1, m.rm) {
                    (0, Rm::Reg(r)) if ps => {
                        // movhlps / movlhps
                        let s = self.xmm[r as usize];
                        self.xmm[d] = if high { (self.xmm[d] & u64::MAX as u128) | (s << 64) } else { (self.xmm[d] & !(u64::MAX as u128)) | (s >> 64) };
                    }
                    (0, Rm::Mem(..)) => {
                        let v = self.xsrc(mem, m.rm, 8)?;
                        self.xmm[d] = if high { (self.xmm[d] & u64::MAX as u128) | (v << 64) } else { (self.xmm[d] & !(u64::MAX as u128)) | v };
                    }
                    (1, Rm::Mem(..)) => {
                        let v = if high { self.xmm[d] >> 64 } else { self.xmm[d] & u64::MAX as u128 };
                        self.xstore(mem, m.rm, 8, v)?;
                    }
                    _ => return Err(ud),
                }
            }
            0x6e | 0x7e if pd => {
                // movd / movq between xmm and general registers or memory
                let m = self.modrm(mem)?;
                let n = if w { 8 } else { 4 };
                if op == 0x6e {
                    let v = self.read_rm(mem, m.rm, n)?;
                    self.xmm[m.reg as usize] = v as u128;
                } else {
                    let v = (self.xreg(m.reg) as u64) & mask(n);
                    self.write_rm(mem, m.rm, n, v)?;
                }
            }
            0x7e if ss => {
                // movq xmm, xmm/m64
                let m = self.modrm(mem)?;
                let v = self.xsrc(mem, m.rm, 8)? & u64::MAX as u128;
                self.xmm[m.reg as usize] = v;
            }
            0xd6 if pd => {
                let m = self.modrm(mem)?;
                let v = self.xreg(m.reg) & u64::MAX as u128;
                self.xstore(mem, m.rm, 8, v)?;
            }
            0xc3 if ps => {
                // movnti
                let m = self.modrm(mem)?;
                let n = if w { 8 } else { 4 };
                let v = self.get_reg(m.reg, n);
                self.write_rm(mem, m.rm, n, v)?;
            }
            0x50 if ps || pd => {
                let m = self.modrm(mem)?;
                let Rm::Reg(r) = m.rm else { return Err(ud) };
                let x = self.xmm[r as usize];
                let v = if ps { (0..4).map(|i| (lane(x, 32, i) >> 31) << i).sum::<u64>() } else { (lane(x, 64, 0) >> 63) | ((lane(x, 64, 1) >> 63) << 1) };
                self.regs[m.reg as usize] = v;
            }
            0xd7 if pd => {
                let m = self.modrm(mem)?;
                let Rm::Reg(r) = m.rm else { return Err(ud) };
                let x = self.xmm[r as usize];
                self.regs[m.reg as usize] = (0..16).map(|i| (lane(x, 8, i) >> 7) << i).sum::<u64>();
            }

            // ---------------- float arithmetic
            0x51 | 0x58 | 0x59 | 0x5c | 0x5d | 0x5e | 0x5f => {
                let m = self.modrm(mem)?;
                let d = m.reg as usize;
                if ss || sd {
                    let s = self.xsrc(mem, m.rm, if ss { 4 } else { 8 })?;
                    if ss {
                        let r = fop32(op, self.xmm[d] as u32, s as u32);
                        set_lane(&mut self.xmm[d], 32, 0, r as u64);
                    } else {
                        let r = fop64(op, self.xmm[d] as u64, s as u64);
                        set_lane(&mut self.xmm[d], 64, 0, r);
                    }
                } else {
                    let s = self.xsrc(mem, m.rm, 16)?;
                    self.xmm[d] = if ps {
                        map2(self.xmm[d], s, 32, |a, b| fop32(op, a as u32, b as u32) as u64)
                    } else {
                        map2(self.xmm[d], s, 64, |a, b| fop64(op, a, b))
                    };
                }
            }
            0x54..=0x57 if ps || pd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let d = &mut self.xmm[m.reg as usize];
                *d = match op {
                    0x54 => *d & s,
                    0x55 => !*d & s,
                    0x56 => *d | s,
                    _ => *d ^ s,
                };
            }
            0xc2 => {
                let m = self.modrm(mem)?;
                let n = if ss { 4 } else if sd { 8 } else { 16 };
                let s = self.xsrc(mem, m.rm, n)?;
                let p = self.fetch(mem, 1)? as u8;
                let d = m.reg as usize;
                let c32 = |a: u64, b: u64| if cmp_pred(p, f32::from_bits(a as u32) as f64, f32::from_bits(b as u32) as f64) { 0xffff_ffff } else { 0 };
                let c64 = |a: u64, b: u64| if cmp_pred(p, f64::from_bits(a), f64::from_bits(b)) { u64::MAX } else { 0 };
                if ss {
                    let r = c32(lane(self.xmm[d], 32, 0), s as u64 & 0xffff_ffff);
                    set_lane(&mut self.xmm[d], 32, 0, r);
                } else if sd {
                    let r = c64(lane(self.xmm[d], 64, 0), s as u64);
                    set_lane(&mut self.xmm[d], 64, 0, r);
                } else if ps {
                    self.xmm[d] = map2(self.xmm[d], s, 32, c32);
                } else {
                    self.xmm[d] = map2(self.xmm[d], s, 64, c64);
                }
            }
            0x2e | 0x2f if ps || pd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, if ps { 4 } else { 8 })?;
                let (x, y) = if ps {
                    (f32::from_bits(self.xreg(m.reg) as u32) as f64, f32::from_bits(s as u32) as f64)
                } else {
                    (f64::from_bits(self.xreg(m.reg) as u64), f64::from_bits(s as u64))
                };
                let (z, p, c) = if x.is_nan() || y.is_nan() { (true, true, true) } else { (x == y, false, x < y) };
                self.rflags = (self.rflags & !(ZF | PF | CF | OF | SF | (1 << 4))) | if z { ZF } else { 0 } | if p { PF } else { 0 } | if c { CF } else { 0 };
            }

            // ---------------- conversions
            0x2a if ss || sd => {
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, if w { 8 } else { 4 })?;
                let i = if w { v as i64 } else { v as u32 as i32 as i64 };
                let d = &mut self.xmm[m.reg as usize];
                if ss {
                    set_lane(d, 32, 0, (i as f32).to_bits() as u64);
                } else {
                    set_lane(d, 64, 0, (i as f64).to_bits());
                }
            }
            0x2c | 0x2d if ss || sd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, if ss { 4 } else { 8 })?;
                let x = if ss { f32::from_bits(s as u32) as f64 } else { f64::from_bits(s as u64) };
                let bits = if w { 64 } else { 32 };
                let v = f2i(x, bits, op == 0x2c, (self.mxcsr >> 13) & 3);
                self.set_reg(m.reg, if w { 8 } else { 4 }, v);
            }
            0x5a => {
                let m = self.modrm(mem)?;
                let d = m.reg as usize;
                match pfx {
                    0xf3 => {
                        let s = self.xsrc(mem, m.rm, 4)?;
                        set_lane(&mut self.xmm[d], 64, 0, widen(s as u32));
                    }
                    0xf2 => {
                        let s = self.xsrc(mem, m.rm, 8)?;
                        set_lane(&mut self.xmm[d], 32, 0, narrow(s as u64) as u64);
                    }
                    0 => {
                        let s = self.xsrc(mem, m.rm, 8)?;
                        self.xmm[d] = widen(lane(s, 32, 0) as u32) as u128 | (widen(lane(s, 32, 1) as u32) as u128) << 64;
                    }
                    _ => {
                        let s = self.xsrc(mem, m.rm, 16)?;
                        self.xmm[d] = narrow(lane(s, 64, 0)) as u128 | (narrow(lane(s, 64, 1)) as u128) << 32;
                    }
                }
            }
            0x5b => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let rc = (self.mxcsr >> 13) & 3;
                self.xmm[m.reg as usize] = match pfx {
                    0 => map2(s, 0, 32, |a, _| (a as u32 as i32 as f32).to_bits() as u64),
                    0x66 => map2(s, 0, 32, |a, _| f2i(f32::from_bits(a as u32) as f64, 32, false, rc)),
                    0xf3 => map2(s, 0, 32, |a, _| f2i(f32::from_bits(a as u32) as f64, 32, true, rc)),
                    _ => return Err(ud),
                };
            }
            0xe6 if pfx != 0 => {
                let m = self.modrm(mem)?;
                let rc = (self.mxcsr >> 13) & 3;
                let d = m.reg as usize;
                if ss {
                    let s = self.xsrc(mem, m.rm, 8)?;
                    self.xmm[d] = (lane(s, 32, 0) as u32 as i32 as f64).to_bits() as u128 | ((lane(s, 32, 1) as u32 as i32 as f64).to_bits() as u128) << 64;
                } else {
                    let s = self.xsrc(mem, m.rm, 16)?;
                    let t = pd;
                    self.xmm[d] = f2i(f64::from_bits(lane(s, 64, 0)), 32, t, rc) as u128 | (f2i(f64::from_bits(lane(s, 64, 1)), 32, t, rc) as u128) << 32;
                }
            }

            // ---------------- shuffles and unpacks (float)
            0x14 | 0x15 if ps || pd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let d = self.xreg(m.reg);
                let hi = op == 0x15;
                self.xmm[m.reg as usize] = if ps {
                    let o = if hi { 2 } else { 0 };
                    let mut r = 0;
                    for (i, v) in [lane(d, 32, o), lane(s, 32, o), lane(d, 32, o + 1), lane(s, 32, o + 1)].into_iter().enumerate() {
                        set_lane(&mut r, 32, i as u32, v);
                    }
                    r
                } else {
                    let o = hi as u32;
                    lane(d, 64, o) as u128 | (lane(s, 64, o) as u128) << 64
                };
            }
            0xc6 if ps || pd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let imm = self.fetch(mem, 1)? as u32;
                let d = self.xreg(m.reg);
                self.xmm[m.reg as usize] = if ps {
                    let mut r = 0;
                    set_lane(&mut r, 32, 0, lane(d, 32, imm & 3));
                    set_lane(&mut r, 32, 1, lane(d, 32, (imm >> 2) & 3));
                    set_lane(&mut r, 32, 2, lane(s, 32, (imm >> 4) & 3));
                    set_lane(&mut r, 32, 3, lane(s, 32, (imm >> 6) & 3));
                    r
                } else {
                    lane(d, 64, imm & 1) as u128 | (lane(s, 64, (imm >> 1) & 1) as u128) << 64
                };
            }
            0x70 if pfx != 0 => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let imm = self.fetch(mem, 1)? as u32;
                let mut r = s;
                match pfx {
                    0x66 => {
                        for i in 0..4 {
                            set_lane(&mut r, 32, i, lane(s, 32, (imm >> (2 * i)) & 3));
                        }
                    }
                    0xf2 => {
                        for i in 0..4 {
                            set_lane(&mut r, 16, i, lane(s, 16, (imm >> (2 * i)) & 3));
                        }
                    }
                    _ => {
                        for i in 0..4 {
                            set_lane(&mut r, 16, 4 + i, lane(s, 16, 4 + ((imm >> (2 * i)) & 3)));
                        }
                    }
                }
                self.xmm[m.reg as usize] = r;
            }
            0xc4 if pd => {
                let m = self.modrm(mem)?;
                let v = self.read_rm(mem, m.rm, 2)?;
                let imm = self.fetch(mem, 1)? as u32;
                set_lane(&mut self.xmm[m.reg as usize], 16, imm & 7, v);
            }
            0xc5 if pd => {
                let m = self.modrm(mem)?;
                let Rm::Reg(r) = m.rm else { return Err(ud) };
                let imm = self.fetch(mem, 1)? as u32;
                let v = lane(self.xmm[r as usize], 16, imm & 7);
                self.set_reg(m.reg, 4, v);
            }

            // ---------------- integer SIMD (66 prefix only; MMX is not supported)
            0x60..=0x6d | 0x74..=0x76 | 0xd1..=0xd5 | 0xd8..=0xdf | 0xe0..=0xe5 | 0xe8..=0xef | 0xf1..=0xf6 | 0xf8..=0xfe if pd => {
                let m = self.modrm(mem)?;
                let s = self.xsrc(mem, m.rm, 16)?;
                let d = self.xreg(m.reg);
                let r = Self::int_simd(op, d, s).ok_or(ud)?;
                self.xmm[m.reg as usize] = r;
            }
            0x71..=0x73 if pd => {
                let m = self.modrm(mem)?;
                let Rm::Reg(r) = m.rm else { return Err(ud) };
                let imm = self.fetch(mem, 1)? as u32;
                let x = self.xmm[r as usize];
                let bits = match op {
                    0x71 => 16,
                    0x72 => 32,
                    _ => 64,
                };
                self.xmm[r as usize] = match (op, m.reg & 7) {
                    (0x73, 3) => if imm > 15 { 0 } else { x >> (imm * 8) },
                    (0x73, 7) => if imm > 15 { 0 } else { x << (imm * 8) },
                    (_, 2) => shift_lanes(x, bits, imm as u64, 0),
                    (0x71 | 0x72, 4) => shift_lanes(x, bits, imm as u64, 1),
                    (_, 6) => shift_lanes(x, bits, imm as u64, 2),
                    _ => return Err(ud),
                };
            }

            // ---------------- state
            0xae => {
                let m = self.modrm(mem)?;
                match (m.rm, m.reg & 7) {
                    (Rm::Reg(_), 5..=7) => {} // lfence, mfence, sfence
                    (Rm::Mem(..), 2) => {
                        let v = self.read_rm(mem, m.rm, 4)? as u32;
                        if v & 0xffff_0000 != 0 {
                            return Err(GP0);
                        }
                        self.mxcsr = v;
                    }
                    (Rm::Mem(..), 3) => {
                        let v = self.mxcsr as u64;
                        self.write_rm(mem, m.rm, 4, v)?;
                    }
                    (Rm::Mem(..), 0) => self.fxsave(mem, self.ea(m.rm))?,
                    (Rm::Mem(..), 1) => self.fxrstor(mem, self.ea(m.rm))?,
                    _ => return Err(ud),
                }
            }
            _ => return Err(ud),
        }
        Ok(())
    }

    fn fxsave(&mut self, mem: &mut Memory, a: u64) -> R<()> {
        let f = &self.fpu;
        let (cw, sw, tag) = (f.cw as u64, f.status() as u64, f.abridged_tag() as u64);
        let regs: Vec<[u8; 10]> = (0..8).map(|i| x87::to_ext(f.st(i))).collect();
        self.vwrite(mem, a, 2, cw)?;
        self.vwrite(mem, a + 2, 2, sw)?;
        self.vwrite(mem, a + 4, 1, tag)?;
        self.vwrite(mem, a + 24, 4, self.mxcsr as u64)?;
        self.vwrite(mem, a + 28, 4, 0xffff)?;
        for (i, r) in regs.iter().enumerate() {
            let o = a + 32 + 16 * i as u64;
            self.vwrite(mem, o, 8, u64::from_le_bytes(r[..8].try_into().unwrap()))?;
            self.vwrite(mem, o + 8, 2, u16::from_le_bytes([r[8], r[9]]) as u64)?;
        }
        for i in 0..16 {
            let v = self.xmm[i];
            self.vwrite(mem, a + 160 + 16 * i as u64, 8, v as u64)?;
            self.vwrite(mem, a + 168 + 16 * i as u64, 8, (v >> 64) as u64)?;
        }
        Ok(())
    }

    fn fxrstor(&mut self, mem: &mut Memory, a: u64) -> R<()> {
        let cw = self.vread(mem, a, 2, Acc::Read)? as u16;
        let sw = self.vread(mem, a + 2, 2, Acc::Read)? as u16;
        let tag = self.vread(mem, a + 4, 1, Acc::Read)? as u8;
        self.mxcsr = self.vread(mem, a + 24, 4, Acc::Read)? as u32 & 0xffff;
        let mut st = [0f64; 8];
        for (i, s) in st.iter_mut().enumerate() {
            let o = a + 32 + 16 * i as u64;
            let lo = self.vread(mem, o, 8, Acc::Read)?.to_le_bytes();
            let hi = (self.vread(mem, o + 8, 2, Acc::Read)? as u16).to_le_bytes();
            let mut e = [0u8; 10];
            e[..8].copy_from_slice(&lo);
            e[8..].copy_from_slice(&hi);
            *s = x87::from_ext(&e);
        }
        for i in 0..16 {
            self.xmm[i] = self.vread(mem, a + 160 + 16 * i as u64, 8, Acc::Read)? as u128 | (self.vread(mem, a + 168 + 16 * i as u64, 8, Acc::Read)? as u128) << 64;
        }
        self.fpu.restore(cw, sw, tag, st);
        Ok(())
    }

    /// Two-operand integer SIMD ops (66 0F xx). None if not an SSE2 op.
    fn int_simd(op: u8, d: u128, s: u128) -> Option<u128> {
        let unpack = |bits: u32, high: bool| {
            let n = 64 / bits;
            let o = if high { n } else { 0 };
            let mut r = 0u128;
            for i in 0..n {
                set_lane(&mut r, bits, 2 * i, lane(d, bits, o + i));
                set_lane(&mut r, bits, 2 * i + 1, lane(s, bits, o + i));
            }
            r
        };
        let pack = |from: u32, signed: bool| {
            let n = 128 / from;
            let to = from / 2;
            let mut r = 0u128;
            for (k, src) in [d, s].iter().enumerate() {
                for i in 0..n {
                    let v = sxl(lane(*src, from, i), from);
                    set_lane(&mut r, to, k as u32 * n + i, if signed { sat_s(v, to) } else { sat_u(v, to) });
                }
            }
            r
        };
        let cmp = |bits: u32, gt: bool| map2(d, s, bits, |a, b| {
            let t = if gt { sxl(a, bits) > sxl(b, bits) } else { a == b };
            if t { u64::MAX >> (64 - bits) } else { 0 }
        });
        let count = s as u64; // shift count from the low quadword
        Some(match op {
            0x60 => unpack(8, false),
            0x61 => unpack(16, false),
            0x62 => unpack(32, false),
            0x6c => unpack(64, false),
            0x68 => unpack(8, true),
            0x69 => unpack(16, true),
            0x6a => unpack(32, true),
            0x6d => unpack(64, true),
            0x63 => pack(16, true),
            0x67 => pack(16, false),
            0x6b => pack(32, true),
            0x64 => cmp(8, true),
            0x65 => cmp(16, true),
            0x66 => cmp(32, true),
            0x74 => cmp(8, false),
            0x75 => cmp(16, false),
            0x76 => cmp(32, false),
            0xd1 => shift_lanes(d, 16, count, 0),
            0xd2 => shift_lanes(d, 32, count, 0),
            0xd3 => shift_lanes(d, 64, count, 0),
            0xe1 => shift_lanes(d, 16, count, 1),
            0xe2 => shift_lanes(d, 32, count, 1),
            0xf1 => shift_lanes(d, 16, count, 2),
            0xf2 => shift_lanes(d, 32, count, 2),
            0xf3 => shift_lanes(d, 64, count, 2),
            0xd4 => map2(d, s, 64, |a, b| a.wrapping_add(b)),
            0xfb => map2(d, s, 64, |a, b| a.wrapping_sub(b)),
            0xfc => map2(d, s, 8, |a, b| a.wrapping_add(b)),
            0xfd => map2(d, s, 16, |a, b| a.wrapping_add(b)),
            0xfe => map2(d, s, 32, |a, b| a.wrapping_add(b)),
            0xf8 => map2(d, s, 8, |a, b| a.wrapping_sub(b)),
            0xf9 => map2(d, s, 16, |a, b| a.wrapping_sub(b)),
            0xfa => map2(d, s, 32, |a, b| a.wrapping_sub(b)),
            0xd5 => map2(d, s, 16, |a, b| a.wrapping_mul(b)),
            0xe5 => map2(d, s, 16, |a, b| ((sxl(a, 16) * sxl(b, 16)) >> 16) as u64),
            0xe4 => map2(d, s, 16, |a, b| (a * b) >> 16),
            0xf4 => (lane(d, 32, 0) * lane(s, 32, 0)) as u128 | ((lane(d, 32, 2) * lane(s, 32, 2)) as u128) << 64,
            0xf5 => {
                let mut r = 0u128;
                for i in 0..4 {
                    let v = sxl(lane(d, 16, 2 * i), 16) * sxl(lane(s, 16, 2 * i), 16) + sxl(lane(d, 16, 2 * i + 1), 16) * sxl(lane(s, 16, 2 * i + 1), 16);
                    set_lane(&mut r, 32, i, v as u64);
                }
                r
            }
            0xf6 => {
                let half = |o: u32| (0..8).map(|i| (lane(d, 8, o + i) as i64 - lane(s, 8, o + i) as i64).unsigned_abs()).sum::<u64>();
                half(0) as u128 | (half(8) as u128) << 64
            }
            0xd8 => map2(d, s, 8, |a, b| a.saturating_sub(b)),
            0xd9 => map2(d, s, 16, |a, b| a.saturating_sub(b)),
            0xdc => map2(d, s, 8, |a, b| (a + b).min(0xff)),
            0xdd => map2(d, s, 16, |a, b| (a + b).min(0xffff)),
            0xe8 => map2(d, s, 8, |a, b| sat_s(sxl(a, 8) - sxl(b, 8), 8)),
            0xe9 => map2(d, s, 16, |a, b| sat_s(sxl(a, 16) - sxl(b, 16), 16)),
            0xec => map2(d, s, 8, |a, b| sat_s(sxl(a, 8) + sxl(b, 8), 8)),
            0xed => map2(d, s, 16, |a, b| sat_s(sxl(a, 16) + sxl(b, 16), 16)),
            0xda => map2(d, s, 8, |a, b| a.min(b)),
            0xde => map2(d, s, 8, |a, b| a.max(b)),
            0xea => map2(d, s, 16, |a, b| if sxl(a, 16) < sxl(b, 16) { a } else { b }),
            0xee => map2(d, s, 16, |a, b| if sxl(a, 16) > sxl(b, 16) { a } else { b }),
            0xe0 => map2(d, s, 8, |a, b| (a + b + 1) >> 1),
            0xe3 => map2(d, s, 16, |a, b| (a + b + 1) >> 1),
            0xdb => d & s,
            0xdf => !d & s,
            0xeb => d | s,
            0xef => d ^ s,
            _ => return None,
        })
    }
}

/// kind: 0 logical right, 1 arithmetic right, 2 left.
fn shift_lanes(x: u128, bits: u32, count: u64, kind: u8) -> u128 {
    map2(x, 0, bits, |a, _| {
        if count >= bits as u64 {
            if kind == 1 { if sxl(a, bits) < 0 { u64::MAX >> (64 - bits) } else { 0 } } else { 0 }
        } else {
            let c = count as u32;
            match kind {
                0 => a >> c,
                1 => (sxl(a, bits) >> c) as u64 & (u64::MAX >> (64 - bits)),
                _ => (a << c) & (u64::MAX >> (64 - bits)),
            }
        }
    })
}
