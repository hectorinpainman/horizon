//! HORIZON core: a browser-native x86-64 virtual computer.
//!
//! * `cpu`: interpreter, MMU/TLB, privilege levels, interrupts
//! * `jit`: x86-64 to WebAssembly block translator
//! * `devices`: timer, disk, framebuffer, keyboard, clock, power
//! * `memory`: guest physical RAM
//!
//! The `extern "C"` functions at the bottom are the WebAssembly interface
//! used by `web/`; they need no bindings generator.

pub mod cpu;
pub mod devices;
pub mod jit;
pub mod memory;

use cpu::{Cpu, Exception, IF};
use devices::{Devices, IRQ_KEYBOARD, IRQ_TIMER};
use memory::Memory;

pub struct Machine {
    pub cpu: Cpu,
    pub mem: Memory,
    pub dev: Devices,
    pub last: Option<Exception>,
    /// Instruction counts at which interrupts were delivered (debug aid).
    pub irq_log: Vec<(u64, u8)>,
}

/// Status codes returned to JavaScript.
pub const RUNNING: u32 = 0;
pub const HALTED: u32 = 1;
pub const PAGE_FAULT: u32 = 2;
pub const INVALID_OPCODE: u32 = 3;
pub const DIVIDE_ERROR: u32 = 4;
pub const GENERAL_PROTECTION: u32 = 5;
/// Idle (`hlt`) with nothing that could wake it except input.
pub const WAITING: u32 = 6;
pub const TRIPLE_FAULT: u32 = 7;

/// Where the boot loader puts the kernel, and its initial stack.
pub const KERNEL_BASE: u64 = 0x10_0000;

impl Machine {
    pub fn new(mem_size: usize) -> Self {
        Machine { cpu: Cpu::new(), mem: Memory::new(mem_size), dev: Devices::default(), last: None, irq_log: Vec::new() }
    }

    /// Firmware: load the file "kernel" from the disk to 1 MB and start it in
    /// 64-bit mode at CPL 0 with paging off. RDI = RAM size.
    pub fn boot(&mut self, disk: Vec<u8>) -> Result<(), &'static str> {
        let (start, size) = devices::find_file(&disk, "kernel").ok_or("no kernel on disk")?;
        let image = disk.get(start..start + size).ok_or("kernel outside disk")?.to_vec();
        self.mem.load(KERNEL_BASE, &image).map_err(|_| "kernel does not fit in RAM")?;
        self.dev = Devices::default();
        self.dev.disk = disk;
        self.cpu.reset(KERNEL_BASE, KERNEL_BASE);
        self.cpu.regs[7] = self.mem.size() as u64;
        self.last = None;
        Ok(())
    }

    /// Instructions until the next timer event.
    pub fn until_event(&self) -> u64 {
        if self.dev.timer_period == 0 {
            u64::MAX
        } else {
            self.dev.timer_next.saturating_sub(self.cpu.icount).max(1)
        }
    }

    /// Advance devices and deliver pending interrupts. Returns false if the
    /// CPU is idle and only input can wake it.
    pub fn service(&mut self) -> bool {
        loop {
            if self.dev.power_off {
                self.last = Some(Exception::Halt);
                return true;
            }
            let p = self.dev.timer_period;
            if p != 0 && self.cpu.icount >= self.dev.timer_next {
                self.dev.timer_pending = true;
                self.dev.timer_next += p;
                if self.dev.timer_next <= self.cpu.icount {
                    self.dev.timer_next = self.cpu.icount + p;
                }
            }
            let can = self.cpu.rflags & IF != 0 && !self.cpu.inhibit;
            let irq = if self.dev.timer_pending {
                Some(IRQ_TIMER)
            } else if self.dev.key_pending {
                Some(IRQ_KEYBOARD)
            } else {
                None
            };
            if let (true, Some(v)) = (can, irq) {
                if self.cpu.idt.1 == 0 {
                    // no interrupt table yet: drop the event
                    self.dev.timer_pending = false;
                    self.dev.key_pending = false;
                    if self.cpu.idle {
                        self.last = Some(Exception::Halt); // nothing could ever wake it
                        return true;
                    }
                    continue;
                }
                if v == IRQ_TIMER {
                    self.dev.timer_pending = false;
                } else {
                    self.dev.key_pending = false;
                }
                if self.irq_log.len() < 4096 {
                    self.irq_log.push((self.cpu.icount, v));
                }
                if let Err(e) = self.cpu.interrupt(&mut self.mem, v, None) {
                    self.exception(e);
                }
                return true;
            }
            if !self.cpu.idle {
                return true;
            }
            if self.cpu.rflags & IF == 0 {
                self.last = Some(Exception::Halt);
                return true;
            }
            if p == 0 {
                return false; // only input can wake us
            }
            // idle: skip virtual time ahead to the next timer tick
            self.cpu.icount = self.cpu.icount.max(self.dev.timer_next);
        }
    }

    /// Hand an exception to the guest, or stop if it cannot take it.
    pub fn exception(&mut self, e: Exception) {
        let Some((v, code)) = e.vector() else {
            self.last = Some(e);
            return;
        };
        if self.cpu.idt.1 == 0 {
            self.last = Some(e); // no handlers installed: stop and report
            return;
        }
        if self.cpu.interrupt(&mut self.mem, v, code).is_err() && self.cpu.interrupt(&mut self.mem, 8, Some(0)).is_err() {
            self.last = Some(Exception::TripleFault);
        }
    }

    fn run_with(&mut self, max: u64, block: bool) -> u32 {
        let target = self.cpu.icount.saturating_add(max);
        while self.last.is_none() && self.cpu.icount < target {
            if !self.service() {
                return WAITING;
            }
            if self.last.is_some() || self.cpu.idle {
                continue;
            }
            // after sti, run exactly one instruction before interrupts are checked
            let n = if self.cpu.inhibit { 1 } else { (target - self.cpu.icount).min(self.until_event()) };
            let r = if block {
                self.cpu.run_block(&mut self.mem, &mut self.dev, n)
            } else {
                self.cpu.run(&mut self.mem, &mut self.dev, n)
            };
            match r {
                Err(e) => self.exception(e),
                Ok(_) if block && !self.cpu.idle && !self.cpu.inhibit && !self.cpu.recheck => break,
                Ok(_) => {}
            }
        }
        self.status()
    }

    /// Run up to `max` instructions and report the status.
    pub fn run(&mut self, max: u64) -> u32 {
        self.run_with(max, false)
    }

    /// Interpreter until a jump/call/return executes (or `max` instructions).
    pub fn run_block(&mut self, max: u64) -> u32 {
        self.run_with(max, true)
    }

    pub fn status(&self) -> u32 {
        match self.last {
            None if self.cpu.idle && self.dev.timer_period == 0 && !self.dev.key_pending => WAITING,
            None => RUNNING,
            Some(Exception::Halt) => HALTED,
            Some(Exception::Bus(_)) | Some(Exception::PageFault { .. }) => PAGE_FAULT,
            Some(Exception::InvalidOpcode { .. }) => INVALID_OPCODE,
            Some(Exception::DivideError { .. }) => DIVIDE_ERROR,
            Some(Exception::GeneralProtection { .. }) => GENERAL_PROTECTION,
            Some(Exception::TripleFault) => TRIPLE_FAULT,
        }
    }

    /// Extra detail for the last stop: faulting address or opcode.
    pub fn detail(&self) -> u64 {
        match self.last {
            Some(Exception::Bus(f)) => f.addr,
            Some(Exception::PageFault { addr, .. }) => addr,
            Some(Exception::InvalidOpcode { opcode, .. }) => opcode as u64,
            Some(Exception::GeneralProtection { code }) => code as u64,
            _ => 0,
        }
    }

    /// Translate the block at `rip` (see `jit::translate`), resolving its
    /// code page through the MMU. None if the page is not executable now.
    pub fn translate_block(&mut self, rip: u64, lay: jit::Layout) -> Option<Vec<u8>> {
        let pa = self.cpu.translate(&mut self.mem, rip, cpu::Acc::Exec).ok()?;
        jit::translate(&mut self.mem, rip, pa, lay)
    }

    /// Instruction budget for one call into translated code.
    pub fn budget(&self) -> u32 {
        self.until_event().min(i32::MAX as u64) as u32
    }

    /// Bumped when translated code must be discarded: guest code was
    /// overwritten, or the address mapping changed.
    pub fn code_gen(&self) -> u64 {
        self.mem.code_gen + self.cpu.map_gen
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

/// Deliver due interrupts and advance idle time; returns the status.
/// Called before each translated block.
#[no_mangle]
pub extern "C" fn hz_poll() -> u32 {
    let mm = m();
    if mm.last.is_none() && !mm.service() {
        return WAITING;
    }
    mm.status()
}

#[no_mangle]
pub extern "C" fn hz_budget() -> u32 {
    m().budget()
}

/// Can translated code run now? (Not idle, no fault, not in the
/// one-instruction interrupt shadow after `sti`.)
#[no_mangle]
pub extern "C" fn hz_runnable() -> u32 {
    let mm = m();
    (mm.last.is_none() && !mm.cpu.idle && !mm.cpu.inhibit) as u32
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
        pages: mm.mem.pages_ptr() as usize as u32,
        tlb: mm.cpu.tlb.addr() as u32,
    };
    match mm.translate_block(rip, lay) {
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
    m().code_gen()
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

// ---- Milestone 3: disk, boot, devices ----

static DISK_BUF: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));

/// Reserve `len` bytes for a disk image; the host copies the image there,
/// then calls `hz_boot`.
#[no_mangle]
pub extern "C" fn hz_disk_alloc(len: u32) -> *mut u8 {
    let d = unsafe { &mut *DISK_BUF.0.get() };
    *d = vec![0; len as usize];
    d.as_mut_ptr()
}

/// Boot the machine from the disk image in the buffer. Returns 0 on success.
#[no_mangle]
pub extern "C" fn hz_boot() -> u32 {
    let disk = std::mem::take(unsafe { &mut *DISK_BUF.0.get() });
    m().boot(disk).is_err() as u32
}

#[no_mangle]
pub extern "C" fn hz_key(code: u32) {
    m().dev.key(code as u8);
}

/// Host wall-clock time in microseconds (readable by the guest on ports 0x48/0x49).
#[no_mangle]
pub extern "C" fn hz_set_clock(us: u64) {
    m().dev.clock_us = us;
}

/// Framebuffer as a pointer into this module's memory, or 0 if it is off
/// or does not fit in RAM. Pixels are 32-bit BGRA, `hz_fb_w` x `hz_fb_h`.
#[no_mangle]
pub extern "C" fn hz_fb_ptr() -> *const u8 {
    let mm = m();
    let (w, h, a) = (mm.dev.fb_w as u64, mm.dev.fb_h as u64, mm.dev.fb_addr);
    if !mm.dev.fb_on || w == 0 || h == 0 || a.saturating_add(w * h * 4) > mm.mem.size() as u64 {
        return std::ptr::null();
    }
    unsafe { mm.mem.as_mut_ptr().add(a as usize) }
}

#[no_mangle]
pub extern "C" fn hz_fb_w() -> u32 {
    m().dev.fb_w
}

#[no_mangle]
pub extern "C" fn hz_fb_h() -> u32 {
    m().dev.fb_h
}

#[no_mangle]
pub extern "C" fn hz_cpl() -> u32 {
    m().cpu.cpl as u32
}
