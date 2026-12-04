//! Milestone 2: x86-64 → WebAssembly block translator.
//!
//! A block is a straight run of guest instructions ending at a jump, a
//! conditional jump, or the first instruction the translator does not
//! handle. Each block becomes a tiny WebAssembly module with one exported
//! function `b(budget: i32) -> i32` that works directly on the CPU state and
//! guest RAM inside the core's own linear memory.
//!
//! * Guest registers live in WebAssembly locals while the block runs.
//! * A block whose jump targets its own start becomes a native `loop`, so hot
//!   loops never leave WebAssembly (up to `budget` iterations per call).
//! * Arithmetic flags are computed lazily: the last flag-setting operation is
//!   remembered and flags are only built when something reads them.
//! * Every memory access goes through the CPU's software TLB, so paging and
//!   page protection apply exactly as in the interpreter. A TLB miss, an
//!   access that crosses a page, or a store to a page holding translated
//!   code exits to the interpreter first (which walks the page tables, raises
//!   page faults, or flushes the translation cache for self-modifying code).
//! * Blocks never cross a virtual page, and loops stop after `budget` guest
//!   instructions so timer interrupts arrive on time.
//!
//! Return value: 0 = block finished (rip updated), 1 = the interpreter must
//! execute the instruction at rip (fault or write to code), 2 = the budget
//! is smaller than the block, nothing was run.

use crate::cpu::{CF, OFF_CPL, OFF_ICOUNT, OFF_RFLAGS, OFF_RIP, OF, PF, SF, TLB_PHYS, TLB_SIZE, TLB_W, ZF};
use crate::memory::Memory;

/// Where things live in the linear memory the generated code will use.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// address of the `Cpu` struct
    pub cpu: u32,
    /// address of guest physical address 0
    pub ram: u32,
    /// address of the code-page table (one byte per 4 KB page)
    pub pages: u32,
    /// address of the `Tlb`
    pub tlb: u32,
}

pub const MAX_INSNS: usize = 48;
/// Shortest non-looping block worth translating.
pub const MIN_BLOCK: usize = 6;

// ------------------------------------------------------------------ decode

#[derive(Clone, Copy, Debug, PartialEq)]
struct Addr {
    base: Option<u8>,
    index: Option<(u8, u8)>,
    disp: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Reg(u8),
    Mem(Addr),
    Imm(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ins {
    Mov { size: u8, dst: Op, src: Op },
    /// 0 add, 1 or, 4 and, 5 sub, 6 xor, 7 cmp, 8 test
    Alu { op: u8, size: u8, dst: Op, src: Op },
    Lea { size: u8, dst: u8, addr: Addr },
    IncDec { dec: bool, size: u8, dst: Op },
    /// 0 rol, 1 ror, 4 shl, 5 shr, 7 sar
    Shift { op: u8, size: u8, reg: u8, count: u8 },
    Jcc { cc: u8, target: u64 },
    Jmp { target: u64 },
    Nop,
}

struct Dec<'a> {
    mem: &'a Memory,
    pc: u64,
    rex: u8,
    /// virtual start of the code page and its physical address
    page_va: u64,
    page_pa: u64,
}

impl Dec<'_> {
    fn read(&mut self, n: u64) -> Option<u64> {
        let off = self.pc.wrapping_sub(self.page_va);
        if off + n > 4096 {
            return None; // blocks never cross a page
        }
        let v = self.mem.read(self.page_pa + off, n as u8).ok()?;
        self.pc += n;
        Some(v)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.read(1)? as u8)
    }
    fn i32(&mut self) -> Option<i64> {
        Some(self.read(4)? as u32 as i32 as i64)
    }
    fn i8(&mut self) -> Option<i64> {
        Some(self.u8()? as i8 as i64)
    }

    /// Returns (reg field, r/m operand).
    fn modrm(&mut self) -> Option<(u8, Op)> {
        let b = self.u8()?;
        let md = b >> 6;
        let reg = ((b >> 3) & 7) | ((self.rex & 4) << 1);
        let rm = b & 7;
        if md == 3 {
            return Some((reg, Op::Reg(rm | ((self.rex & 1) << 3))));
        }
        let mut a = Addr { base: None, index: None, disp: 0 };
        if rm == 4 {
            let sib = self.u8()?;
            let idx = ((sib >> 3) & 7) | ((self.rex & 2) << 2);
            if idx != 4 {
                a.index = Some((idx, sib >> 6));
            }
            let base = sib & 7;
            if base == 5 && md == 0 {
                a.disp = self.i32()?;
            } else {
                a.base = Some(base | ((self.rex & 1) << 3));
            }
        } else if rm == 5 && md == 0 {
            return None; // RIP-relative: left to the interpreter for now
        } else {
            a.base = Some(rm | ((self.rex & 1) << 3));
        }
        match md {
            1 => a.disp = a.disp.wrapping_add(self.i8()?),
            2 => a.disp = a.disp.wrapping_add(self.i32()?),
            _ => {}
        }
        Some((reg, Op::Mem(a)))
    }

    fn insn(&mut self) -> Option<Ins> {
        let mut op = self.u8()?;
        if op & 0xf0 == 0x40 {
            self.rex = op;
            op = self.u8()?;
        }
        let sz: u8 = if self.rex & 8 != 0 { 8 } else { 4 };
        let reg_ok = |o: Op, s: u8| !matches!(o, Op::Reg(_)) || s >= 4;
        let ins = match op {
            0x01 | 0x03 | 0x09 | 0x0b | 0x21 | 0x23 | 0x29 | 0x2b | 0x31 | 0x33 | 0x39 | 0x3b | 0x85 => {
                let (r, m) = self.modrm()?;
                let aop = if op == 0x85 { 8 } else { op >> 3 };
                if op & 2 == 0 {
                    Ins::Alu { op: aop, size: sz, dst: m, src: Op::Reg(r) }
                } else {
                    Ins::Alu { op: aop, size: sz, dst: Op::Reg(r), src: m }
                }
            }
            0x05 | 0x0d | 0x25 | 0x2d | 0x35 | 0x3d => {
                let v = self.i32()? as u64;
                Ins::Alu { op: op >> 3, size: sz, dst: Op::Reg(0), src: Op::Imm(v) }
            }
            0x80 | 0x81 | 0x83 => {
                let (r, m) = self.modrm()?;
                let size = if op == 0x80 { 1 } else { sz };
                if !reg_ok(m, size) || matches!(r & 7, 2 | 3) {
                    return None;
                }
                let v = if op == 0x81 { self.i32()? } else { self.i8()? } as u64;
                Ins::Alu { op: r & 7, size, dst: m, src: Op::Imm(v) }
            }
            0x89 | 0x8b => {
                let (r, m) = self.modrm()?;
                if op == 0x89 {
                    Ins::Mov { size: sz, dst: m, src: Op::Reg(r) }
                } else {
                    Ins::Mov { size: sz, dst: Op::Reg(r), src: m }
                }
            }
            0x8d => match self.modrm()? {
                (r, Op::Mem(a)) => Ins::Lea { size: sz, dst: r, addr: a },
                _ => return None,
            },
            0xb8..=0xbf => {
                let reg = (op & 7) | ((self.rex & 1) << 3);
                let v = if sz == 8 {
                    self.read(8)?
                } else {
                    self.i32()? as u64
                };
                Ins::Mov { size: sz, dst: Op::Reg(reg), src: Op::Imm(v) }
            }
            0xc6 | 0xc7 => {
                let (r, m) = self.modrm()?;
                let size = if op == 0xc6 { 1 } else { sz };
                if r & 7 != 0 || !reg_ok(m, size) {
                    return None;
                }
                let v = if op == 0xc6 { self.u8()? as u64 } else { self.i32()? as u64 };
                Ins::Mov { size, dst: m, src: Op::Imm(v) }
            }
            0xc1 | 0xd1 => {
                let (r, m) = self.modrm()?;
                let reg = match m {
                    Op::Reg(n) => n,
                    _ => return None,
                };
                let count = if op == 0xc1 { self.u8()? } else { 1 } & if sz == 8 { 63 } else { 31 };
                if !matches!(r & 7, 0 | 1 | 4 | 5 | 7) {
                    return None;
                }
                if count == 0 {
                    // still a 32-bit write: clears the upper half
                    Ins::Mov { size: sz, dst: Op::Reg(reg), src: Op::Reg(reg) }
                } else {
                    Ins::Shift { op: r & 7, size: sz, reg, count }
                }
            }
            0xff => {
                let (r, m) = self.modrm()?;
                if r & 7 > 1 {
                    return None;
                }
                Ins::IncDec { dec: r & 7 == 1, size: sz, dst: m }
            }
            0x70..=0x7f => {
                let d = self.i8()?;
                Ins::Jcc { cc: op & 15, target: self.pc.wrapping_add(d as u64) }
            }
            0xeb => {
                let d = self.i8()?;
                Ins::Jmp { target: self.pc.wrapping_add(d as u64) }
            }
            0xe9 => {
                let d = self.i32()?;
                Ins::Jmp { target: self.pc.wrapping_add(d as u64) }
            }
            0x0f => {
                let o2 = self.u8()?;
                match o2 {
                    0x80..=0x8f => {
                        let d = self.i32()?;
                        Ins::Jcc { cc: o2 & 15, target: self.pc.wrapping_add(d as u64) }
                    }
                    0x1f => {
                        self.modrm()?;
                        Ins::Nop
                    }
                    _ => return None,
                }
            }
            0x90 => Ins::Nop,
            _ => return None,
        };
        Some(ins)
    }
}

// ------------------------------------------------------------------ emit

// local indexes: 0 = budget (i32 param), then 30 i64 (1..=30), then 4 i32
const fn reg_local(n: u8) -> u32 {
    1 + n as u32
}
const FL: u32 = 17;
const FA: u32 = 18;
const FB: u32 = 19;
const FR: u32 = 20;
const T1: u32 = 21;
const T2: u32 = 22;
const IT: u32 = 23;
const FRIP: u32 = 24;
const FIC: u32 = 25;
const RIPO: u32 = 26;
const ICADD: u32 = 27;
const T3: u32 = 28;
const U: u32 = 29; // 1 if running at CPL 3
const LIM: u32 = 30; // loop passes allowed by the budget
const C: u32 = 31; // i32
const STATUS: u32 = 32; // i32
const A32: u32 = 33; // i32: TLB slot offset

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Add,
    Sub,
    Logic,
    Inc,
    Dec,
    /// FA = CF (0/1), FB = OF (0/1), FR = result
    Shift,
}

struct Em {
    b: Vec<u8>,
    depth: u32,
    rec: Option<(Kind, u8)>,
    used: u16,
    written: u16,
    lay: Layout,
}

fn leb_u(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}
fn leb_s(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
        out.push(if done { byte } else { byte | 0x80 });
        if done {
            return;
        }
    }
}

fn mask(size: u8) -> u64 {
    if size == 8 { u64::MAX } else { (1u64 << (size * 8)) - 1 }
}

// opcodes
const LGET: u8 = 0x20;
const LSET: u8 = 0x21;
const I64C: u8 = 0x42;
const I32C: u8 = 0x41;
const ADD: u8 = 0x7c;
const SUB: u8 = 0x7d;
const MUL: u8 = 0x7e;
const AND: u8 = 0x83;
const OR: u8 = 0x84;
const XOR: u8 = 0x85;
const SHL: u8 = 0x86;
const SHRS: u8 = 0x87;
const SHRU: u8 = 0x88;
const EQZ: u8 = 0x50;
const EQ: u8 = 0x51;
const LTU: u8 = 0x54;
const GTU: u8 = 0x56;
const WRAP: u8 = 0xa7;
const EXTU: u8 = 0xad;

impl Em {
    fn op(&mut self, o: u8) -> &mut Self {
        self.b.push(o);
        self
    }
    fn get(&mut self, l: u32) -> &mut Self {
        self.b.push(LGET);
        leb_u(&mut self.b, l as u64);
        self
    }
    fn set(&mut self, l: u32) -> &mut Self {
        self.b.push(LSET);
        leb_u(&mut self.b, l as u64);
        self
    }
    fn c64(&mut self, v: u64) -> &mut Self {
        self.b.push(I64C);
        leb_s(&mut self.b, v as i64);
        self
    }
    fn c32(&mut self, v: i32) -> &mut Self {
        self.b.push(I32C);
        leb_s(&mut self.b, v as i64);
        self
    }
    fn mem(&mut self, o: u8, align: u32, off: u32) -> &mut Self {
        self.b.push(o);
        leb_u(&mut self.b, align as u64);
        leb_u(&mut self.b, off as u64);
        self
    }
    fn open(&mut self, o: u8) -> &mut Self {
        self.b.push(o);
        self.b.push(0x40);
        self.depth += 1;
        self
    }
    fn end(&mut self) -> &mut Self {
        self.b.push(0x0b);
        self.depth -= 1;
        self
    }
    fn br(&mut self, label_depth: u32) -> &mut Self {
        self.b.push(0x0c);
        leb_u(&mut self.b, (self.depth - label_depth) as u64);
        self
    }
    fn br_if(&mut self, label_depth: u32) -> &mut Self {
        self.b.push(0x0d);
        leb_u(&mut self.b, (self.depth - label_depth) as u64);
        self
    }

    fn reg(&mut self, n: u8, size: u8) {
        self.used |= 1 << n;
        self.get(reg_local(n));
        if size < 8 {
            self.c64(mask(size)).op(AND);
        }
    }
    fn set_reg(&mut self, n: u8) {
        self.used |= 1 << n;
        self.written |= 1 << n;
        self.set(reg_local(n));
    }

    /// Push the effective address (i64).
    fn ea(&mut self, a: Addr) {
        self.c64(a.disp as u64);
        if let Some(b) = a.base {
            self.reg(b, 8);
            self.op(ADD);
        }
        if let Some((i, s)) = a.index {
            self.reg(i, 8);
            if s > 0 {
                self.c64(s as u64).op(SHL);
            }
            self.op(ADD);
        }
    }

    /// Leave to the interpreter if the i32 on the stack is non-zero.
    fn exit_if(&mut self, fault: u32, rip: u64, idx: u64) {
        self.open(0x04); // if
        let saved = self.rec;
        self.flush();
        self.rec = saved;
        self.c64(rip).set(FRIP).c64(idx).set(FIC);
        self.br(fault);
        self.end();
    }

    /// Translate the operand's virtual address through the TLB into a
    /// physical address in T1, or leave to the interpreter.
    fn check(&mut self, a: Addr, size: u8, store: bool, fault: u32, rip: u64, idx: u64) {
        let tlb = self.lay.tlb;
        self.ea(a);
        self.set(T1);
        // crosses a page?
        self.get(T1).c64(0xfff).op(AND).c64(4096 - size as u64).op(GTU);
        // TLB key and slot
        self.get(T1).c64(12).op(SHRU).c64(1).op(SHL).get(U).op(OR).c64(1).op(ADD).set(T3);
        self.get(T1).c64(12).op(SHRU).c64(TLB_SIZE as u64 - 1).op(AND).op(WRAP).c32(8).op(0x6c).set(A32);
        self.get(A32).mem(0x29, 3, tlb + if store { TLB_W } else { 0 }).get(T3).op(0x52); // tag != key
        self.op(0x72); // i32.or
        self.exit_if(fault, rip, idx);
        // physical address
        self.get(A32).mem(0x29, 3, tlb + TLB_PHYS).get(T1).c64(0xfff).op(AND).op(OR).set(T1);
        if store {
            // translated code on this page? let the interpreter do the store
            let pages = self.lay.pages as i32;
            self.c32(pages).get(T1).c64(12).op(SHRU).op(WRAP).op(0x6a).mem(0x2d, 0, 0);
            self.exit_if(fault, rip, idx);
        }
    }

    fn load(&mut self, size: u8) {
        // address is (i32)T1; RAM base folded into the offset
        self.get(T1).op(WRAP);
        let (o, al) = match size {
            1 => (0x31, 0),
            2 => (0x33, 1),
            4 => (0x35, 2),
            _ => (0x29, 3),
        };
        let ram = self.lay.ram;
        self.mem(o, al, ram);
    }
    /// Store the i64 in local `src` to (T1).
    fn store(&mut self, size: u8, src: u32) {
        self.get(T1).op(WRAP).get(src);
        let (o, al) = match size {
            1 => (0x3c, 0),
            2 => (0x3d, 1),
            4 => (0x3e, 2),
            _ => (0x37, 3),
        };
        let ram = self.lay.ram;
        self.mem(o, al, ram);
    }

    /// Push one operand value (i64, masked to size). Memory operands must
    /// have been checked already (address in T1).
    fn val(&mut self, o: Op, size: u8) {
        match o {
            Op::Reg(n) => self.reg(n, size),
            Op::Imm(v) => {
                self.c64(v & mask(size));
            }
            Op::Mem(_) => self.load(size),
        }
    }

    fn sign(&mut self, size: u8) {
        // value on stack -> its sign bit as i32 0/1
        self.c64(size as u64 * 8 - 1).op(SHRU).op(WRAP).c32(1).op(0x71);
    }

    /// Push a flag (i32 0/1) for the current lazy record.
    fn flag(&mut self, f: u64) {
        let from_fl = |e: &mut Em| {
            e.get(FL).c64(f.trailing_zeros() as u64).op(SHRU).op(WRAP).c32(1).op(0x71);
        };
        let Some((k, size)) = self.rec else { return from_fl(self) };
        match f {
            ZF => {
                self.get(FR).op(EQZ);
            }
            SF => {
                self.get(FR);
                self.sign(size);
            }
            PF => {
                self.get(FR).c64(0xff).op(AND).op(0x7b).c64(1).op(AND).op(EQZ);
            }
            CF => match k {
                Kind::Add => {
                    self.get(FR).get(FA).op(LTU);
                }
                Kind::Sub => {
                    self.get(FA).get(FB).op(LTU);
                }
                Kind::Logic => {
                    self.c32(0);
                }
                Kind::Shift => {
                    self.get(FA).op(WRAP);
                }
                Kind::Inc | Kind::Dec => from_fl(self),
            },
            _ => match k {
                Kind::Add => {
                    self.get(FA).get(FR).op(XOR).get(FB).get(FR).op(XOR).op(AND);
                    self.sign(size);
                }
                Kind::Sub => {
                    self.get(FA).get(FB).op(XOR).get(FA).get(FR).op(XOR).op(AND);
                    self.sign(size);
                }
                Kind::Logic => {
                    self.c32(0);
                }
                Kind::Shift => {
                    self.get(FB).op(WRAP);
                }
                Kind::Inc => {
                    self.get(FR).c64(1u64 << (size * 8 - 1)).op(EQ);
                }
                Kind::Dec => {
                    self.get(FR).c64((1u64 << (size * 8 - 1)) - 1).op(EQ);
                }
            },
        }
    }

    /// Build the record's flags into FL (no-op without a record).
    fn flush(&mut self) {
        let Some((k, _)) = self.rec else { return };
        let keep_cf = matches!(k, Kind::Inc | Kind::Dec);
        let clear = PF | ZF | SF | OF | if keep_cf { 0 } else { CF };
        self.get(FL).c64(!clear).op(AND);
        let list: &[u64] = if keep_cf { &[PF, ZF, SF, OF] } else { &[CF, PF, ZF, SF, OF] };
        for &f in list {
            self.flag(f);
            self.op(EXTU).c64(f.trailing_zeros() as u64).op(SHL).op(OR);
        }
        self.set(FL);
        self.rec = None;
    }

    fn cond(&mut self, cc: u8) {
        match cc >> 1 {
            0 => self.flag(OF),
            1 => self.flag(CF),
            2 => self.flag(ZF),
            3 => {
                self.flag(CF);
                self.flag(ZF);
                self.op(0x72);
            }
            4 => self.flag(SF),
            5 => self.flag(PF),
            6 => {
                self.flag(SF);
                self.flag(OF);
                self.op(0x73);
            }
            _ => {
                self.flag(SF);
                self.flag(OF);
                self.op(0x73);
                self.flag(ZF);
                self.op(0x72);
            }
        }
        if cc & 1 != 0 {
            self.op(0x45); // i32.eqz
        }
    }
}

/// Does `ins` replace all five arithmetic flags without reading them?
fn full_writer(i: &Ins) -> bool {
    matches!(i, Ins::Alu { .. } | Ins::Shift { op: 4 | 5 | 7, .. })
}
fn touches_memory(i: &Ins) -> bool {
    match i {
        Ins::Mov { dst, src, .. } | Ins::Alu { dst, src, .. } => matches!(dst, Op::Mem(_)) || matches!(src, Op::Mem(_)),
        Ins::IncDec { dst, .. } => matches!(dst, Op::Mem(_)),
        _ => false,
    }
}

/// Translate the block at virtual address `rip`, whose code page is at
/// physical address `code_pa` (the page containing rip). Returns a complete
/// WebAssembly module, or None if the first instruction is not supported.
pub fn translate(mem: &mut Memory, rip: u64, code_pa: u64, lay: Layout, min_block: usize) -> Option<Vec<u8>> {
    let page_va = rip & !0xfff;
    let page_pa = code_pa & !0xfff;
    // ---- decode
    let mut list: Vec<(u64, Ins, u64)> = Vec::new();
    let mut pc = rip;
    while list.len() < MAX_INSNS {
        let mut d = Dec { mem, pc, rex: 0, page_va, page_pa };
        let Some(ins) = d.insn() else { break };
        list.push((pc, ins, d.pc));
        pc = d.pc;
        if matches!(ins, Ins::Jcc { .. } | Ins::Jmp { .. }) {
            break;
        }
    }
    if list.is_empty() {
        return None;
    }
    let end_pc = pc;
    let n = list.len() as u64;
    let looping = matches!(list.last().unwrap().1, Ins::Jcc { target, .. } | Ins::Jmp { target } if target == rip);
    // A short block that is not a loop costs more to enter (a call from
    // JavaScript) than it saves; leave it to the interpreter.
    if !looping && list.len() < min_block {
        return None;
    }

    // can the back edge skip building flags? (see module docs)
    let mut skip_flush = false;
    for (_, i, _) in &list {
        if touches_memory(i) {
            break;
        }
        if full_writer(i) {
            skip_flush = true;
            break;
        }
        if matches!(i, Ins::IncDec { .. } | Ins::Shift { .. } | Ins::Jcc { .. }) {
            break;
        }
    }

    let mut e = Em { b: Vec::new(), depth: 0, rec: None, used: 0, written: 0, lay };
    e.open(0x02); // block $done
    let done = e.depth;
    e.open(0x02); // block $fault
    let fault = e.depth;
    let top = if looping {
        e.open(0x03);
        e.depth
    } else {
        0
    };

    for (k, &(at, ins, next)) in list.iter().enumerate() {
        let k = k as u64;
        match ins {
            Ins::Nop => {}
            Ins::Mov { size, dst, src } => {
                if let Op::Mem(a) = src {
                    e.check(a, size, false, fault, at, k);
                }
                if let Op::Mem(a) = dst {
                    e.check(a, size, true, fault, at, k);
                }
                e.val(src, size);
                match dst {
                    Op::Reg(r) => e.set_reg(r),
                    _ => {
                        e.set(T2);
                        e.store(size, T2);
                    }
                }
            }
            Ins::Lea { size, dst, addr } => {
                e.ea(addr);
                if size < 8 {
                    e.c64(mask(size)).op(AND);
                }
                e.set_reg(dst);
            }
            Ins::Alu { op, size, dst, src } => {
                let writes = op < 7;
                if let Op::Mem(a) = dst {
                    e.check(a, size, writes, fault, at, k);
                }
                if let Op::Mem(a) = src {
                    e.check(a, size, false, fault, at, k);
                }
                e.val(dst, size);
                e.set(FA);
                e.val(src, size);
                e.set(FB);
                e.get(FA).get(FB);
                let (w, kind) = match op {
                    0 => (ADD, Kind::Add),
                    1 => (OR, Kind::Logic),
                    4 | 8 => (AND, Kind::Logic),
                    6 => (XOR, Kind::Logic),
                    _ => (SUB, Kind::Sub),
                };
                e.op(w);
                if size < 8 {
                    e.c64(mask(size)).op(AND);
                }
                e.set(FR);
                e.rec = Some((kind, size));
                if writes && op != 8 {
                    match dst {
                        Op::Reg(r) => {
                            e.get(FR);
                            e.set_reg(r);
                        }
                        _ => e.store(size, FR),
                    }
                }
            }
            Ins::IncDec { dec, size, dst } => {
                if let Op::Mem(a) = dst {
                    e.check(a, size, true, fault, at, k);
                }
                e.flush(); // CF must survive
                e.val(dst, size);
                e.set(FA);
                e.c64(1).set(FB);
                e.get(FA).c64(1).op(if dec { SUB } else { ADD });
                if size < 8 {
                    e.c64(mask(size)).op(AND);
                }
                e.set(FR);
                e.rec = Some((if dec { Kind::Dec } else { Kind::Inc }, size));
                match dst {
                    Op::Reg(r) => {
                        e.get(FR);
                        e.set_reg(r);
                    }
                    _ => e.store(size, FR),
                }
            }
            Ins::Shift { op, size, reg, count } => {
                let bits = size as u64 * 8;
                let c = count as u64;
                let m = mask(size);
                if op <= 1 {
                    // rotates: only CF changes (matches the interpreter)
                    e.flush();
                    if size == 8 {
                        e.reg(reg, 8);
                        e.c64(c).op(if op == 0 { 0x89 } else { 0x8a });
                    } else {
                        e.reg(reg, 4);
                        e.op(WRAP).c32(c as i32).op(if op == 0 { 0x77 } else { 0x78 }).op(EXTU);
                    }
                    e.set(T2);
                    e.get(T2);
                    e.set_reg(reg);
                    e.get(FL).c64(!CF).op(AND);
                    e.get(T2);
                    if op == 0 {
                        e.c64(1).op(AND);
                    } else {
                        e.c64(bits - 1).op(SHRU);
                    }
                    e.op(OR).set(FL);
                } else {
                    e.reg(reg, size);
                    e.set(T2); // original value
                    // result -> FR
                    match op {
                        4 => {
                            e.get(T2).c64(c).op(SHL).c64(m).op(AND);
                        }
                        5 => {
                            e.get(T2).c64(c).op(SHRU);
                        }
                        _ => {
                            e.get(T2);
                            if size == 4 {
                                e.op(0xc4); // i64.extend32_s
                            }
                            e.c64(c).op(SHRS).c64(m).op(AND);
                        }
                    }
                    e.set(FR);
                    // CF -> FA
                    match op {
                        4 => {
                            e.get(T2).c64(bits - c).op(SHRU).c64(1).op(AND);
                        }
                        5 => {
                            e.get(T2).c64(c - 1).op(SHRU).c64(1).op(AND);
                        }
                        _ => {
                            e.get(T2);
                            if size == 4 {
                                e.op(0xc4);
                            }
                            e.c64(c - 1).op(SHRS).c64(1).op(AND);
                        }
                    }
                    e.set(FA);
                    // OF -> FB
                    match op {
                        4 => {
                            e.get(FR).c64(bits - 1).op(SHRU).get(FA).op(XOR);
                        }
                        5 => {
                            e.get(T2).c64(bits - 1).op(SHRU);
                        }
                        _ => {
                            e.c64(0);
                        }
                    }
                    e.set(FB);
                    e.rec = Some((Kind::Shift, size));
                    e.get(FR);
                    e.set_reg(reg);
                }
            }
            Ins::Jcc { cc, target } => {
                e.cond(cc);
                e.set(C);
                emit_exit_branch(&mut e, looping, target == rip && looping, skip_flush, top, done, rip, target, next, n);
            }
            Ins::Jmp { target } => {
                e.c32(1).set(C);
                emit_exit_branch(&mut e, looping, target == rip && looping, skip_flush, top, done, rip, target, next, n);
            }
        }
    }
    // fell off the end (unsupported instruction or length limit)
    if !matches!(list.last().unwrap().1, Ins::Jcc { .. } | Ins::Jmp { .. }) {
        e.flush();
        e.c64(end_pc).set(RIPO);
        e.c64(n).set(ICADD);
        e.br(done);
    }
    if looping {
        e.end();
    }
    e.end(); // $fault
    // fault path
    e.get(FRIP).set(RIPO);
    e.get(IT).c64(n).op(MUL).get(FIC).op(ADD).set(ICADD);
    e.c32(1).set(STATUS);
    e.end(); // $done

    // common exit: write back
    let body_main = std::mem::take(&mut e.b);
    let cpu = lay.cpu;
    let mut out = Em { b: Vec::new(), depth: 0, rec: None, used: 0, written: 0, lay };
    // not enough budget for one pass: return 2 so the interpreter runs up to
    // the next event exactly (interrupts then land on the same instruction)
    out.get(0).c32(n as i32).op(0x49); // i32.lt_u
    out.open(0x04).c32(2).op(0x0f).end(); // if { return 2 }
    // prologue
    for r in 0..16u8 {
        if e.used & (1 << r) != 0 {
            out.c32(cpu as i32).mem(0x29, 3, r as u32 * 8).set(reg_local(r));
        }
    }
    out.c32(cpu as i32).mem(0x29, 3, OFF_RFLAGS).set(FL);
    out.c32(cpu as i32).mem(0x29, 3, OFF_CPL).c64(3).op(EQ).op(EXTU).set(U);
    out.get(0).c32(n as i32).op(0x6e).op(EXTU).set(LIM); // budget / n (i32.div_u)
    out.b.extend_from_slice(&body_main);
    for r in 0..16u8 {
        if e.written & (1 << r) != 0 {
            out.c32(cpu as i32).get(reg_local(r)).mem(0x37, 3, r as u32 * 8);
        }
    }
    out.c32(cpu as i32).get(FL).mem(0x37, 3, OFF_RFLAGS);
    out.c32(cpu as i32).get(RIPO).mem(0x37, 3, OFF_RIP);
    out.c32(cpu as i32).c32(cpu as i32).mem(0x29, 3, OFF_ICOUNT).get(ICADD).op(ADD).mem(0x37, 3, OFF_ICOUNT);
    out.get(STATUS);
    out.op(0x0b); // end of function

    mem.mark_code(page_pa + (rip - page_va), (end_pc - rip) as usize);
    Some(module(&out.b))
}

#[allow(clippy::too_many_arguments)]
fn emit_exit_branch(e: &mut Em, looping: bool, back: bool, skip_flush: bool, top: u32, done: u32, start: u64, target: u64, fall: u64, n: u64) {
    if looping {
        e.get(IT).c64(1).op(ADD).set(IT);
    }
    e.get(C);
    e.open(0x04); // if taken
    let saved = e.rec;
    if back {
        if !skip_flush {
            e.flush();
        }
        e.get(IT).get(LIM).op(LTU).br_if(top);
        e.rec = saved;
        e.c64(start).set(RIPO);
    } else {
        e.c64(target).set(RIPO);
    }
    e.b.push(0x05); // else
    e.c64(fall).set(RIPO);
    e.end();
    e.rec = saved;
    e.flush();
    if looping {
        e.get(IT).c64(n).op(MUL).set(ICADD);
    } else {
        e.c64(n).set(ICADD);
    }
    e.br(done);
}

/// Wrap a function body into a module: imports env.memory, exports "b".
fn module(body: &[u8]) -> Vec<u8> {
    let mut m = vec![0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
    let sec = |id: u8, data: &[u8], m: &mut Vec<u8>| {
        m.push(id);
        leb_u(m, data.len() as u64);
        m.extend_from_slice(data);
    };
    sec(1, &[1, 0x60, 1, 0x7f, 1, 0x7f], &mut m); // (i32) -> i32
    sec(2, &[1, 3, b'e', b'n', b'v', 6, b'm', b'e', b'm', b'o', b'r', b'y', 2, 0, 1], &mut m);
    sec(3, &[1, 0], &mut m);
    sec(7, &[1, 1, b'b', 0, 0], &mut m);
    let mut f = Vec::new();
    f.extend_from_slice(&[2, 30, 0x7e, 4, 0x7f]); // 30 x i64, 4 x i32 locals
    f.extend_from_slice(body);
    let mut code = vec![1];
    leb_u(&mut code, f.len() as u64);
    code.extend_from_slice(&f);
    sec(10, &code, &mut m);
    m
}
