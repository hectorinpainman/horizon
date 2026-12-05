//! HORIZON core: a browser-native x86-64 virtual computer.
//!
//! * `cpu`: interpreter, MMU/TLB, privilege levels, interrupts
//! * `jit`: x86-64 to WebAssembly block translator
//! * `devices`: timer, disk, framebuffer, keyboard, clock, power
//! * `gpu`: HorizonGPU command processing and software renderer
//! * `net`: virtual network card and router
//! * `win`, `winfmt`: Windows compatibility (PE loader, hypercalls)
//! * `memory`: guest physical RAM
//!
//! The `extern "C"` functions at the bottom are the WebAssembly interface
//! used by `web/`; they need no bindings generator.

pub mod audio;
pub mod cpu;
pub mod devices;
pub mod font;
pub mod gpu;
pub mod gl;
pub mod glnames;
pub mod gui;
pub mod jit;
pub mod memory;
pub mod net;
pub mod win;
pub mod winfmt;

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
    pub audio_out: Vec<i16>,
    pub cmdline: String,
    /// Files given to the next Windows program (its folder): path -> bytes.
    pub files: std::collections::HashMap<String, Vec<u8>>,
    /// A Windows program, when running in Windows mode.
    pub win: Option<Box<win::WinProcess>>,
    /// JIT dispatch: translated blocks by start address (id is the host's).
    pub blocks: AddrMap<u32>,
    hits: AddrMap<u32>,
    rejected: AddrSet,
    block_gen: u64,
    /// Block to run after `dispatch` returns `RUN_BLOCK`.
    pub block_id: u32,
    /// Visits before a block is translated, and the shortest non-looping
    /// block worth translating (tests lower both).
    pub hot: u32,
    pub min_block: usize,
}

/// A fast hasher for u64 keys (guest addresses). The standard hasher is
/// built to resist hostile inputs and is several times slower; the dispatch
/// loop does a lookup for every basic block.
#[derive(Default, Clone, Copy)]
pub struct AddrHash(u64);
impl std::hash::Hasher for AddrHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(5) ^ *b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (n ^ (n >> 29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}
pub type AddrMap<V> = std::collections::HashMap<u64, V, std::hash::BuildHasherDefault<AddrHash>>;
pub type AddrSet = std::collections::HashSet<u64, std::hash::BuildHasherDefault<AddrHash>>;

/// `dispatch` results beyond the status codes.
pub const RUN_BLOCK: u32 = 100;
pub const TRANSLATE: u32 = 101;
/// Times a block start must be reached before it is translated.
pub const HOT: u32 = 2;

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
        Self::from_parts(Cpu::new(), Memory::new(mem_size))
    }

    /// A machine using an existing CPU and memory (tests place them inside
    /// a WebAssembly memory so generated code can reach them).
    pub fn from_parts(cpu: Cpu, mem: Memory) -> Self {
        Machine { cpu, mem, dev: Devices::default(), last: None, irq_log: Vec::new(),
            audio_out: Vec::new(), files: Default::default(), cmdline: String::new(), win: None, blocks: Default::default(), hits: Default::default(), rejected: Default::default(), block_gen: u64::MAX, block_id: 0, hot: HOT, min_block: jit::MIN_BLOCK }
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

    /// Do work that devices were asked to do by a port write (GPU command
    /// lists, network frames). They access memory through the MMU.
    fn device_ops(&mut self) {
        let (cpu, mem, dev) = (&mut self.cpu, &mut self.mem, &mut self.dev);
        if let Some((va, len)) = dev.gpu_doorbell.take() {
            match read_virt(cpu, mem, va, len as usize) {
                Some(cmd) => {
                    dev.gpu.submit(&cmd, &mut |a, l| read_virt(cpu, mem, a, l));
                }
                None => dev.gpu.error = gpu::ERR_BAD_ADDRESS,
            }
        }
        if let Some((va, len)) = dev.net_tx.take() {
            if (14..=net::MTU as u64 + 14).contains(&len) {
                if let Some(frame) = read_virt(cpu, mem, va, len as usize) {
                    dev.net.handle(&frame);
                }
            }
        }
        if let Some(va) = dev.net_rx.take() {
            if let Some(frame) = dev.net.rx.front() {
                if write_virt(cpu, mem, va, frame) {
                    dev.net.rx.pop_front();
                }
            }
        }
    }

    /// Advance devices and deliver pending interrupts. Returns false if the
    /// CPU is idle and only input can wake it.
    pub fn service(&mut self) -> bool {
        // thread preemption (Windows level 3)
        if let Some(w) = self.win.as_mut() {
            if self.cpu.icount >= w.slice_end && !self.cpu.idle {
                let now = w.now(self.cpu.icount);
                w.wake(now);
                if !w.schedule(&mut self.cpu) {
                    self.cpu.idle = true;
                }
            }
        }
        // fast path: nothing due (checked for every block, so keep it cheap)
        let d = &self.dev;
        if !self.cpu.idle
            && !d.power_off
            && !d.timer_pending
            && !d.key_pending
            && d.gpu_doorbell.is_none()
            && d.net_tx.is_none()
            && d.net_rx.is_none()
            && (d.timer_period == 0 || self.cpu.icount < d.timer_next)
        {
            return true;
        }
        self.device_ops();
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
            if let Some(w) = self.win.as_mut() {
                // a Windows program waiting for a message
                // threads waiting: wake any whose wait is satisfied
                let now = w.now(self.cpu.icount);
                if w.wake(now) && w.schedule(&mut self.cpu) {
                    self.cpu.idle = false;
                    return true;
                }
                if !w.realtime && w.gui.dialog.is_none() {
                    let t = match (w.gui.next_timer(), w.next_deadline()) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    if let Some(t) = t {
                        w.advance_to(self.cpu.icount, t);
                        let now = w.now(self.cpu.icount);
                        if w.wake(now) && w.schedule(&mut self.cpu) {
                            self.cpu.idle = false;
                            return true;
                        }
                    }
                }
                return false;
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

    /// Load a Windows x64 program and point the CPU at it (Windows mode:
    /// no guest kernel; the HORIZON runtime provides the Windows API).
    pub fn start_windows(&mut self, exe: &[u8], cmdline: &str) -> Result<(), String> {
        self.dev = Devices::default();
        self.last = None;
        let files = std::mem::take(&mut self.files);
        let p = win::WinProcess::start(&mut self.cpu, &mut self.mem, exe, cmdline, files)?;
        self.win = Some(Box::new(p));
        Ok(())
    }

    /// Hand an exception to the guest, or stop if it cannot take it.
    pub fn exception(&mut self, e: Exception) {
        if e == Exception::Hypercall {
            if let Some(w) = self.win.as_mut() {
                self.cpu.rip += 2;
                self.cpu.icount += 1;
                let mut out = std::mem::take(&mut self.cpu.output);
                let go_on = w.hypercall(&mut self.cpu, &mut self.mem, &mut out);
                self.cpu.output = out;
                if std::mem::take(&mut w.wait) {
                    self.cpu.idle = true; // wait for a message (see service)
                }
                if std::mem::take(&mut w.resched) && !w.schedule(&mut self.cpu) {
                    self.cpu.idle = true; // every thread blocked (see service)
                }
                if !go_on {
                    self.last = Some(Exception::Halt);
                }
                return;
            }
            self.last = Some(Exception::InvalidOpcode { rip: self.cpu.rip, opcode: 0x0f3f });
            return;
        }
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

    /// JIT dispatch loop, run inside the core so the host is only called
    /// when there is something for it to do. Interprets up to `max`
    /// instructions and returns:
    /// * `RUN_BLOCK`: the CPU is at the start of translated block `block_id`;
    /// * `TRANSLATE`: the block at `rip` is hot: translate it, then call
    ///   `block_set` (or `block_reject` if it cannot be translated);
    /// * otherwise the status (`RUNNING` when `max` was used up).
    pub fn dispatch(&mut self, max: u64) -> u32 {
        let target = self.cpu.icount.saturating_add(max);
        loop {
            if self.code_gen() != self.block_gen {
                self.block_gen = self.code_gen();
                self.blocks.clear();
                self.hits.clear();
                self.rejected.clear();
            }
            if self.last.is_some() {
                return self.status();
            }
            if !self.service() {
                return WAITING;
            }
            if self.last.is_some() || self.cpu.idle {
                continue;
            }
            if self.cpu.icount >= target {
                return RUNNING;
            }
            if !self.cpu.inhibit && self.code_gen() == self.block_gen {
                let rip = self.cpu.rip;
                if let Some(&id) = self.blocks.get(&rip) {
                    self.block_id = id;
                    return RUN_BLOCK;
                }
                if !self.rejected.contains(&rip) {
                    let h = self.hits.entry(rip).or_insert(0);
                    *h += 1;
                    if *h == self.hot {
                        return TRANSLATE;
                    }
                }
            }
            // interpret up to the next branch (or event)
            let n = if self.cpu.inhibit { 1 } else { (target - self.cpu.icount).min(self.until_event()).min(10_000) };
            if let Err(e) = self.cpu.run_block(&mut self.mem, &mut self.dev, n) {
                self.exception(e);
            }
        }
    }

    pub fn block_set(&mut self, rip: u64, id: u32) {
        self.blocks.insert(rip, id);
    }

    pub fn block_reject(&mut self, rip: u64) {
        self.rejected.insert(rip);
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
            Some(Exception::Hypercall) => INVALID_OPCODE,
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

    /// Mouse input for a Windows program (desktop coordinates).
    pub fn mouse(&mut self, x: i32, y: i32, buttons: u32) {
        if let Some(w) = self.win.as_mut() {
            w.gui.mouse_event(x, y, buttons);
            self.cpu.idle = false;
        }
    }

    /// Keyboard input for a Windows program.
    pub fn key_vk(&mut self, vk: u32, down: bool, ch: u32) {
        if let Some(w) = self.win.as_mut() {
            w.gui.key_event(vk, down, ch);
            self.cpu.idle = false;
        }
    }

    /// Translate the block at `rip` (see `jit::translate`), resolving its
    /// code page through the MMU. None if the page is not executable now.
    pub fn translate_block(&mut self, rip: u64, lay: jit::Layout) -> Option<Vec<u8>> {
        let pa = self.cpu.translate(&mut self.mem, rip, cpu::Acc::Exec).ok()?;
        jit::translate(&mut self.mem, rip, pa, lay, self.min_block)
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

/// Read guest memory at a virtual address (current page tables, current
/// privilege). None if any page is not readable.
pub fn read_virt(cpu: &mut Cpu, mem: &mut Memory, va: u64, len: usize) -> Option<Vec<u8>> {
    if len > 16 << 20 {
        return None;
    }
    let mut out = Vec::with_capacity(len);
    let mut a = va;
    while out.len() < len {
        let chunk = (4096 - (a & 0xfff) as usize).min(len - out.len());
        let pa = cpu.translate(mem, a, cpu::Acc::Read).ok()?;
        out.extend_from_slice(mem.slice(pa, chunk).ok()?);
        a = a.wrapping_add(chunk as u64);
    }
    Some(out)
}

/// Write guest memory at a virtual address. False if any page is not
/// writable (nothing is written then).
pub fn write_virt(cpu: &mut Cpu, mem: &mut Memory, va: u64, data: &[u8]) -> bool {
    let mut pas = Vec::new();
    let (mut a, mut done) = (va, 0);
    while done < data.len() {
        let chunk = (4096 - (a & 0xfff) as usize).min(data.len() - done);
        match cpu.translate(mem, a, cpu::Acc::Write) {
            Ok(pa) => pas.push((pa, done, chunk)),
            Err(_) => return false,
        }
        a = a.wrapping_add(chunk as u64);
        done += chunk;
    }
    pas.into_iter().all(|(pa, o, n)| mem.load(pa, &data[o..o + n]).is_ok())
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
    // free the old machine first so its memory can be reused
    unsafe { *MACHINE.0.get() = None };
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

/// JIT dispatch (see `Machine::dispatch`).
#[no_mangle]
pub extern "C" fn hz_dispatch(max: u32) -> u32 {
    m().dispatch(max as u64)
}

#[no_mangle]
pub extern "C" fn hz_block_id() -> u32 {
    m().block_id
}

#[no_mangle]
pub extern "C" fn hz_block_set(rip: u64, id: u32) {
    m().block_set(rip, id)
}

#[no_mangle]
pub extern "C" fn hz_block_reject(rip: u64) {
    m().block_reject(rip)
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
    let mm = m();
    mm.dev.clock_us = us;
    if let Some(w) = mm.win.as_mut() {
        w.host_us = us;
    }
}

/// Framebuffer as a pointer into this module's memory, or 0 if it is off
/// or does not fit in RAM. Pixels are 32-bit BGRA, `hz_fb_w` x `hz_fb_h`.
/// For a Windows program with windows, this is the composed desktop.
#[no_mangle]
pub extern "C" fn hz_fb_ptr() -> *const u8 {
    let mm = m();
    if let Some(w) = mm.win.as_mut() {
        if w.gui.windows.is_empty() {
            return std::ptr::null();
        }
        w.gui.compose();
        return w.gui.desktop.as_ptr() as *const u8;
    }
    let (w, h, a) = (mm.dev.fb_w as u64, mm.dev.fb_h as u64, mm.dev.fb_addr);
    if !mm.dev.fb_on || w == 0 || h == 0 || a.saturating_add(w * h * 4) > mm.mem.size() as u64 {
        return std::ptr::null();
    }
    unsafe { mm.mem.as_mut_ptr().add(a as usize) }
}

#[no_mangle]
pub extern "C" fn hz_fb_w() -> u32 {
    if m().win.is_some() { gui::DESK_W as u32 } else { m().dev.fb_w }
}

#[no_mangle]
pub extern "C" fn hz_fb_h() -> u32 {
    if m().win.is_some() { gui::DESK_H as u32 } else { m().dev.fb_h }
}

/// Mouse for Windows programs: desktop coordinates, buttons (1 left, 2 right).
#[no_mangle]
pub extern "C" fn hz_mouse(x: i32, y: i32, buttons: u32) {
    m().mouse(x, y, buttons);
}

/// The window OpenGL presents to (0: none yet): the page shows its WebGL
/// canvas instead of the desktop while this is set.
#[no_mangle]
pub extern "C" fn hz_gl_window() -> u32 {
    m().win.as_ref().filter(|w| w.gl_frames > 0).and_then(|w| w.gl_window).unwrap_or(0)
}

/// Pointer on the OpenGL canvas, in the window's client coordinates.
#[no_mangle]
pub extern "C" fn hz_mouse_gl(x: i32, y: i32, buttons: u32) {
    let m = m();
    let Some(w) = m.win.as_ref() else { return };
    let Some(h) = w.gl_window else { return };
    let (ox, oy) = w.gui.client_origin_pub(h);
    m.mouse(ox + x, oy + y, buttons);
}

/// Take the mixed audio due so far (44.1 kHz stereo i16) for the page;
/// returns the frame count, data at `hz_audio_ptr`.
#[no_mangle]
pub extern "C" fn hz_audio_take() -> u32 {
    let m = m();
    let icount = m.cpu.icount;
    let Some(w) = m.win.as_mut() else { return 0 };
    let now = w.now(icount);
    w.audio.advance(now);
    let frames: Vec<[i16; 2]> = w.audio.ring.drain(..).collect();
    m.audio_out = frames.iter().flatten().copied().collect();
    frames.len() as u32
}

#[no_mangle]
pub extern "C" fn hz_audio_ptr() -> *const i16 {
    m().audio_out.as_ptr()
}

/// Game controller `i` for Windows programs (XInput layout; sticks as
/// signed 16-bit, triggers 0..255). `connected` 0 unplugs it.
#[no_mangle]
pub extern "C" fn hz_pad(i: u32, connected: u32, buttons: u32, lt: u32, rt: u32, lx: i32, ly: i32, rx: i32, ry: i32) {
    if let Some(w) = m().win.as_mut() {
        if let Some(p) = w.pads.get_mut(i as usize) {
            let n = win::Pad { connected: connected != 0, packet: p.packet, buttons: buttons as u16, lt: lt as u8, rt: rt as u8, lx: lx as i16, ly: ly as i16, rx: rx as i16, ry: ry as i16 };
            let changed = (n.buttons, n.lt, n.rt, n.lx, n.ly, n.rx, n.ry) != (p.buttons, p.lt, p.rt, p.lx, p.ly, p.rx, p.ry);
            *p = win::Pad { packet: p.packet + changed as u32, ..n };
        }
    }
}

/// Key for Windows programs: virtual-key code, 1 = down, character (0 if none).
#[no_mangle]
pub extern "C" fn hz_key_vk(vk: u32, down: u32, ch: u32) {
    m().key_vk(vk, down != 0, ch);
}

/// Use the host clock (hz_set_clock) for Windows timers; message boxes then
/// wait for `hz_dialog_answer`.
#[no_mangle]
pub extern "C" fn hz_win_realtime(on: u32) {
    if let Some(w) = m().win.as_mut() {
        w.realtime = on != 0;
        w.gui.auto_dialogs = on == 0;
    }
}

/// A pending MessageBox as "caption\ntext\ntype", or empty. Pointer; length via hz_win_info_len.
#[no_mangle]
pub extern "C" fn hz_dialog() -> *const u8 {
    let s = m().win.as_ref().and_then(|w| w.gui.dialog.clone()).map_or(String::new(), |(t, c, k)| format!("{c}\n{t}\n{k}"));
    unsafe { *WININFO.0.get() = s.into_bytes() };
    unsafe { (*WININFO.0.get()).as_ptr() }
}

#[no_mangle]
pub extern "C" fn hz_dialog_answer(r: u32) {
    let mm = m();
    if let Some(w) = mm.win.as_mut() {
        w.gui.dialog_answer = Some(r);
        mm.cpu.idle = false;
    }
}

#[no_mangle]
pub extern "C" fn hz_cpl() -> u32 {
    m().cpu.cpl as u32
}

// ---- Milestone 4: GPU and network ----

static SNAP: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));
static SW: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));

/// Serialise the visible GPU state (see `Gpu::snapshot`); returns a pointer
/// to u32 words. Length in words: `hz_gpu_snapshot_len`.
#[no_mangle]
pub extern "C" fn hz_gpu_snapshot() -> *const u8 {
    let words = m().dev.gpu.snapshot();
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    unsafe { *SNAP.0.get() = bytes };
    unsafe { (*SNAP.0.get()).as_ptr() }
}

#[no_mangle]
pub extern "C" fn hz_gpu_snapshot_len() -> u32 {
    unsafe { ((*SNAP.0.get()).len() / 4) as u32 }
}

#[no_mangle]
pub extern "C" fn hz_gpu_frames() -> u64 {
    m().dev.gpu.frames
}

/// Software-render the visible frame; returns a pointer to w*h RGBA bytes.
#[no_mangle]
pub extern "C" fn hz_gpu_render(w: u32, h: u32) -> *const u8 {
    let img = m().dev.gpu.render(w.min(4096), h.min(4096));
    unsafe { *SW.0.get() = img };
    unsafe { (*SW.0.get()).as_ptr() }
}

/// Network counters: 0 frames in, 1 frames out, 2 bad checksums, 3 ARP,
/// 4 ICMP, 5 UDP, 6 TCP, 7 blocked (no browser transport).
#[no_mangle]
pub extern "C" fn hz_net_stat(i: u32) -> u64 {
    let s = m().dev.net.stats;
    [s.frames_in, s.frames_out, s.bad_checksum, s.arp, s.icmp, s.udp, s.tcp, s.blocked].get(i as usize).copied().unwrap_or(0)
}

static NOTE: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));

/// The router's latest note (UTF-8), e.g. why traffic was refused.
#[no_mangle]
pub extern "C" fn hz_net_note() -> *const u8 {
    let s = m().dev.net.log.last().cloned().unwrap_or_default();
    unsafe { *NOTE.0.get() = s.into_bytes() };
    unsafe { (*NOTE.0.get()).as_ptr() }
}

#[no_mangle]
pub extern "C" fn hz_net_note_len() -> u32 {
    unsafe { (*NOTE.0.get()).len() as u32 }
}

// ---- Milestone 5: Windows programs ----

/// DLLs a PE file (in the disk buffer) imports that the runtime does not
/// provide: newline-separated in the note (see hz_note_ptr); returns length.
#[no_mangle]
pub extern "C" fn hz_pe_imports() -> u32 {
    let d = std::mem::take(unsafe { &mut *DISK_BUF.0.get() });
    let list = win::Pe::parse(&d).map(|pe| pe.import_dlls()).unwrap_or_default();
    let s: Vec<String> = list.into_iter().filter(|n| !win::served(n)).collect();
    unsafe { *NOTE.0.get() = s.join("\n").into_bytes() };
    unsafe { (*NOTE.0.get()).len() as u32 }
}

#[no_mangle]
pub extern "C" fn hz_note_ptr() -> *const u8 {
    unsafe { (*NOTE.0.get()).as_ptr() }
}

/// Start the Windows program in the upload buffer (see `hz_disk_alloc`).
/// The command line is the program's name. Returns 0 on success; on failure
/// `hz_win_info` explains.
/// Give the next Windows program a file of its folder: the disk buffer
/// holds the path (relative to the .exe's folder), a 0 byte, then the data.
#[no_mangle]
pub extern "C" fn hz_win_file() {
    let buf = std::mem::take(unsafe { &mut *DISK_BUF.0.get() });
    let k = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let name = String::from_utf8_lossy(&buf[..k]).into_owned();
    m().files.insert(name, buf.get(k + 1..).unwrap_or(&[]).to_vec());
}

/// Command line of the next Windows program (from the disk buffer).
#[no_mangle]
pub extern "C" fn hz_win_cmdline() {
    let buf = std::mem::take(unsafe { &mut *DISK_BUF.0.get() });
    m().cmdline = String::from_utf8_lossy(&buf).into_owned();
}

#[no_mangle]
pub extern "C" fn hz_win_start() -> u32 {
    let exe = std::mem::take(unsafe { &mut *DISK_BUF.0.get() });
    let mm = m();
    let cmdline = std::mem::take(&mut mm.cmdline);
    match mm.start_windows(&exe, if cmdline.is_empty() { "program.exe" } else { &cmdline }) {
        Ok(()) => 0,
        Err(e) => {
            unsafe { *NOTE.0.get() = e.into_bytes() };
            1
        }
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// JSON describing the Windows program: level needed, unsupported imports,
/// exit code, and why it stopped. Read it with `hz_net_note`/`hz_net_note_len`
/// style: returns a pointer, length via `hz_win_info_len`.
#[no_mangle]
pub extern "C" fn hz_win_info() -> *const u8 {
    let mm = m();
    let s = match &mm.win {
        None => {
            let err = unsafe { String::from_utf8_lossy(&*NOTE.0.get()).into_owned() };
            format!("{{\"loaded\":false,\"error\":{}}}", json_str(&err))
        }
        Some(w) => {
            let missing: Vec<String> = w.missing().iter().map(|s| json_str(s)).collect();
            let crash = match (&w.error, mm.last) {
                (Some(e), _) => Some(e.clone()),
                (None, Some(cpu::Exception::Halt)) | (None, None) => None,
                (None, Some(e)) => Some(format!("the program crashed: {e:?} at rip {:#x}", mm.cpu.rip)),
            };
            format!(
                "{{\"loaded\":true,\"provided\":{},\"level\":{},\"imports\":{},\"missing\":[{}],\"exit_code\":{},\"error\":{}}}",
                win::PROVIDED_LEVEL,
                w.needed_level(),
                w.imports.len(),
                missing.join(","),
                w.exit_code.map_or("null".into(), |c| (c as i32).to_string()),
                crash.map_or("null".into(), |e| json_str(&e))
            )
        }
    };
    unsafe { *WININFO.0.get() = s.into_bytes() };
    unsafe { (*WININFO.0.get()).as_ptr() }
}

static WININFO: Buf = Buf(std::cell::UnsafeCell::new(Vec::new()));

#[no_mangle]
pub extern "C" fn hz_win_info_len() -> u32 {
    unsafe { (*WININFO.0.get()).len() as u32 }
}
