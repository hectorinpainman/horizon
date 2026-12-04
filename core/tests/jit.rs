//! Milestone 2 tests: every translated block must leave the machine in
//! exactly the state the interpreter would. Generated WebAssembly is run with
//! the wasmi runtime, laid out in its linear memory the same way the browser
//! build lays it out in the core's memory.

use horizon_core::cpu::{Cpu, Tlb, TlbRef};
use horizon_core::devices::Devices;
use horizon_core::jit::Layout;
use horizon_core::memory::Memory;
use horizon_core::{Machine, HALTED, RUNNING};
use std::collections::HashMap;
use wasmi::{Engine, Linker, Memory as WMem, MemoryType, Module, Store, TypedFunc};

const CPU: u32 = 0x100;
const PAGES: u32 = 0x1000;
const TLB: u32 = 0x2000;
const RAM: u32 = 0x10000;

struct Jit {
    engine: Engine,
    store: Store<()>,
    wmem: WMem,
    m: Machine,
    lay: Layout,
    cache: HashMap<u64, Option<TypedFunc<i32, i32>>>,
    hits: HashMap<u64, u32>,
    gen: u64,
    threshold: u32,
    pub blocks: usize,
    pub calls: usize,
}

impl Jit {
    fn new(ram: usize) -> Self {
        let engine = Engine::default();
        let mut store = Store::new(&engine, ());
        let pages = ((RAM as usize + ram) >> 16) as u32 + 1;
        let wmem = WMem::new(&mut store, MemoryType::new(pages, None).unwrap()).unwrap();
        let base = wmem.data_mut(&mut store).as_mut_ptr();
        // SAFETY: the wasmi memory is never grown, so the pointers stay valid.
        let mem = unsafe { Memory::from_raw(base.add(RAM as usize), ram, base.add(PAGES as usize)) };
        let mut cpu = Cpu::new();
        // SAFETY: as above; the TLB region is 8-byte aligned and unused otherwise.
        cpu.tlb = unsafe { TlbRef::from_raw(base.add(TLB as usize) as *mut Tlb) };
        let m = Machine { cpu, mem, dev: Devices::default(), last: None, irq_log: Vec::new(), win: None };
        let lay = Layout { cpu: CPU, ram: RAM, pages: PAGES, tlb: TLB };
        Jit { engine, store, wmem, m, lay, cache: HashMap::new(), hits: HashMap::new(), gen: 0, threshold: 2, blocks: 0, calls: 0 }
    }

    fn sync_out(&mut self) {
        let d = self.wmem.data_mut(&mut self.store);
        let c = &self.m.cpu;
        let at = CPU as usize;
        for (i, r) in c.regs.iter().enumerate() {
            d[at + i * 8..at + i * 8 + 8].copy_from_slice(&r.to_le_bytes());
        }
        d[at + 128..at + 136].copy_from_slice(&c.rip.to_le_bytes());
        d[at + 136..at + 144].copy_from_slice(&c.rflags.to_le_bytes());
        d[at + 144..at + 152].copy_from_slice(&c.icount.to_le_bytes());
        d[at + 152..at + 160].copy_from_slice(&c.cpl.to_le_bytes());
    }
    fn sync_in(&mut self) {
        let d = self.wmem.data(&self.store);
        let at = CPU as usize;
        let rd = |o: usize| u64::from_le_bytes(d[at + o..at + o + 8].try_into().unwrap());
        for i in 0..16 {
            self.m.cpu.regs[i] = rd(i * 8);
        }
        self.m.cpu.rip = rd(128);
        self.m.cpu.rflags = rd(136);
        self.m.cpu.icount = rd(144);
        self.m.cpu.cpl = rd(152);
    }

    fn compile(&mut self, rip: u64) -> Option<TypedFunc<i32, i32>> {
        let code = self.m.translate_block(rip, self.lay)?;
        let module = Module::new(&self.engine, &code[..]).expect("generated module must validate");
        let mut linker = Linker::<()>::new(&self.engine);
        linker.define("env", "memory", self.wmem).unwrap();
        let inst = linker.instantiate(&mut self.store, &module).unwrap().start(&mut self.store).unwrap();
        self.blocks += 1;
        Some(inst.get_typed_func::<i32, i32>(&self.store, "b").unwrap())
    }

    /// Same dispatch loop as web/horizon.js.
    fn run(&mut self, budget: i32, limit: u64) -> u32 {
        while self.m.cpu.icount < limit {
            if self.m.last.is_some() || !self.m.service() || self.m.last.is_some() {
                break;
            }
            if self.m.cpu.idle {
                continue;
            }
            if self.m.cpu.inhibit {
                self.m.run(1);
                continue;
            }
            if self.m.code_gen() != self.gen {
                self.gen = self.m.code_gen();
                self.cache.clear();
                self.hits.clear();
            }
            let rip = self.m.cpu.rip;
            let f = match self.cache.get(&rip) {
                Some(f) => *f,
                None => {
                    let h = self.hits.entry(rip).or_insert(0);
                    *h += 1;
                    if *h >= self.threshold {
                        let f = self.compile(rip);
                        self.cache.insert(rip, f);
                        f
                    } else {
                        None
                    }
                }
            };
            match f {
                Some(f) => {
                    self.sync_out();
                    let b = (self.m.budget() as i64).min(budget as i64) as i32;
                    let st = f.call(&mut self.store, b).unwrap();
                    self.sync_in();
                    self.calls += 1;
                    match st {
                        1 => {
                            self.m.run(1);
                        }
                        2 => {
                            self.m.run_block(10_000);
                        }
                        _ => {}
                    }
                }
                None => {
                    self.m.run_block(10_000);
                }
            }
        }
        self.m.status()
    }
}

fn interp(bin: &[u8], ram: usize, entry: u64) -> Machine {
    let mut m = Machine::new(ram);
    m.mem.load(entry, bin).unwrap();
    m.cpu.reset(entry, ram as u64);
    m.run(5_000_000_000);
    m
}

fn jit(bin: &[u8], ram: usize, entry: u64, budget: i32) -> Jit {
    let mut j = Jit::new(ram);
    j.m.mem.load(entry, bin).unwrap();
    j.m.cpu.reset(entry, ram as u64);
    j.run(budget, u64::MAX);
    j
}

fn same(a: &Machine, b: &Machine, what: &str) {
    assert_eq!(a.last, b.last, "{what}: stop reason");
    assert_eq!(a.cpu.regs, b.cpu.regs, "{what}: registers");
    assert_eq!(a.cpu.rip, b.cpu.rip, "{what}: rip");
    assert_eq!(a.cpu.rflags, b.cpu.rflags, "{what}: rflags");
    assert_eq!(a.cpu.icount, b.cpu.icount, "{what}: instruction count");
    assert_eq!(a.cpu.output, b.cpu.output, "{what}: output");
}

fn program(name: &str, bin: &[u8], ram: usize) -> Jit {
    let a = interp(bin, ram, 0x1000);
    assert_eq!(a.status(), HALTED);
    // small budget forces many exits and re-entries; large one runs loops in one go
    for budget in [7, 1_000_000] {
        let j = jit(bin, ram, 0x1000, budget);
        same(&a, &j.m, &format!("{name} (budget {budget})"));
        assert!(j.blocks > 0, "{name}: nothing was translated");
    }
    jit(bin, ram, 0x1000, 1_000_000)
}

#[test]
fn fib_matches_interpreter() {
    program("fib", include_bytes!("../../programs/fib.bin"), 1 << 20);
}

#[test]
fn primes_matches_interpreter() {
    let j = program("primes", include_bytes!("../../programs/primes.bin"), 2 << 20);
    assert_eq!(String::from_utf8_lossy(&j.m.cpu.output).trim(), "Primes below 1,000,000: 78498");
}

#[test]
fn bench_hot_loop_stays_in_wasm() {
    let j = program("bench", include_bytes!("../../programs/bench.bin"), 1 << 20);
    // 200M guest instructions but only a handful of calls into generated code
    assert!(j.calls < 1000, "calls = {}", j.calls);
}

#[test]
fn self_modifying_code_is_retranslated() {
    let j = program("smc", include_bytes!("../../programs/smc.bin"), 1 << 20);
    assert_eq!(String::from_utf8_lossy(&j.m.cpu.output), "1000\n2000\n3000\n");
    assert!(j.m.mem.code_gen >= 3);
}

// ---------------------------------------------------------------- fuzzing

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A random register other than rsp (4) and rbp (5, the data pointer).
fn gp(r: &mut Rng) -> u8 {
    loop {
        let x = r.below(16) as u8;
        if x != 4 && x != 5 {
            return x;
        }
    }
}

fn rex(w: bool, reg: u8, rm: u8) -> u8 {
    0x40 | (w as u8) << 3 | ((reg >> 3) << 2) | (rm >> 3)
}

/// One random instruction the translator supports.
fn random_insn(r: &mut Rng, out: &mut Vec<u8>) {
    let w = r.below(2) == 0;
    let (a, b) = (gp(r), gp(r));
    match r.below(12) {
        0 => {
            // ALU r/m, r  and  r, r/m
            let ops = [0x01, 0x03, 0x09, 0x0b, 0x21, 0x23, 0x29, 0x2b, 0x31, 0x33, 0x39, 0x3b, 0x85];
            out.extend([rex(w, a, b), ops[r.below(ops.len() as u64) as usize], 0xc0 | (a & 7) << 3 | (b & 7)]);
        }
        1 => {
            let sub = [0, 1, 4, 5, 6, 7][r.below(6) as usize];
            out.extend([rex(w, 0, a), 0x83, 0xc0 | sub << 3 | (a & 7), r.next() as u8]);
        }
        2 => {
            let sub = [0, 1, 4, 5, 6, 7][r.below(6) as usize];
            out.extend([rex(w, 0, a), 0x81, 0xc0 | sub << 3 | (a & 7)]);
            out.extend((r.next() as u32).to_le_bytes());
        }
        3 => out.extend([rex(w, 0, a), 0xff, 0xc0 | (r.below(2) as u8) << 3 | (a & 7)]),
        4 => {
            let sub = [0, 1, 4, 5, 7][r.below(5) as usize];
            let n = [1u8, 31, 32, 63, r.next() as u8][r.below(5) as usize];
            out.extend([rex(w, 0, a), 0xc1, 0xc0 | sub << 3 | (a & 7), n]);
        }
        5 => {
            let sub = [0, 1, 4, 5, 7][r.below(5) as usize];
            out.extend([rex(w, 0, a), 0xd1, 0xc0 | sub << 3 | (a & 7)]);
        }
        6 => {
            out.extend([rex(true, 0, a), 0xb8 + (a & 7)]);
            out.extend(r.next().to_le_bytes());
        }
        7 => {
            // lea a, [b + c*scale + disp8]
            let c = gp(r);
            out.extend([rex(w, a, b) | ((c >> 3) << 1), 0x8d, 0x44 | (a & 7) << 3, (r.below(4) as u8) << 6 | (c & 7) << 3 | (b & 7), r.next() as u8]);
        }
        8 => {
            // store / load through rbp (data area)
            let d = (r.below(16) * 8) as u8;
            let op = if r.below(2) == 0 { 0x89 } else { 0x8b };
            out.extend([rex(w, a, 5), op, 0x45 | (a & 7) << 3, d]);
        }
        9 => {
            // ALU with memory operand, including byte compare
            let d = (r.below(16) * 8) as u8;
            if r.below(2) == 0 {
                out.extend([rex(w, a, 5), [0x01, 0x2b, 0x39, 0x31][r.below(4) as usize], 0x45 | (a & 7) << 3, d]);
            } else {
                out.extend([0x80, 0x7d, d, r.next() as u8]);
            }
        }
        10 => {
            // conditional skip over one instruction (ends the block)
            out.extend([0x70 | r.below(16) as u8, 3, rex(w, 0, a), 0xff, 0xc0 | (a & 7)]);
        }
        _ => out.extend([0xc6, 0x45, (r.below(16) * 8) as u8, r.next() as u8]),
    }
}

#[test]
fn random_blocks_match_interpreter() {
    // HORIZON_FUZZ=<cases>:<seed> for longer runs
    let cfg = std::env::var("HORIZON_FUZZ").unwrap_or_default();
    let mut it = cfg.split(':').map(|x| x.parse::<u64>().ok());
    let cases = it.next().flatten().unwrap_or(3000);
    let mut r = Rng(it.next().flatten().unwrap_or(0x2545_f491_4f6c_dd1d) | 1);
    let mut translated = 0;
    for case in 0..cases {
        let mut code = Vec::new();
        // random register values (rbp = data area at 0x8000)
        for reg in 0..16u8 {
            if reg == 4 {
                continue;
            }
            let v = if reg == 5 { 0x8000 } else { r.next() >> (r.below(4) * 16) };
            code.extend([rex(true, 0, reg), 0xb8 + (reg & 7)]);
            code.extend(v.to_le_bytes());
        }
        // random flags: popfq is not supported, so set them with a compare
        code.extend([0x48, 0x39, 0xc0 | (gp(&mut r) & 7) << 3 | (gp(&mut r) & 7)]);
        let body_at = code.len() as u64;
        for _ in 0..(1 + r.below(20)) {
            random_insn(&mut r, &mut code);
        }
        code.push(0xf4);

        let a = interp(&code, 1 << 16, 0);
        let mut j = Jit::new(1 << 16);
        j.m.mem.load(0, &code).unwrap();
        j.m.cpu.reset(0, 1 << 16);
        // interpreter for the setup, then force translation of the body
        j.m.run(body_at.min(17));
        while j.m.cpu.rip < body_at && j.m.last.is_none() {
            j.m.run(1);
        }
        j.threshold = 1;
        j.run(3, u64::MAX);
        translated += j.blocks;
        same(&a, &j.m, &format!("random case {case}: {:02x?}", &code[body_at as usize..]));
        assert_eq!(a.mem.slice(0x8000, 128).unwrap(), j.m.mem.slice(0x8000, 128).unwrap(), "case {case}: memory");
    }
    eprintln!("{cases} random cases, {translated} blocks translated");
    assert!(translated >= cases as usize, "the fuzzer is not reaching the JIT");
}

#[test]
fn faults_hand_back_to_interpreter() {
    // mov rbx, 0x7fffffff_0000 ; inc eax ; mov rcx, [rbx]  -> page fault at the load
    let mut code = vec![0x48, 0xbb];
    code.extend(0x7fff_ffff_0000u64.to_le_bytes());
    code.extend([0xff, 0xc0, 0x48, 0x8b, 0x0b, 0xf4]);
    let a = interp(&code, 1 << 16, 0);
    let mut j = Jit::new(1 << 16);
    j.m.mem.load(0, &code).unwrap();
    j.m.cpu.reset(0, 1 << 16);
    j.hits.insert(0, 5);
    assert_ne!(j.run(100, u64::MAX), RUNNING);
    same(&a, &j.m, "fault");
}

#[test]
fn test_os_matches_interpreter() {
    let disk = include_bytes!("../../os/disk.img").to_vec();
    let mut a = Machine::new(16 << 20);
    a.boot(disk.clone()).unwrap();
    a.run(5_000_000_000);
    assert_eq!(a.status(), HALTED);
    let mut j = Jit::new(16 << 20);
    j.m.boot(disk).unwrap();
    j.run(1_000_000, u64::MAX);
    if a.cpu.output != j.m.cpu.output || a.cpu.icount != j.m.cpu.icount {
        eprintln!("icount {} vs {}", a.cpu.icount, j.m.cpu.icount);
        for (k, (x, y)) in a.irq_log.iter().zip(j.m.irq_log.iter()).enumerate() {
            if x != y {
                eprintln!("irq #{k}: interp {:?} jit {:?}", x, y);
                break;
            }
        }
        let (x, y) = (String::from_utf8_lossy(&a.cpu.output), String::from_utf8_lossy(&j.m.cpu.output));
        for (l1, l2) in x.lines().zip(y.lines()) {
            if l1 != l2 {
                eprintln!("interp: {l1}\njit:    {l2}");
            }
        }
    }
    same(&a, &j.m, "test OS");
    assert_eq!(a.mem.slice(0, 16 << 20).unwrap(), j.m.mem.slice(0, 16 << 20).unwrap(), "test OS: memory");
    assert!(j.blocks > 20, "blocks {}", j.blocks);
    eprintln!("test OS: {} blocks translated, {} block runs, {} instructions", j.blocks, j.calls, j.m.cpu.icount);
}

#[test]
fn windows_programs_match_interpreter() {
    for (name, exe) in [("basics", &include_bytes!("../../win/tests/basics.exe")[..]), ("nbody", &include_bytes!("../../win/tests/nbody.exe")[..])] {
        let mut a = Machine::new(16 << 20);
        a.start_windows(exe, "program.exe").unwrap();
        a.run(5_000_000_000);
        assert_eq!(a.status(), HALTED, "{name}");
        let mut j = Jit::new(16 << 20);
        j.m.start_windows(exe, "program.exe").unwrap();
        j.run(1_000_000, u64::MAX);
        same(&a, &j.m, name);
        assert_eq!(a.cpu.xmm, j.m.cpu.xmm, "{name}: xmm");
        assert_eq!(a.win.as_ref().unwrap().exit_code, j.m.win.as_ref().unwrap().exit_code);
        eprintln!("{name}: {} instructions, {} blocks translated", a.cpu.icount, j.blocks);
    }
}
