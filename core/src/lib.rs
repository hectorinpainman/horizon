//! HORIZON core: a browser-native x86-64 virtual computer.
//!
//! Milestone 1 provides the interpreter and a flat-memory machine. The
//! `extern "C"` functions at the bottom are the WebAssembly interface used
//! by `web/`; they need no bindings generator.

pub mod cpu;
pub mod jit;
pub mod memory;

use cpu::{Cpu, Exception};
use memory::Memory;

pub struct Machine {
    pub cpu: Cpu,
    pub mem: Memory,
    pub last: Option<Exception>,
}

/// Status codes returned to JavaScript.
pub const RUNNING: u32 = 0;
pub const HALTED: u32 = 1;
pub const PAGE_FAULT: u32 = 2;
pub const INVALID_OPCODE: u32 = 3;
pub const DIVIDE_ERROR: u32 = 4;

impl Machine {
    pub fn new(mem_size: usize) -> Self {
        Machine { cpu: Cpu::new(), mem: Memory::new(mem_size), last: None }
    }

    /// Run up to `max` instructions and report why it stopped.
    pub fn run(&mut self, max: u64) -> u32 {
        if self.last.is_some() {
            return self.status();
        }
        if let Err(e) = self.cpu.run(&mut self.mem, max) {
            self.last = Some(e);
        }
        self.status()
    }

    /// Interpreter until a jump/call/return executes (or `max` instructions).
    pub fn run_block(&mut self, max: u64) -> u32 {
        if self.last.is_some() {
            return self.status();
        }
        if let Err(e) = self.cpu.run_block(&mut self.mem, max) {
            self.last = Some(e);
        }
        self.status()
    }

    pub fn status(&self) -> u32 {
        match self.last {
            None => RUNNING,
            Some(Exception::Halt) => HALTED,
            Some(Exception::PageFault(_)) => PAGE_FAULT,
            Some(Exception::InvalidOpcode { .. }) => INVALID_OPCODE,
            Some(Exception::DivideError { .. }) => DIVIDE_ERROR,
        }
    }

    /// Extra detail for the last stop: faulting address or opcode.
    pub fn detail(&self) -> u64 {
        match self.last {
            Some(Exception::PageFault(f)) => f.addr,
            Some(Exception::InvalidOpcode { opcode, .. }) => opcode as u64,
            _ => 0,
        }
    }
}

// ---------------- WebAssembly interface ----------------

struct Global(std::cell::UnsafeCell<Option<Machine>>);
// SAFETY: WebAssembly in the browser runs this module on one thread.
unsafe impl Sync for Global {}
static MACHINE: Global = Global(std::cell::UnsafeCell::new(None));

fn m() -> &'static mut Machine {
    // SAFETY: single-threaded; hz_init is always called first by the loader.
    unsafe { (*MACHINE.0.get()).get_or_insert_with(|| Machine::new(1 << 20)) }
}

/// Create a machine with `mem_size` bytes of RAM. Returns a pointer to guest RAM.
#[no_mangle]
pub extern "C" fn hz_init(mem_size: u32) -> *mut u8 {
    unsafe { *MACHINE.0.get() = Some(Machine::new(mem_size as usize)) };
    m().mem.as_mut_ptr()
}

#[no_mangle]
pub extern "C" fn hz_mem_ptr() -> *mut u8 {
    m().mem.as_mut_ptr()
}

#[no_mangle]
pub extern "C" fn hz_reset(entry: u64, stack: u64) {
    let mm = m();
    mm.cpu.reset(entry, stack);
    mm.last = None;
}

#[no_mangle]
pub extern "C" fn hz_run(max: u32) -> u32 {
    m().run(max as u64)
}

#[no_mangle]
pub extern "C" fn hz_run_block(max: u32) -> u32 {
    m().run_block(max as u64)
}

/// Translate the block at `rip` into a WebAssembly module placed in the JIT
/// buffer (read it at `hz_jit_ptr`). Returns its length, or 0 if the block
/// cannot be translated.
#[no_mangle]
pub extern "C" fn hz_translate(rip: u64) -> u32 {
    let mm = m();
    let lay = jit::Layout {
        cpu: &mm.cpu as *const cpu::Cpu as usize as u32,
        ram: mm.mem.as_mut_ptr() as usize as u32,
        ram_size: mm.mem.size() as u64,
        pages: mm.mem.pages_ptr() as usize as u32,
    };
    match jit::translate(&mut mm.mem, rip, lay) {
        Some(code) => {
            unsafe { *JIT_BUF.0.get() = code };
            jit_buf().len() as u32
        }
        None => 0,
    }
}

struct Buf(std::cell::UnsafeCell<Vec<u8>>);
unsafe impl Sync for Buf {}
static JIT_BUF: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));
fn jit_buf() -> &'static Vec<u8> {
    unsafe { &*JIT_BUF.0.get() }
}

#[no_mangle]
pub extern "C" fn hz_jit_ptr() -> *const u8 {
    jit_buf().as_ptr()
}

/// Changes whenever guest code that was translated is overwritten.
#[no_mangle]
pub extern "C" fn hz_code_gen() -> u64 {
    m().mem.code_gen
}

#[no_mangle]
pub extern "C" fn hz_status() -> u32 {
    m().status()
}

#[no_mangle]
pub extern "C" fn hz_detail() -> u64 {
    m().detail()
}

#[no_mangle]
pub extern "C" fn hz_reg(i: u32) -> u64 {
    m().cpu.regs[(i & 15) as usize]
}

#[no_mangle]
pub extern "C" fn hz_rip() -> u64 {
    m().cpu.rip
}

#[no_mangle]
pub extern "C" fn hz_rflags() -> u64 {
    m().cpu.rflags
}

#[no_mangle]
pub extern "C" fn hz_icount() -> u64 {
    m().cpu.icount
}

#[no_mangle]
pub extern "C" fn hz_out_ptr() -> *const u8 {
    m().cpu.output.as_ptr()
}

#[no_mangle]
pub extern "C" fn hz_out_len() -> u32 {
    m().cpu.output.len() as u32
}

#[no_mangle]
pub extern "C" fn hz_out_clear() {
    m().cpu.output.clear();
}
