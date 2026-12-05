//! x87 floating-point unit.
//!
//! Values are kept as f64 rather than 80-bit extended precision, which is
//! what 64-bit Windows code expects anyway (MSVC sets the x87 to 53-bit
//! precision and `long double` is `double`). 80-bit loads and stores are
//! converted.

use super::*;

#[derive(Clone)]
pub struct Fpu {
    regs: [f64; 8],
    /// bit i set = physical register i is empty
    empty: u8,
    top: u8,
    pub cw: u16,
    /// condition codes C0 C1 C2 C3 (bits 8, 9, 10, 14) and exception flags
    sw: u16,
}

impl Default for Fpu {
    fn default() -> Self {
        Fpu { regs: [0.0; 8], empty: 0xff, top: 0, cw: 0x37f, sw: 0 }
    }
}

const C0: u16 = 1 << 8;
const C1: u16 = 1 << 9;
const C2: u16 = 1 << 10;
const C3: u16 = 1 << 14;

impl Fpu {
    fn phys(&self, i: u8) -> usize {
        ((self.top + i) & 7) as usize
    }
    pub fn st(&self, i: u8) -> f64 {
        self.regs[self.phys(i)]
    }
    fn set(&mut self, i: u8, v: f64) {
        let p = self.phys(i);
        self.regs[p] = v;
        self.empty &= !(1 << p);
    }
    fn push(&mut self, v: f64) {
        self.top = (self.top + 7) & 7;
        self.set(0, v);
    }
    fn pop(&mut self) -> f64 {
        let v = self.st(0);
        self.empty |= 1 << self.phys(0);
        self.top = (self.top + 1) & 7;
        v
    }
    pub fn status(&self) -> u16 {
        (self.sw & !(7 << 11)) | ((self.top as u16) << 11)
    }
    /// FXSAVE's abridged tag byte: bit set = register in use.
    pub fn abridged_tag(&self) -> u8 {
        !self.empty
    }
    pub fn restore(&mut self, cw: u16, sw: u16, tag: u8, st: [f64; 8]) {
        self.cw = cw;
        self.sw = sw;
        self.top = ((sw >> 11) & 7) as u8;
        self.empty = !tag;
        for (i, v) in st.iter().enumerate() {
            let p = self.phys(i as u8);
            self.regs[p] = *v;
        }
    }
    fn set_cc(&mut self, c3: bool, c2: bool, c0: bool) {
        self.sw = (self.sw & !(C0 | C1 | C2 | C3)) | if c3 { C3 } else { 0 } | if c2 { C2 } else { 0 } | if c0 { C0 } else { 0 };
    }
    fn compare(&mut self, a: f64, b: f64) {
        if a.is_nan() || b.is_nan() {
            self.set_cc(true, true, true);
        } else {
            self.set_cc(a == b, false, a < b);
        }
    }
    fn round(&self, x: f64) -> f64 {
        match (self.cw >> 10) & 3 {
            0 => x.round_ties_even(),
            1 => x.floor(),
            2 => x.ceil(),
            _ => x.trunc(),
        }
    }
}

/// f64 -> 80-bit extended.
pub fn to_ext(x: f64) -> [u8; 10] {
    let b = x.to_bits();
    let sign = (b >> 63) as u16;
    let exp = ((b >> 52) & 0x7ff) as i32;
    let frac = b & ((1 << 52) - 1);
    let (e, m): (u16, u64) = if exp == 0 && frac == 0 {
        (0, 0)
    } else if exp == 0x7ff {
        (0x7fff, (1 << 63) | (frac << 11))
    } else if exp == 0 {
        // subnormal double: normalise
        let lz = frac.leading_zeros() as i32 - 11;
        ((1 - 1023 + 16383 - lz) as u16, (frac << (11 + lz)) | (1 << 63))
    } else {
        ((exp - 1023 + 16383) as u16, (1 << 63) | (frac << 11))
    };
    let mut out = [0u8; 10];
    out[..8].copy_from_slice(&m.to_le_bytes());
    out[8..].copy_from_slice(&((sign << 15) | e).to_le_bytes());
    out
}

/// 80-bit extended -> f64 (rounded to nearest).
pub fn from_ext(b: &[u8; 10]) -> f64 {
    let m = u64::from_le_bytes(b[..8].try_into().unwrap());
    let se = u16::from_le_bytes([b[8], b[9]]);
    let sign = if se >> 15 != 0 { -1.0 } else { 1.0 };
    let e = (se & 0x7fff) as i32;
    if e == 0x7fff {
        return if m << 1 == 0 { sign * f64::INFINITY } else { f64::NAN };
    }
    if m == 0 {
        return sign * 0.0;
    }
    // m * 2^(e - 16383 - 63), computed in two steps to avoid overflow
    let v = (m as f64) * 2f64.powi(-63);
    sign * v * 2f64.powi(e - 16383)
}

impl Cpu {
    fn mem_f(&mut self, mem: &mut Memory, rm: Rm, kind: u8) -> R<f64> {
        let a = self.ea(rm);
        Ok(match kind {
            0 => f32::from_bits(self.vread(mem, a, 4, Acc::Read)? as u32) as f64,
            1 => self.vread(mem, a, 4, Acc::Read)? as u32 as i32 as f64,
            2 => f64::from_bits(self.vread(mem, a, 8, Acc::Read)?),
            _ => self.vread(mem, a, 2, Acc::Read)? as u16 as i16 as f64,
        })
    }

    fn fist(&mut self, mem: &mut Memory, a: u64, v: f64, bytes: u8, trunc: bool) -> R<()> {
        let r = if trunc { v.trunc() } else { self.fpu.round(v) };
        let lim = 2f64.powi(bytes as i32 * 8 - 1);
        let i = if r.is_nan() || r >= lim || r < -lim { 1u64 << (bytes * 8 - 1) } else { r as i64 as u64 };
        self.vwrite(mem, a, bytes, i & mask(bytes))
    }

    fn arith(op: u8, a: f64, b: f64) -> f64 {
        // op: 0 add, 1 mul, 4 sub (a - b), 5 subr (b - a), 6 div (a / b), 7 divr (b / a)
        match op {
            0 => a + b,
            1 => a * b,
            4 => a - b,
            5 => b - a,
            6 => a / b,
            _ => b / a,
        }
    }

    pub(super) fn x87(&mut self, mem: &mut Memory, op: u8, start: u64) -> R<()> {
        let m = self.modrm(mem)?;
        let r = m.reg & 7;
        let ud = Exception::InvalidOpcode { rip: start, opcode: op as u32 };
        let f = &mut self.fpu;
        if let Rm::Mem(..) = m.rm {
            let a = self.ea(m.rm);
            match (op, r) {
                (0xd8 | 0xdc | 0xda | 0xde, _) => {
                    let kind = match op { 0xd8 => 0, 0xdc => 2, 0xda => 1, _ => 3 };
                    let v = self.mem_f(mem, m.rm, kind)?;
                    let f = &mut self.fpu;
                    match r {
                        2 | 3 => {
                            f.compare(f.st(0), v);
                            if r == 3 {
                                f.pop();
                            }
                        }
                        _ => {
                            let x = Self::arith(r, f.st(0), v);
                            f.set(0, x);
                        }
                    }
                }
                (0xd9, 0) => {
                    let v = self.mem_f(mem, m.rm, 0)?;
                    self.fpu.push(v);
                }
                (0xd9, 2 | 3) => {
                    let v = (self.fpu.st(0) as f32).to_bits() as u64;
                    self.vwrite(mem, a, 4, v)?;
                    if r == 3 {
                        self.fpu.pop();
                    }
                }
                (0xd9, 5) => self.fpu.cw = self.vread(mem, a, 2, Acc::Read)? as u16,
                (0xd9, 7) => self.vwrite(mem, a, 2, self.fpu.cw as u64)?,
                (0xd9, 4) | (0xd9, 6) => {} // fldenv / fnstenv: not modelled
                (0xdb, 0) => {
                    let v = self.mem_f(mem, m.rm, 1)?;
                    self.fpu.push(v);
                }
                (0xdb, 1..=3) => {
                    let v = self.fpu.st(0);
                    self.fist(mem, a, v, 4, r == 1)?;
                    if r != 2 {
                        self.fpu.pop();
                    }
                }
                (0xdb, 5) => {
                    let mut e = [0u8; 10];
                    let lo = self.vread(mem, a, 8, Acc::Read)?;
                    let hi = self.vread(mem, a + 8, 2, Acc::Read)?;
                    e[..8].copy_from_slice(&lo.to_le_bytes());
                    e[8..].copy_from_slice(&(hi as u16).to_le_bytes());
                    self.fpu.push(from_ext(&e));
                }
                (0xdb, 7) => {
                    let e = to_ext(self.fpu.st(0));
                    self.vwrite(mem, a, 8, u64::from_le_bytes(e[..8].try_into().unwrap()))?;
                    self.vwrite(mem, a + 8, 2, u16::from_le_bytes([e[8], e[9]]) as u64)?;
                    self.fpu.pop();
                }
                (0xdd, 0) => {
                    let v = self.mem_f(mem, m.rm, 2)?;
                    self.fpu.push(v);
                }
                (0xdd, 1) => {
                    let v = self.fpu.st(0);
                    self.fist(mem, a, v, 8, true)?;
                    self.fpu.pop();
                }
                (0xdd, 2 | 3) => {
                    let v = self.fpu.st(0).to_bits();
                    self.vwrite(mem, a, 8, v)?;
                    if r == 3 {
                        self.fpu.pop();
                    }
                }
                (0xdd, 7) => self.vwrite(mem, a, 2, self.fpu.status() as u64)?,
                (0xdd, 4) | (0xdd, 6) => {}
                (0xdf, 0) => {
                    let v = self.mem_f(mem, m.rm, 3)?;
                    self.fpu.push(v);
                }
                (0xdf, 1..=3) => {
                    let v = self.fpu.st(0);
                    self.fist(mem, a, v, 2, r == 1)?;
                    if r != 2 {
                        self.fpu.pop();
                    }
                }
                (0xdf, 5) => {
                    let v = self.vread(mem, a, 8, Acc::Read)? as i64 as f64;
                    self.fpu.push(v);
                }
                (0xdf, 7) => {
                    let v = self.fpu.st(0);
                    self.fist(mem, a, v, 8, false)?;
                    self.fpu.pop();
                }
                _ => return Err(ud),
            }
            return Ok(());
        }
        let Rm::Reg(rr) = m.rm else { unreachable!() };
        let i = rr & 7;
        match (op, r) {
            (0xd8, _) => match r {
                2 | 3 => {
                    f.compare(f.st(0), f.st(i));
                    if r == 3 {
                        f.pop();
                    }
                }
                _ => {
                    let x = Self::arith(r, f.st(0), f.st(i));
                    f.set(0, x);
                }
            },
            (0xdc | 0xde, _) => {
                if op == 0xde && r == 3 && i == 1 {
                    // fcompp
                    f.compare(f.st(0), f.st(1));
                    f.pop();
                    f.pop();
                    return Ok(());
                }
                if r == 2 || r == 3 {
                    return Err(ud);
                }
                // st(i) = st(i) op st(0)  (Intel's FSUB/FSUBR naming)
                let k = match r { 4 => 5, 5 => 4, 6 => 7, 7 => 6, x => x };
                let x = Self::arith(k, f.st(0), f.st(i));
                f.set(i, x);
                if op == 0xde {
                    f.pop();
                }
            }
            (0xd9, 0) => {
                let v = f.st(i);
                f.push(v);
            }
            (0xd9, 1) => {
                let (a, b) = (f.st(0), f.st(i));
                f.set(0, b);
                f.set(i, a);
            }
            (0xd9, _) => {
                let code = 0xc0 | (r << 3) | i;
                let x = f.st(0);
                match code {
                    0xd0 => {}
                    0xe0 => f.set(0, -x),
                    0xe1 => f.set(0, x.abs()),
                    0xe4 => f.compare(x, 0.0),
                    0xe5 => {
                        let empty = f.empty >> f.phys(0) & 1 != 0;
                        let (c3, c2, c0) = if empty {
                            (true, false, true)
                        } else if x.is_nan() {
                            (false, false, true)
                        } else if x.is_infinite() {
                            (false, true, true)
                        } else if x == 0.0 {
                            (true, false, false)
                        } else if x.is_subnormal() {
                            (true, true, false)
                        } else {
                            (false, true, false)
                        };
                        f.set_cc(c3, c2, c0);
                        if x.is_sign_negative() {
                            f.sw |= C1;
                        }
                    }
                    0xe8 => f.push(1.0),
                    0xe9 => f.push(std::f64::consts::LOG2_10),
                    0xea => f.push(std::f64::consts::LOG2_E),
                    0xeb => f.push(std::f64::consts::PI),
                    0xec => f.push(std::f64::consts::LOG10_2),
                    0xed => f.push(std::f64::consts::LN_2),
                    0xee => f.push(0.0),
                    0xf0 => f.set(0, (x * std::f64::consts::LN_2).exp_m1()),
                    0xf1 => {
                        let y = f.st(1);
                        f.pop();
                        f.set(0, y * x.log2());
                    }
                    0xf2 => {
                        f.set(0, x.tan());
                        f.push(1.0);
                        f.sw &= !C2;
                    }
                    0xf3 => {
                        let y = f.st(1);
                        f.pop();
                        f.set(0, y.atan2(x));
                    }
                    0xf4 => {
                        let e = if x == 0.0 { f64::NEG_INFINITY } else { x.abs().log2().floor() };
                        f.set(0, e);
                        f.push(if x == 0.0 { x } else { x / 2f64.powf(e) });
                    }
                    0xf5 | 0xf8 => {
                        let y = f.st(1);
                        let r = if code == 0xf8 { x % y } else { x - (x / y).round_ties_even() * y };
                        f.set(0, r);
                        f.set_cc(false, false, false);
                    }
                    0xf6 => f.top = (f.top + 7) & 7,
                    0xf7 => f.top = (f.top + 1) & 7,
                    0xf9 => {
                        let y = f.st(1);
                        f.pop();
                        f.set(0, y * x.ln_1p() / std::f64::consts::LN_2);
                    }
                    0xfa => f.set(0, x.sqrt()),
                    0xfb => {
                        f.set(0, x.sin());
                        f.push(x.cos());
                        f.sw &= !C2;
                    }
                    0xfc => {
                        let v = f.round(x);
                        f.set(0, v);
                    }
                    0xfd => {
                        let s = f.st(1).trunc();
                        f.set(0, x * 2f64.powf(s));
                    }
                    0xfe => {
                        f.set(0, x.sin());
                        f.sw &= !C2;
                    }
                    0xff => {
                        f.set(0, x.cos());
                        f.sw &= !C2;
                    }
                    _ => return Err(ud),
                }
            }
            (0xda | 0xdb, 0..=3) => {
                // fcmovcc
                let c = match r {
                    0 => self.rflags & CF != 0,
                    1 => self.rflags & ZF != 0,
                    2 => self.rflags & (CF | ZF) != 0,
                    _ => self.rflags & PF != 0,
                };
                let c = if op == 0xdb { !c } else { c };
                if c {
                    let v = self.fpu.st(i);
                    self.fpu.set(0, v);
                }
            }
            (0xda, 5) if i == 1 => {
                f.compare(f.st(0), f.st(1));
                f.pop();
                f.pop();
            }
            (0xdb, 4) => match i {
                2 => f.sw &= !0x80ff, // fnclex
                3 => *f = Fpu::default(),
                _ => return Err(ud),
            },
            (0xdb, 5 | 6) | (0xdf, 5 | 6) => {
                // fucomi / fcomi (and the popping forms)
                let (a, b) = (f.st(0), f.st(i));
                let (z, p, c) = if a.is_nan() || b.is_nan() { (true, true, true) } else { (a == b, false, a < b) };
                if op == 0xdf {
                    f.pop();
                }
                self.rflags = (self.rflags & !(ZF | PF | CF | OF | SF)) | if z { ZF } else { 0 } | if p { PF } else { 0 } | if c { CF } else { 0 };
            }
            (0xdd, 0) => f.empty |= 1 << f.phys(i),
            (0xdd, 2 | 3) => {
                let v = f.st(0);
                f.set(i, v);
                if r == 3 {
                    f.pop();
                }
            }
            (0xdd, 4 | 5) => {
                f.compare(f.st(0), f.st(i));
                if r == 5 {
                    f.pop();
                }
            }
            (0xdf, 4) if i == 0 => {
                let s = f.status() as u64;
                self.regs[0] = (self.regs[0] & !0xffff) | s;
            }
            _ => return Err(ud),
        }
        Ok(())
    }
}
