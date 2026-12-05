//! Windows compatibility, level 1 (Milestone 5): run Windows x64 console
//! programs.
//!
//! Like Wine, HORIZON does not run Windows itself. It loads the program's PE
//! image into a fresh 64-bit address space and provides the Windows API
//! through the **HORIZON Windows runtime** (`win/runtime/hzrt.c`), a real
//! Windows DLL that runs inside the emulated machine next to the program.
//! The runtime reaches the host through *hypercalls*: the reserved
//! instruction `0F 3F` with the call number in RAX and arguments in RCX, RDX,
//! R8, R9 (result in RAX).
//!
//! Imports the runtime does not provide get a stub that stops the program
//! with the API's name and the compatibility level it would need.
//!
//! Address space (all user pages, CPL 3):
//!   program image  its preferred base (usually 0x1_4000_0000)
//!   runtime DLL    its preferred base, relocated if it overlaps
//!   heap           allocated upward from 0x1000_0000
//!   stack          1 MB below 0x7FF0_0000
//!   TEB / PEB      0x7FFD_0000 / 0x7FFC_0000
//!   start code     0x7FFE_0000 (calls initialisers, then the entry point)

use crate::cpu::{Cpu, CR0_PG, CR0_WP, EFER_NXE};
use crate::memory::Memory;
use std::collections::{BTreeMap, HashMap};

pub const HC_EXIT: u64 = 0;
pub const HC_WRITE: u64 = 1;
pub const HC_FORMAT: u64 = 2;
pub const HC_VALLOC: u64 = 3;
pub const HC_VFREE: u64 = 4;
pub const HC_VQUERY: u64 = 5;
pub const HC_UNIMPL: u64 = 6;
pub const HC_CLOCK: u64 = 7;
pub const HC_SLEEP: u64 = 8;
pub const HC_FOPEN: u64 = 9;
pub const HC_FREAD: u64 = 10;
pub const HC_FCLOSE: u64 = 12;
pub const HC_FSEEK: u64 = 13;
pub const HC_FSIZE: u64 = 14;
pub const HC_CMDLINE: u64 = 15;
pub const HC_MATH: u64 = 16;
pub const HC_STRTOD: u64 = 17;
pub const HC_DEBUG: u64 = 18;
/// Level 2 (windows, messages, GDI): 32..=64, see `gui_call`.
pub const HC_GUI_FIRST: u64 = 32;
pub const HC_GDI: u64 = 64;
/// Level 3 threads and kernel objects: 70..=86.
pub const HC_CREATE_THREAD: u64 = 70;
pub const HC_EXIT_THREAD: u64 = 71;

const TEB: u64 = 0x7FFD_0000;
const PEB: u64 = 0x7FFC_0000;
const STUBS: u64 = 0x7FFE_0000;
const STUB_PAGES: u64 = 16;
const STACK_TOP: u64 = 0x7FF0_0000;
const STACK_SIZE: u64 = 1 << 20;
const HEAP_BASE: u64 = 0x1000_0000;
const ARGS: u64 = 0x7FFB_0000;

/// The runtime DLL, built from win/runtime by win/build.sh.
pub const RUNTIME_DLL: &[u8] = include_bytes!("../../win/runtime/hzrt.dll");

/// The highest compatibility level HORIZON provides.
pub const PROVIDED_LEVEL: u8 = 2;

/// DLLs whose functions the HORIZON runtime provides (levels 1 and 2).
pub fn served(dll: &str) -> bool {
    let d = dll.to_ascii_lowercase();
    matches!(d.as_str(), "kernel32.dll" | "kernelbase.dll" | "ucrtbase.dll" | "msvcrt.dll" | "ntdll.dll" | "user32.dll" | "gdi32.dll")
        || d.starts_with("api-ms-win-crt-")
        || d.starts_with("api-ms-win-core-")
}

/// The compatibility level a DLL belongs to (see README).
pub fn level_of(dll: &str) -> u8 {
    let d = dll.to_ascii_lowercase();
    let d = d.trim_end_matches(".dll");
    match d {
        "user32" | "gdi32" => 2,
        "dinput8" | "dinput" | "xinput1_4" | "xinput1_3" | "xinput9_1_0" | "winmm" | "dsound" => 3,
        _ if served(dll) => 1,
        "comctl32" | "comdlg32" | "shell32" | "advapi32" | "ole32" | "oleaut32" | "shlwapi" | "version" | "imm32" => 2,
        "ddraw" | "ws2_32" | "wsock32" | "d3d8" => 3,
        "d3d9" | "d3dx9_43" | "opengl32" | "glu32" => 4,
        _ => 5,
    }
}

#[derive(Debug, Clone)]
pub struct Import {
    pub dll: String,
    pub name: String,
    pub provided: bool,
    pub level: u8,
}

pub struct WinProcess {
    /// virtual page -> physical page
    pages: BTreeMap<u64, u64>,
    next_frame: u64,
    heap_next: u64,
    /// Regions handed out by VirtualAlloc or the loader: start -> size.
    regions: BTreeMap<u64, u64>,
    pub imports: Vec<Import>,
    /// Name of each unimplemented-import stub, by stub number.
    stub_names: Vec<String>,
    pub image_base: u64,
    pub runtime_base: u64,
    pub exit_code: Option<u32>,
    /// Why the program stopped, if it did not exit normally.
    pub error: Option<String>,
    files: Vec<Option<VFile>>,
    /// Files the program can open (name -> contents). Written files appear here.
    pub vfs: HashMap<String, Vec<u8>>,
    pub exe_path: String,
    /// Current directory (absolute, lower case, '/'), the program's folder
    /// at start: C:/Games/<program>.
    pub cwd: String,
    /// Directories that exist besides those holding files (the "husk"
    /// Windows tree and ones the program made).
    pub dirs: std::collections::BTreeSet<String>,
    stub_used: usize,
    rt_exports: HashMap<String, u64>,
    /// DLLs loaded while running whose DllMain the runtime still has to call.
    pending_inits: Vec<(u64, u64)>,
    /// DLLs of the program itself: exports by lower-case name; DllMains.
    dlls: HashMap<String, HashMap<String, u64>>,
    dll_inits: Vec<(u64, u64)>,
    dll_base: HashMap<String, u64>,
    /// Extra virtual time from Sleep, in nanoseconds.
    sleep_ns: u64,
    /// Level 2: windows and GDI.
    pub gui: crate::gui::Gui,
    /// Use the host's wall clock (set by the page) instead of virtual time.
    pub realtime: bool,
    pub host_us: u64,
    /// Set by the wait hypercall: the CPU should idle until there is work.
    pub wait: bool,
    /// Threads (level 3). `current` is the running one (None: all blocked).
    pub threads: Vec<Thread>,
    pub current: Option<usize>,
    /// Instruction count at which the running thread is preempted.
    pub slice_end: u64,
    /// Set by hypercalls that block or yield: the machine reschedules.
    pub resched: bool,
    objects: BTreeMap<u32, Kobj>,
    next_object: u32,
    pub audio: crate::audio::Audio,
    /// OpenGL: the window it presents to, frames shown, swap interval.
    pub gl: crate::gl::Recorder,
    pub gl_window: Option<u32>,
    pub gl_frames: u64,
    gl_interval: u64,
    gl_last: u64,
    /// Game controllers (XInput layout), set by the page.
    pub pads: [Pad; 4],
    /// TLS template of the program: (start, length, zero fill).
    tls: Option<(u64, u64, u64)>,
}

/// Instructions a thread runs before another ready thread gets a turn.
pub const SLICE: u64 = 100_000;
const THREAD_EXIT_STUB: u64 = STUBS + 0x800;
pub const WAIT_TIMEOUT: u64 = 0x102;
pub const STILL_ACTIVE: u64 = 259;

#[derive(Clone, Copy, Default)]
pub struct Pad {
    pub connected: bool,
    pub packet: u32,
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

#[derive(Clone)]
pub struct Ctx {
    regs: [u64; 16],
    rip: u64,
    rflags: u64,
    xmm: [u128; 16],
    mxcsr: u32,
    fpu: crate::cpu::Fpu,
    gs_base: u64,
    fs_base: u64,
}

impl Ctx {
    fn save(cpu: &Cpu) -> Ctx {
        Ctx { regs: cpu.regs, rip: cpu.rip, rflags: cpu.rflags, xmm: cpu.xmm, mxcsr: cpu.mxcsr, fpu: cpu.fpu.clone(), gs_base: cpu.gs_base, fs_base: cpu.fs_base }
    }
    fn load(&self, cpu: &mut Cpu) {
        cpu.regs = self.regs;
        cpu.rip = self.rip;
        cpu.rflags = self.rflags;
        cpu.xmm = self.xmm;
        cpu.mxcsr = self.mxcsr;
        cpu.fpu = self.fpu.clone();
        cpu.gs_base = self.gs_base;
        cpu.fs_base = self.fs_base;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TState {
    Ready,
    /// waiting: objects (all or any), deadline (ns), or GUI messages
    Blocked { handles: Vec<u32>, all: bool, deadline: Option<u64>, messages: bool },
    Suspended,
    Done(u32),
}

#[derive(Clone)]
pub struct Thread {
    pub id: u32,
    pub handle: u32,
    pub state: TState,
    ctx: Ctx,
}

#[derive(Clone, Debug)]
enum Kobj {
    Event { manual: bool, set: bool },
    Mutex { owner: u32, count: u32 },
    Semaphore { count: i64, max: i64 },
    Thread(usize),
}

/// Guest memory for GDI calls.
struct GuestMem<'a> {
    p: &'a mut WinProcess,
    cpu: &'a Cpu,
    mem: &'a mut Memory,
}

impl crate::gui::Guest for GuestMem<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.p.read(self.mem, va, len)
    }
    fn write(&mut self, va: u64, data: &[u8]) -> bool {
        self.p.write(self.mem, va, data)
    }
    fn alloc(&mut self, len: u64) -> u64 {
        self.p.alloc(self.cpu, self.mem, len).unwrap_or(0)
    }
}

struct VFile {
    name: String,
    data: Vec<u8>,
    pos: usize,
    write: bool,
}

pub struct Pe<'a> {
    d: &'a [u8],
    pub base: u64,
    pub size: u64,
    pub entry: u32,
    headers: u32,
    pe: usize,
    nsec: usize,
    sec: usize,
}

fn u16_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as u64)
}
fn u32_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?) as u64)
}
fn u64_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(o..o + 8)?.try_into().ok()?))
}

impl<'a> Pe<'a> {
    pub fn parse(d: &'a [u8]) -> Result<Pe<'a>, String> {
        let bad = |m: &str| Err(format!("not a 64-bit Windows program: {m}"));
        if d.get(..2) != Some(b"MZ") {
            return bad("no MZ header");
        }
        let pe = u32_at(d, 0x3c).ok_or("truncated")? as usize;
        if d.get(pe..pe + 4) != Some(b"PE\0\0") {
            return bad("no PE header");
        }
        if u16_at(d, pe + 4) != Some(0x8664) {
            return bad("not an x86-64 program (32-bit programs are not supported yet)");
        }
        let opt = pe + 24;
        if u16_at(d, opt) != Some(0x20b) {
            return bad("not PE32+");
        }
        let nsec = u16_at(d, pe + 6).ok_or("truncated")? as usize;
        let sec = opt + u16_at(d, pe + 20).ok_or("truncated")? as usize;
        Ok(Pe {
            d,
            base: u64_at(d, opt + 24).ok_or("truncated")?,
            size: u32_at(d, opt + 56).ok_or("truncated")?,
            entry: u32_at(d, opt + 16).ok_or("truncated")? as u32,
            headers: u32_at(d, opt + 60).ok_or("truncated")? as u32,
            pe,
            nsec,
            sec,
        })
    }

    /// (rva, size) of data directory `i`.
    fn dir(&self, i: usize) -> (u64, u64) {
        let o = self.pe + 24 + 112 + i * 8;
        (u32_at(self.d, o).unwrap_or(0), u32_at(self.d, o + 4).unwrap_or(0))
    }

    /// Names of the DLLs this file imports (normal and delay-loaded),
    /// lower case, read straight from the file.
    pub fn import_dlls(&self) -> Vec<String> {
        let secs = self.sections();
        let off = |rva: u64| secs.iter().find(|s| rva >= s.0 && rva < s.0 + s.1.max(s.3)).map(|s| (rva - s.0 + s.2) as usize);
        let name = |rva: u64| -> Option<String> {
            let o = off(rva)?;
            let end = self.d.get(o..)?.iter().position(|&b| b == 0)?;
            Some(String::from_utf8_lossy(&self.d[o..o + end]).to_ascii_lowercase())
        };
        let mut out = Vec::new();
        for (dir, size, name_at) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
            let (rva, len) = self.dir(dir);
            let Some(mut o) = off(rva).filter(|_| len > 0) else { continue };
            for _ in 0..4096 {
                let Some(n) = u32_at(self.d, o + name_at) else { break };
                if n == 0 {
                    break;
                }
                if let Some(nm) = name(n) {
                    if !out.contains(&nm) {
                        out.push(nm);
                    }
                }
                o += size;
            }
        }
        out
    }

    /// Sections: (rva, virtual size, file offset, file size).
    fn sections(&self) -> Vec<(u64, u64, u64, u64)> {
        (0..self.nsec)
            .filter_map(|i| {
                let o = self.sec + i * 40;
                Some((u32_at(self.d, o + 12)?, u32_at(self.d, o + 8)?, u32_at(self.d, o + 20)?, u32_at(self.d, o + 16)?))
            })
            .collect()
    }
}

impl WinProcess {
    // ------------------------------------------------------------ memory

    fn frame(&mut self, mem: &mut Memory) -> Result<u64, String> {
        let f = self.next_frame;
        if f + 4096 > mem.size() as u64 {
            return Err("out of memory: give the machine more RAM".into());
        }
        self.next_frame += 4096;
        mem.load(f, &[0u8; 4096]).map_err(|_| "out of memory")?;
        Ok(f)
    }

    /// Map [va, va+len) to fresh zeroed pages (existing pages are kept).
    fn map(&mut self, cpu: &Cpu, mem: &mut Memory, va: u64, len: u64) -> Result<(), String> {
        let (start, end) = (va & !0xfff, (va + len + 0xfff) & !0xfff);
        for page in (start..end).step_by(4096) {
            if self.pages.contains_key(&page) {
                continue;
            }
            let pa = self.frame(mem)?;
            // walk/create the 4 levels
            let mut table = cpu.cr3;
            for level in (1..=3).rev() {
                let idx = (page >> (12 + 9 * level)) & 511;
                let e = mem.read(table + idx * 8, 8).map_err(|_| "page table")?;
                table = if e & 1 != 0 {
                    e & 0x000f_ffff_ffff_f000
                } else {
                    let t = self.frame(mem)?;
                    mem.write(table + idx * 8, 8, t | 7).map_err(|_| "page table")?;
                    t
                };
            }
            let idx = (page >> 12) & 511;
            mem.write(table + idx * 8, 8, pa | 7).map_err(|_| "page table")?;
            self.pages.insert(page, pa);
        }
        Ok(())
    }

    /// Host access to guest virtual memory (mapped pages only).
    pub fn read(&self, mem: &Memory, va: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut a = va;
        while out.len() < len {
            let n = (4096 - (a & 0xfff) as usize).min(len - out.len());
            let pa = self.pages.get(&(a & !0xfff))? + (a & 0xfff);
            out.extend_from_slice(mem.slice(pa, n).ok()?);
            a += n as u64;
        }
        Some(out)
    }

    pub fn write(&self, mem: &mut Memory, va: u64, data: &[u8]) -> bool {
        let mut a = va;
        let mut done = 0;
        while done < data.len() {
            let n = (4096 - (a & 0xfff) as usize).min(data.len() - done);
            let Some(pa) = self.pages.get(&(a & !0xfff)) else { return false };
            if mem.load(pa + (a & 0xfff), &data[done..done + n]).is_err() {
                return false;
            }
            a += n as u64;
            done += n;
        }
        true
    }

    fn w64(&self, mem: &mut Memory, va: u64, v: u64) {
        self.write(mem, va, &v.to_le_bytes());
    }

    fn cstr(&self, mem: &Memory, va: u64, max: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut a = va;
        while out.len() < max {
            let chunk = self.read(mem, a, (4096 - (a & 0xfff)) as usize)?;
            if let Some(z) = chunk.iter().position(|&b| b == 0) {
                out.extend_from_slice(&chunk[..z]);
                return Some(out);
            }
            out.extend_from_slice(&chunk);
            a += chunk.len() as u64;
        }
        Some(out)
    }

    fn region_free(&self, va: u64, len: u64) -> bool {
        !self.regions.iter().any(|(&s, &l)| va < s + l && s < va + len)
    }

    // ------------------------------------------------------------ loading

    /// Map a PE image; returns its actual base.
    fn load_image(&mut self, cpu: &Cpu, mem: &mut Memory, pe: &Pe) -> Result<u64, String> {
        let mut base = pe.base;
        if !self.region_free(base, pe.size) {
            base = (self.regions.iter().map(|(s, l)| s + l).max().unwrap_or(0x1_8000_0000) + 0xffff) & !0xffff;
            if pe.dir(5).1 == 0 {
                return Err("image cannot be moved (no relocations) and its address is taken".into());
            }
        }
        self.map(cpu, mem, base, pe.size)?;
        self.regions.insert(base, pe.size);
        let hdr = pe.d.get(..(pe.headers as usize).min(pe.d.len())).ok_or("bad headers")?;
        self.write(mem, base, hdr);
        for (rva, vsize, off, fsize) in pe.sections() {
            let n = fsize.min(vsize.max(fsize)) as usize;
            let data = pe.d.get(off as usize..off as usize + n).ok_or("section outside file")?;
            if rva + data.len() as u64 > pe.size {
                return Err("section outside image".into());
            }
            self.write(mem, base + rva, data);
        }
        // base relocations
        let delta = base.wrapping_sub(pe.base);
        let (rva, size) = pe.dir(5);
        if delta != 0 && size > 0 {
            let rel = self.read(mem, base + rva, size as usize).ok_or("bad relocations")?;
            let mut o = 0usize;
            while o + 8 <= rel.len() {
                let page = u32_at(&rel, o).unwrap();
                let bsize = u32_at(&rel, o + 4).unwrap() as usize;
                if bsize < 8 {
                    break;
                }
                for k in (o + 8..(o + bsize).min(rel.len())).step_by(2) {
                    let e = u16_at(&rel, k).unwrap();
                    let at = base + page + (e & 0xfff);
                    match e >> 12 {
                        10 => {
                            let v = u64::from_le_bytes(self.read(mem, at, 8).ok_or("bad relocation")?.try_into().unwrap());
                            self.w64(mem, at, v.wrapping_add(delta));
                        }
                        3 => {
                            let v = u32::from_le_bytes(self.read(mem, at, 4).ok_or("bad relocation")?.try_into().unwrap());
                            self.write(mem, at, &(v.wrapping_add(delta as u32)).to_le_bytes());
                        }
                        _ => {}
                    }
                }
                o += bsize;
            }
        }
        Ok(base)
    }

    fn exports(&self, mem: &Memory, base: u64, pe: &Pe) -> HashMap<String, u64> {
        let mut out = HashMap::new();
        let (rva, size) = pe.dir(0);
        if size == 0 {
            return out;
        }
        let Some(ed) = self.read(mem, base + rva, 40) else { return out };
        let n = u32_at(&ed, 24).unwrap();
        let (funcs, names, ords) = (u32_at(&ed, 28).unwrap(), u32_at(&ed, 32).unwrap(), u32_at(&ed, 36).unwrap());
        let (ord_base, nfuncs) = (u32_at(&ed, 16).unwrap(), u32_at(&ed, 20).unwrap().min(65536));
        for k in 0..nfuncs {
            if let Some(f) = self.read(mem, base + funcs + k * 4, 4).and_then(|b| u32_at(&b, 0)).filter(|&f| f != 0) {
                out.insert(format!("#{}", ord_base + k), base + f);
            }
        }
        for i in 0..n {
            let r = |a: u64, s: usize| self.read(mem, base + a, s);
            let Some(nm) = r(names + i * 4, 4).and_then(|b| u32_at(&b, 0)) else { continue };
            let Some(ord) = r(ords + i * 2, 2).and_then(|b| u16_at(&b, 0)) else { continue };
            let Some(f) = r(funcs + ord * 4, 4).and_then(|b| u32_at(&b, 0)) else { continue };
            if let Some(name) = self.cstr(mem, base + nm, 256) {
                out.insert(String::from_utf8_lossy(&name).into_owned(), base + f);
            }
        }
        out
    }

    /// Resolve the image's imports against the runtime; unknown ones get stubs.
    fn imports(&mut self, cpu: &Cpu, mem: &mut Memory, base: u64, pe: &Pe, rt: &HashMap<String, u64>, stub_code: &mut Vec<u8>) -> Result<(), String> {
        let (rva, size) = pe.dir(1);
        if size == 0 {
            return Ok(());
        }
        let mut d = base + rva;
        loop {
            let desc = self.read(mem, d, 20).ok_or("bad import table")?;
            let (ilt, name, iat) = (u32_at(&desc, 0).unwrap(), u32_at(&desc, 12).unwrap(), u32_at(&desc, 16).unwrap());
            if name == 0 {
                break;
            }
            let dll = String::from_utf8_lossy(&self.cstr(mem, base + name, 256).ok_or("bad import name")?).into_owned();
            let ok_dll = served(&dll);
            // the program's own DLLs (from its folder) are loaded for real
            let own = if ok_dll { None } else { self.load_dll(cpu, mem, &dll, rt, stub_code)? };
            let mut k = 0;
            loop {
                let lookup = base + if ilt != 0 { ilt } else { iat } + k * 8;
                let e = u64::from_le_bytes(self.read(mem, lookup, 8).ok_or("bad import entry")?.try_into().unwrap());
                if e == 0 {
                    break;
                }
                let fname = if e >> 63 != 0 {
                    format!("#{}", e & 0xffff)
                } else {
                    String::from_utf8_lossy(&self.cstr(mem, base + (e & 0x7fff_ffff) + 2, 256).ok_or("bad import name")?).into_owned()
                };
                // the runtime also answers single functions of other system
                // DLLs it implements (e.g. SHELL32!SHGetFolderPathA)
                let target = if ok_dll { rt.get(&fname).copied() } else { own.as_ref().map_or_else(|| rt.get(&fname).copied(), |e| e.get(&fname).copied()) };
                let addr = match target {
                    Some(a) => a,
                    None => {
                        // stub: mov eax, HC_UNIMPL; mov ecx, n; hypercall
                        let n = self.stub_names.len() as u32;
                        self.stub_names.push(format!("{dll}!{fname}"));
                        let at = STUBS + 0x1000 + stub_code.len() as u64;
                        stub_code.extend([0xb8]);
                        stub_code.extend((HC_UNIMPL as u32).to_le_bytes());
                        stub_code.extend([0xb9]);
                        stub_code.extend(n.to_le_bytes());
                        stub_code.extend([0x0f, 0x3f, 0xc3, 0xcc, 0xcc, 0xcc, 0xcc]);
                        at
                    }
                };
                let level = if own.is_some() { 1 } else { level_of(&dll) };
                self.imports.push(Import { dll: dll.clone(), name: fname, provided: target.is_some(), level });
                self.w64(mem, base + iat + k * 8, addr);
                k += 1;
            }
            d += 20;
        }
        Ok(())
    }

    /// Load a DLL shipped with the program (found in its files), bind its
    /// imports, and queue its DllMain. Returns its exports.
    fn load_dll(&mut self, cpu: &Cpu, mem: &mut Memory, dll: &str, rt: &HashMap<String, u64>, stub_code: &mut Vec<u8>) -> Result<Option<HashMap<String, u64>>, String> {
        let key = dll.to_ascii_lowercase();
        if let Some(e) = self.dlls.get(&key) {
            return Ok(Some(e.clone()));
        }
        let key = key.rsplit(['/', '\\']).next().unwrap_or(&key).to_string();
        let near = format!("{}/{}", self.cwd, key);
        let Some(name) = self.vfs.contains_key(&near).then_some(near).or_else(|| self.vfs.keys().find(|k| k.rsplit('/').next() == Some(key.as_str())).cloned()) else { return Ok(None) };
        let data = self.vfs[&name].clone();
        let pe = Pe::parse(&data).map_err(|e| format!("{dll}: {e}"))?;
        let base = self.load_image(cpu, mem, &pe).map_err(|e| format!("{dll}: {e}"))?;
        self.dlls.insert(key.clone(), HashMap::new()); // guards against import cycles
        self.dll_base.insert(key.clone(), base);
        self.imports(cpu, mem, base, &pe, rt, stub_code)?;
        let ex = self.exports(mem, base, &pe);
        self.dlls.insert(key, ex.clone());
        if pe.entry != 0 {
            self.dll_inits.push((base + pe.entry as u64, base));
        }
        Ok(Some(ex))
    }

    /// The highest level among imports the runtime does not provide yet
    /// (1 if everything is provided).
    pub fn needed_level(&self) -> u8 {
        self.imports.iter().filter(|i| !i.provided).map(|i| i.level.max(1)).max().unwrap_or(1)
    }

    pub fn missing(&self) -> Vec<String> {
        self.imports.iter().filter(|i| !i.provided).map(|i| format!("{}!{} (level {})", i.dll, i.name, i.level)).collect()
    }

    // ------------------------------------------------------------ start

    /// Load `exe` into a fresh address space and point the CPU at it.
    pub fn start(cpu: &mut Cpu, mem: &mut Memory, exe: &[u8], cmdline: &str, files: HashMap<String, Vec<u8>>) -> Result<WinProcess, String> {
        let pe = Pe::parse(exe)?;
        let rtpe = Pe::parse(RUNTIME_DLL).map_err(|e| format!("runtime: {e}"))?;
        let mut p = WinProcess {
            pages: BTreeMap::new(),
            next_frame: 0x10_0000,
            heap_next: HEAP_BASE,
            regions: BTreeMap::new(),
            imports: Vec::new(),
            stub_names: Vec::new(),
            image_base: 0,
            runtime_base: 0,
            exit_code: None,
            error: None,
            files: vec![None, None, None],
            vfs: HashMap::new(),
            cwd: String::new(),
            dirs: Default::default(),
            stub_used: 0,
            rt_exports: HashMap::new(),
            pending_inits: Vec::new(),
            dlls: HashMap::new(),
            dll_inits: Vec::new(),
            dll_base: HashMap::new(),
            exe_path: String::new(),
            sleep_ns: 0,
            gui: crate::gui::Gui::default(),
            realtime: false,
            host_us: 0,
            wait: false,
            threads: Vec::new(),
            current: Some(0),
            slice_end: u64::MAX,
            resched: false,
            objects: BTreeMap::new(),
            next_object: 0x8000,
            tls: None,
            pads: [Pad::default(); 4],
            audio: Default::default(),
            gl: Default::default(),
            gl_window: None,
            gl_frames: 0,
            gl_interval: 1,
            gl_last: 0,
        };
        // file system: the program's folder at C:/Games/<name>, a husk of
        // the usual Windows directories and files around it
        let exe_name = cmdline.split_whitespace().next().unwrap_or("program.exe").trim_matches('"').rsplit(['/', '\\']).next().unwrap_or("program.exe").to_string();
        let stem = exe_name.rsplit_once('.').map_or(exe_name.as_str(), |(a, _)| a).to_string();
        p.cwd = format!("c:/games/{}", stem.to_ascii_lowercase());
        for d in HUSK_DIRS {
            p.mkdirs(d);
        }
        p.mkdirs(&p.cwd.clone());
        for (name, data) in HUSK_FILES {
            p.vfs.insert(name.to_string(), data.as_bytes().to_vec());
        }
        for (k, v) in files {
            let path = p.resolve(&k);
            p.vfs.insert(path, v);
        }
        p.exe_path = format!("{}/{}", p.cwd, exe_name.to_ascii_lowercase());
        cpu.reset(0, 0);
        let pml4 = p.frame(mem)?;
        cpu.cr3 = pml4;
        cpu.cr0 |= CR0_PG | CR0_WP;
        cpu.efer |= EFER_NXE;
        cpu.flush_tlb();

        p.image_base = p.load_image(cpu, mem, &pe)?;
        p.runtime_base = p.load_image(cpu, mem, &rtpe)?;
        let rt = p.exports(mem, p.runtime_base, &rtpe);
        p.map(cpu, mem, STUBS, STUB_PAGES * 4096)?;
        p.regions.insert(STUBS, STUB_PAGES * 4096);
        let mut stubs = Vec::new();
        p.imports(cpu, mem, p.image_base, &pe, &rt, &mut stubs)?;
        if stubs.len() > (STUB_PAGES as usize - 1) * 4096 {
            return Err("too many unsupported imports".into());
        }
        p.write(mem, STUBS + 0x1000, &stubs);
        p.stub_used = stubs.len();
        p.rt_exports = rt.clone();

        // stack, TEB, PEB, command line
        p.map(cpu, mem, STACK_TOP - STACK_SIZE, STACK_SIZE)?;
        p.regions.insert(STACK_TOP - STACK_SIZE, STACK_SIZE);
        p.map(cpu, mem, TEB, 0x2000)?;
        p.map(cpu, mem, PEB, 0x1000)?;
        p.map(cpu, mem, ARGS, 0x10000)?;
        for r in [(TEB, 0x2000), (PEB, 0x1000), (ARGS, 0x10000)] {
            p.regions.insert(r.0, r.1);
        }
        p.w64(mem, TEB + 0x08, STACK_TOP);
        p.w64(mem, TEB + 0x10, STACK_TOP - STACK_SIZE);
        p.w64(mem, TEB + 0x30, TEB);
        p.w64(mem, TEB + 0x40, 4); // process id
        p.w64(mem, TEB + 0x48, 8); // thread id
        p.w64(mem, TEB + 0x60, PEB);
        p.w64(mem, PEB + 0x10, p.image_base);
        let mut cl = cmdline.as_bytes().to_vec();
        cl.truncate(0x7fff);
        cl.push(0);
        p.write(mem, ARGS, &cl);
        cpu.gs_base = TEB;

        // TLS: one block for the single thread
        let mut init_calls: Vec<(u64, bool)> = Vec::new(); // (function, called with DLL arguments)
        let mut handles: HashMap<u64, u64> = p.dll_inits.iter().copied().collect();
        if let Some(main) = rt.get("DllMainCRTStartup") {
            init_calls.push((*main, true));
        }
        for &(f, _) in &p.dll_inits {
            init_calls.push((f, true));
        }
        let (tls_rva, tls_size) = pe.dir(9);
        if tls_size >= 40 {
            let t = p.read(mem, p.image_base + tls_rva, 40).ok_or("bad TLS directory")?;
            let (start, end, index, callbacks, zero) =
                (u64_at(&t, 0).unwrap(), u64_at(&t, 8).unwrap(), u64_at(&t, 16).unwrap(), u64_at(&t, 24).unwrap(), u32_at(&t, 32).unwrap());
            let delta = p.image_base.wrapping_sub(pe.base);
            let (start, end, index, callbacks) = (start.wrapping_add(delta), end.wrapping_add(delta), index.wrapping_add(delta), callbacks.wrapping_add(delta));
            let len = end.saturating_sub(start).min(1 << 20);
            p.tls = Some((start, len, zero));
            let block = p.alloc(cpu, mem, len + zero + 16)?;
            if let Some(tpl) = p.read(mem, start, len as usize) {
                p.write(mem, block, &tpl);
            }
            let array = p.alloc(cpu, mem, 64)?;
            p.w64(mem, array, block);
            p.w64(mem, TEB + 0x58, array);
            p.write(mem, index, &0u32.to_le_bytes());
            if callbacks != 0 {
                for k in 0..64 {
                    let Some(b) = p.read(mem, callbacks + k * 8, 8) else { break };
                    let cb = u64_at(&b, 0).unwrap();
                    if cb == 0 {
                        break;
                    }
                    init_calls.push((cb, true));
                }
            }
        }

        // start code: initialisers (DllMain-style), then the entry point, then exit
        let mut code: Vec<u8> = vec![0x48, 0x83, 0xec, 0x28]; // sub rsp, 40
        for (f, dll_args) in &init_calls {
            let handle = if *f >= p.runtime_base && *f < p.runtime_base + rtpe.size { p.runtime_base } else { handles.remove(f).unwrap_or(p.image_base) };
            if *dll_args {
                code.extend([0x48, 0xb9]);
                code.extend(handle.to_le_bytes()); // mov rcx, handle
                code.extend([0xba, 1, 0, 0, 0]); // mov edx, 1 (process attach)
                code.extend([0x45, 0x31, 0xc0]); // xor r8d, r8d
            }
            code.extend([0x48, 0xb8]);
            code.extend(f.to_le_bytes()); // mov rax, f
            code.extend([0xff, 0xd0]); // call rax
        }
        code.extend([0x48, 0xb8]);
        code.extend((p.image_base + pe.entry as u64).to_le_bytes());
        code.extend([0xff, 0xd0]); // call entry
        code.extend([0x89, 0xc1, 0xb8]); // mov ecx, eax ; mov eax, HC_EXIT
        code.extend((HC_EXIT as u32).to_le_bytes());
        code.extend([0x0f, 0x3f, 0xeb, 0xfe]); // hypercall ; jmp $
        p.write(mem, STUBS, &code);
        // threads return here: mov ecx, eax ; mov eax, HC_EXIT_THREAD ; hypercall
        let mut stub = vec![0x89, 0xc1, 0xb8];
        stub.extend((HC_EXIT_THREAD as u32).to_le_bytes());
        stub.extend([0x0f, 0x3f, 0xeb, 0xfe]);
        p.write(mem, THREAD_EXIT_STUB, &stub);

        cpu.rip = STUBS;
        cpu.regs[4] = STACK_TOP - 8; // as if called: rsp = 8 mod 16
        cpu.cpl = 3;
        cpu.cs = 0x33;
        cpu.ss = 0x2b;
        cpu.rflags = 0x202;
        cpu.flush_tlb();
        let h = p.new_object(Kobj::Thread(0));
        p.threads.push(Thread { id: 8, handle: h, state: TState::Ready, ctx: Ctx::save(cpu) });
        Ok(p)
    }

    /// Reserve and map `size` bytes of heap address space.
    fn alloc(&mut self, cpu: &Cpu, mem: &mut Memory, size: u64) -> Result<u64, String> {
        let size = (size.max(1) + 0xfff) & !0xfff;
        let va = self.heap_next;
        self.map(cpu, mem, va, size)?;
        self.regions.insert(va, size);
        self.heap_next = (va + size + 0xffff) & !0xffff;
        Ok(va)
    }

    // ------------------------------------------------------------ hypercalls

    /// Handle a hypercall. Returns false if the program has finished.
    pub fn hypercall(&mut self, cpu: &mut Cpu, mem: &mut Memory, out: &mut Vec<u8>) -> bool {
        let (n, a, b, c, d) = (cpu.regs[0], cpu.regs[1], cpu.regs[2], cpu.regs[8], cpu.regs[9]);
        let r: u64 = match n {
            HC_EXIT => {
                self.exit_code = Some(a as u32);
                return false;
            }
            HC_WRITE => match self.read(mem, b, (c as usize).min(1 << 24)) {
                Some(data) => {
                    let len = data.len() as u64;
                    match a {
                        1 | 2 => out.extend_from_slice(&data),
                        fd => match self.files.get_mut(fd as usize).and_then(|f| f.as_mut()) {
                            Some(f) if f.write => {
                                let end = f.pos + data.len();
                                if f.data.len() < end {
                                    f.data.resize(end, 0);
                                }
                                f.data[f.pos..end].copy_from_slice(&data);
                                f.pos = end;
                            }
                            _ => return self.ret(cpu, u64::MAX),
                        },
                    }
                    len
                }
                None => u64::MAX,
            },
            HC_FORMAT => {
                let text = crate::winfmt::format(&|va, len| self.read(mem, va, len), c, d);
                if b > 0 {
                    let n = text.len().min(b as usize - 1);
                    let mut t = text[..n].to_vec();
                    t.push(0);
                    self.write(mem, a, &t);
                }
                text.len() as u64
            }
            HC_VALLOC => {
                let size = (b + 0xfff) & !0xfff;
                if a != 0 && self.region_free(a & !0xfff, size) {
                    match self.map(cpu, mem, a & !0xfff, size) {
                        Ok(()) => {
                            self.regions.insert(a & !0xfff, size);
                            a & !0xfff
                        }
                        Err(_) => 0,
                    }
                } else if a != 0 && self.regions.iter().any(|(&s, &l)| a >= s && a + b <= s + l) {
                    a // committing inside an existing reservation
                } else {
                    self.alloc(cpu, mem, size).unwrap_or(0)
                }
            }
            HC_VFREE => 1,
            HC_VQUERY => {
                let page = a & !0xfff;
                let (base, size, state) = match self.regions.range(..=page).next_back() {
                    Some((&s, &l)) if page < s + l => (s, l, 0x1000u64),
                    _ => (page, 4096, 0x10000),
                };
                let mut mbi = Vec::new();
                for v in [page, base] {
                    mbi.extend(v.to_le_bytes());
                }
                mbi.extend(0x40u32.to_le_bytes()); // allocation protect: RWX
                mbi.extend([0; 4]);
                mbi.extend((base + size - page).to_le_bytes());
                mbi.extend((state as u32).to_le_bytes());
                mbi.extend((if state == 0x1000 { 0x40u32 } else { 1 }).to_le_bytes());
                mbi.extend(0x2_0000u32.to_le_bytes()); // MEM_PRIVATE
                mbi.extend([0; 4]);
                if self.write(mem, b, &mbi) { 48 } else { 0 }
            }
            HC_UNIMPL => {
                let name = self.stub_names.get(a as usize).cloned().unwrap_or_default();
                let dll = name.split('!').next().unwrap_or("");
                self.error = Some(format!(
                    "unsupported Windows API: {name} (compatibility level {}; HORIZON provides up to level {PROVIDED_LEVEL})",
                    level_of(dll)
                ));
                self.exit_code = Some(0xC000_0139);
                return false;
            }
            HC_CLOCK => self.now(cpu.icount),
            HC_SLEEP => {
                // block this thread until the time has passed (0 = yield)
                let now = self.now(cpu.icount);
                if a == 0 {
                    self.resched = true;
                } else {
                    self.block(cpu, Vec::new(), false, Some(now + a.min(1 << 40) * 1_000_000), false);
                }
                0
            }
            70..=86 => return self.thread_call(n, [a, b, c, d], cpu, mem),
            93 => self.audio.open(a as u32, b as u16, c as u16) as u64,
            94 => {
                // write(stream, pcm, len, tag)
                let now = self.now(cpu.icount);
                let pcm = self.read(mem, b, c.min(16 << 20) as usize).unwrap_or_default();
                self.audio.write(a as u32, &pcm, d, now) as u64
            }
            95 => {
                // next finished buffer of a stream; blocks the thread until one is
                let now = self.now(cpu.icount);
                match self.audio.done(a as u32, now) {
                    Ok(tag) => tag,
                    Err(ns) => {
                        self.block(cpu, Vec::new(), false, Some(now + ns), false);
                        0
                    }
                }
            }
            96 => {
                let now = self.now(cpu.icount);
                self.audio.control(a as u32, b, c, now)
            }
            90 => {
                // XInputGetState(index, XINPUT_STATE*): 1167 = not connected
                let Some(p) = self.pads.get(a as usize).copied().filter(|p| p.connected) else { return self.ret(cpu, 1167) };
                let mut s = Vec::with_capacity(16);
                s.extend(p.packet.to_le_bytes());
                s.extend(p.buttons.to_le_bytes());
                s.extend([p.lt, p.rt]);
                for v in [p.lx, p.ly, p.rx, p.ry] {
                    s.extend(v.to_le_bytes());
                }
                self.write(mem, b, &s);
                0
            }
            91 => {
                // keyboard as 256 DirectInput (DIK) bytes
                let g = &self.gui;
                let mut k = [0u8; 256];
                for vk in 0..256 {
                    if g.keys[vk] {
                        let d = crate::gui::vk_to_dik(vk as u32);
                        if d != 0 {
                            k[d as usize] = 0x80;
                        }
                    }
                }
                self.write(mem, a, &k);
                0
            }
            92 => {
                // mouse: x, y, buttons as three i32
                let g = &self.gui;
                let mut s = Vec::new();
                for v in [g.mouse.0, g.mouse.1, g.buttons as i32] {
                    s.extend(v.to_le_bytes());
                }
                self.write(mem, a, &s);
                0
            }
            HC_FOPEN => {
                let Some(name) = self.cstr(mem, a, 1024) else { return self.ret(cpu, u64::MAX) };
                let name = self.resolve(&String::from_utf8_lossy(&name));
                let write = b & 1 != 0;
                let data = match (self.vfs.get(&name), write) {
                    (_, true) if b & 2 != 0 => Some(self.vfs.get(&name).cloned().unwrap_or_default()), // append
                    (_, true) => Some(Vec::new()),
                    (Some(d), false) => Some(d.clone()),
                    (None, false) => None,
                };
                match data {
                    Some(data) => {
                        let pos = if b & 2 != 0 { data.len() } else { 0 };
                        self.files.push(Some(VFile { name, data, pos, write }));
                        (self.files.len() - 1) as u64
                    }
                    None => u64::MAX,
                }
            }
            HC_FREAD => match self.files.get_mut(a as usize).and_then(|f| f.as_mut()) {
                Some(f) => {
                    let n = (c as usize).min(f.data.len().saturating_sub(f.pos));
                    let chunk = f.data[f.pos..f.pos + n].to_vec();
                    f.pos += n;
                    self.write(mem, b, &chunk);
                    n as u64
                }
                None if a == 0 => 0, // stdin: end of input
                None => u64::MAX,
            },
            HC_FCLOSE => match self.files.get_mut(a as usize).and_then(|f| f.take()) {
                Some(f) => {
                    if f.write {
                        self.vfs.insert(f.name, f.data);
                    }
                    0
                }
                None => u64::MAX,
            },
            HC_FSEEK => match self.files.get_mut(a as usize).and_then(|f| f.as_mut()) {
                Some(f) => {
                    let base = match c {
                        0 => 0i64,
                        1 => f.pos as i64,
                        _ => f.data.len() as i64,
                    };
                    let p = base + b as i64;
                    if p < 0 {
                        u64::MAX
                    } else {
                        f.pos = p as usize;
                        p as u64
                    }
                }
                None => u64::MAX,
            },
            HC_FSIZE => self.files.get(a as usize).and_then(|f| f.as_ref()).map_or(u64::MAX, |f| f.data.len() as u64),
            HC_CMDLINE => ARGS,
            100..=110 => return self.fs_call(n, [a, b, c, d], cpu, mem),
            120 => {
                // an OpenGL call: copy the memory it uses, run it, copy results back
                let Some(raw) = self.read(mem, a, 208) else { return self.ret(cpu, 0) };
                let w = |i: usize| u64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap());
                let (id, n) = (w(0) & 0xffff_ffff, w(0) >> 32);
                let tail = u64::from_le_bytes(raw[200..208].try_into().unwrap());
                let (dir, nb) = (tail & 0xffff_ffff, (tail >> 32).min(4) as usize);
                let mut blobs: Vec<Vec<u8>> = Vec::new();
                let mut pk = [0u64; crate::gl::PACKET_WORDS];
                pk[0] = id;
                pk[1] = n.min(16);
                for i in 0..16 {
                    pk[2 + i] = w(1 + i);
                }
                for k in 0..nb {
                    let (ptr, len) = (w(17 + k), w(21 + k).min(256 << 20));
                    let data = if ptr == 0 || len == 0 {
                        Vec::new()
                    } else if dir >> k & 1 == 0 {
                        self.read(mem, ptr, len as usize).unwrap_or_else(|| vec![0; len as usize])
                    } else {
                        vec![0; len as usize]
                    };
                    blobs.push(data);
                }
                for (k, b) in blobs.iter().enumerate() {
                    pk[18 + k] = if b.is_empty() { 0 } else { b.as_ptr() as u64 };
                    pk[22 + k] = b.len() as u64;
                }
                pk[26] = dir;
                pk[27] = nb as u64;
                let r = crate::gl::call(&pk, &mut self.gl);
                for k in 0..nb {
                    if dir >> k & 1 != 0 && !blobs[k].is_empty() {
                        self.write(mem, w(17 + k), &blobs[k]);
                    }
                }
                r
            }
            121 => {
                // SwapBuffers(hdc): present, then say how long to wait (ns)
                let now = self.now(cpu.icount);
                let hwnd = self.gui.dc_window(a as u32).or(self.gl_window);
                let (cw, ch) = hwnd.and_then(|h| self.gui.client_size_of(h)).unwrap_or((0, 0));
                let mut pk = [0u64; crate::gl::PACKET_WORDS];
                pk[0] = crate::gl::OP_PRESENT;
                pk[1] = 2;
                pk[2] = cw as u64;
                pk[3] = ch as u64;
                crate::gl::call(&pk, &mut self.gl);
                self.gl_frames += 1;
                if self.gl_interval == 0 {
                    0
                } else {
                    let frame = 16_666_667 * self.gl_interval;
                    let next = self.gl_last.saturating_add(frame).max(now);
                    self.gl_last = next;
                    next - now
                }
            }
            122 => {
                // wglMakeCurrent(hdc): the window GL draws into
                self.gl_window = self.gui.dc_window(a as u32);
                let (cw, ch) = self.gl_window.and_then(|h| self.gui.client_size_of(h)).unwrap_or((0, 0));
                let mut pk = [0u64; crate::gl::PACKET_WORDS];
                pk[0] = crate::gl::OP_ATTACH;
                pk[1] = 2;
                pk[2] = cw as u64;
                pk[3] = ch as u64;
                crate::gl::call(&pk, &mut self.gl);
                1
            }
            123 => {
                self.gl_interval = a.min(4);
                1
            }
            HC_MATH => {
                let (x, y) = (f64::from_bits(b), f64::from_bits(c));
                let v = match a {
                    0 => x.sin(),
                    1 => x.cos(),
                    2 => x.tan(),
                    3 => x.asin(),
                    4 => x.acos(),
                    5 => x.atan(),
                    6 => x.atan2(y),
                    7 => x.exp(),
                    8 => x.ln(),
                    9 => x.log10(),
                    10 => x.powf(y),
                    11 => x.sqrt(),
                    12 => x.sinh(),
                    13 => x.cosh(),
                    14 => x.tanh(),
                    15 => x % y,
                    16 => x.floor(),
                    17 => x.ceil(),
                    18 => x.round(),
                    19 => x.trunc(),
                    20 => x.hypot(y),
                    21 => x.log2(),
                    22 => x.exp2(),
                    23 => x.cbrt(),
                    _ => f64::NAN,
                };
                v.to_bits()
            }
            HC_STRTOD => {
                let s = self.cstr(mem, a, 512).unwrap_or_default();
                let (v, used) = crate::winfmt::strtod(&s);
                if b != 0 {
                    self.w64(mem, b, a + used as u64);
                }
                v.to_bits()
            }
            HC_DEBUG => {
                if let Some(s) = self.cstr(mem, a, 4096) {
                    out.extend_from_slice(b"[runtime] ");
                    out.extend_from_slice(&s);
                    out.push(b'\n');
                }
                0
            }
            HC_GUI_FIRST..=HC_GDI => {
                let mut gui = std::mem::take(&mut self.gui);
                let r = self.gui_call(&mut gui, n, [a, b, c, d], cpu, mem, out);
                self.gui = gui;
                r
            }
            _ => u64::MAX,
        };
        self.ret(cpu, r)
    }

    /// A Windows path as an absolute key: "c:/dir/file", lower case.
    pub fn resolve(&self, p: &str) -> String {
        let p = p.replace('\\', "/");
        let abs = if p.len() >= 2 && p.as_bytes()[1] == b':' {
            p.clone()
        } else if p.starts_with('/') {
            format!("c:{p}")
        } else {
            format!("{}/{p}", self.cwd)
        };
        let (drive, rest) = abs.split_at(2);
        format!("{}/{}", drive.to_ascii_lowercase(), norm_path(rest)).trim_end_matches('/').to_string()
    }

    fn mkdirs(&mut self, d: &str) {
        let mut cur = String::new();
        for seg in d.split('/') {
            if !cur.is_empty() {
                cur.push('/');
            }
            cur.push_str(seg);
            self.dirs.insert(cur.clone());
        }
    }

    fn is_dir(&self, p: &str) -> bool {
        p.len() <= 2 || self.dirs.contains(p) || {
            let pre = format!("{p}/");
            self.vfs.keys().any(|k| k.starts_with(&pre))
        }
    }

    /// Children of a directory: (name, is directory, size).
    fn list(&self, dir: &str) -> Vec<(String, bool, u64)> {
        let pre = format!("{dir}/");
        let mut out: BTreeMap<String, (bool, u64)> = BTreeMap::new();
        for (k, v) in &self.vfs {
            if let Some(rest) = k.strip_prefix(&pre) {
                match rest.split_once('/') {
                    Some((d, _)) => out.insert(d.to_string(), (true, 0)),
                    None => out.insert(rest.to_string(), (false, v.len() as u64)),
                };
            }
        }
        for d in &self.dirs {
            if let Some(rest) = d.strip_prefix(&pre) {
                out.insert(rest.split('/').next().unwrap().to_string(), (true, 0));
            }
        }
        out.into_iter().map(|(n, (d, s))| (n, d, s)).collect()
    }

    fn path_arg(&self, mem: &Memory, a: u64) -> Option<String> {
        self.cstr(mem, a, 1024).map(|b| self.resolve(&String::from_utf8_lossy(&b)))
    }

    /// File system and module calls (100..=110).
    fn fs_call(&mut self, n: u64, a: [u64; 4], cpu: &mut Cpu, mem: &mut Memory) -> bool {
        let win = |p: &str| {
            let mut w = p.replace('/', "\\");
            if let Some(r) = w.get_mut(0..1) {
                r.make_ascii_uppercase();
            }
            w
        };
        let put = |me: &mut Self, mem: &mut Memory, buf: u64, size: u64, s: &str| -> u64 {
            let mut b = s.as_bytes().to_vec();
            if (b.len() as u64) < size {
                b.push(0);
                me.write(mem, buf, &b);
                s.len() as u64
            } else {
                s.len() as u64 + 1 // needed size
            }
        };
        let r: u64 = match n {
            100 => match self.path_arg(mem, a[0]) {
                // attributes: 0x10 directory, 0x80 normal, u32::MAX missing
                Some(p) if self.vfs.contains_key(&p) => 0x80,
                Some(p) if self.is_dir(&p) => 0x10,
                _ => u32::MAX as u64,
            },
            101 => match self.path_arg(mem, a[0]) {
                Some(p) if !self.is_dir(&p) && !self.vfs.contains_key(&p) => {
                    self.mkdirs(&p);
                    1
                }
                _ => 0,
            },
            102 => match self.path_arg(mem, a[0]) {
                // delete a file (a[1] = 0) or an empty directory (1)
                Some(p) if a[1] == 0 => self.vfs.remove(&p).is_some() as u64,
                Some(p) if self.list(&p).is_empty() => self.dirs.remove(&p) as u64,
                _ => 0,
            },
            103 => {
                // find(pattern, index, out): out = attr u32, size u64, name[260]
                let Some(p) = self.path_arg(mem, a[0]) else { return self.ret(cpu, 0) };
                let (dir, pat) = p.rsplit_once('/').unwrap_or(("c:", &p));
                let hits: Vec<_> = self.list(dir).into_iter().filter(|(nm, ..)| wild(pat, nm)).collect();
                match hits.get(a[1] as usize) {
                    Some((nm, d, size)) => {
                        let mut o = (if *d { 0x10u32 } else { 0x80 }).to_le_bytes().to_vec();
                        o.extend(size.to_le_bytes());
                        let mut nb = nm.as_bytes().to_vec();
                        nb.truncate(259);
                        nb.push(0);
                        o.extend(nb);
                        self.write(mem, a[2], &o);
                        1
                    }
                    None => 0,
                }
            }
            104 => {
                let c = win(&self.cwd);
                put(self, mem, a[0], a[1], &c)
            }
            105 => match self.path_arg(mem, a[0]) {
                Some(p) if self.is_dir(&p) => {
                    self.cwd = p;
                    1
                }
                _ => 0,
            },
            106 => {
                let c = win(&self.exe_path);
                put(self, mem, a[0], a[1], &c)
            }
            107 => {
                // LoadLibrary of one of the program's DLLs (a[1] = 1: only if
                // already loaded) -> base or 0
                let Some(name) = self.cstr(mem, a[0], 512) else { return self.ret(cpu, 0) };
                let name = String::from_utf8_lossy(&name).to_ascii_lowercase();
                let mut key = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
                if !key.contains('.') {
                    key.push_str(".dll");
                }
                if a[1] != 0 && !self.dlls.contains_key(&key) {
                    0
                } else {
                    let before = self.dll_inits.len();
                    let rt = std::mem::take(&mut self.rt_exports);
                    let mut stubs = Vec::new();
                    let r = self.load_dll(cpu, mem, &key, &rt, &mut stubs);
                    self.rt_exports = rt;
                    if self.stub_used + stubs.len() <= (STUB_PAGES as usize - 1) * 4096 {
                        self.write(mem, STUBS + 0x1000 + self.stub_used as u64, &stubs);
                        self.stub_used += stubs.len();
                    }
                    let new: Vec<_> = self.dll_inits.drain(before..).collect();
                    self.pending_inits.extend(new);
                    match r {
                        Ok(Some(_)) => self.dll_base.get(&key).copied().unwrap_or(0),
                        _ => 0,
                    }
                }
            }
            108 => {
                // GetProcAddress(base, name or ordinal)
                let Some(ex) = self.dll_base.iter().find(|(_, b)| **b == a[0]).and_then(|(k, _)| self.dlls.get(k)) else { return self.ret(cpu, 0) };
                let name = if a[1] < 0x10000 { format!("#{}", a[1]) } else { self.cstr(mem, a[1], 256).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default() };
                ex.get(&name).copied().unwrap_or(0)
            }
            109 => {
                // next DllMain to call: entry, base written to a[0]
                match self.pending_inits.first().copied() {
                    Some((e, b)) => {
                        self.pending_inits.remove(0);
                        self.w64(mem, a[0], b);
                        e
                    }
                    None => 0,
                }
            }
            110 => {
                // memory: 0 total, 1 free (physical, from the chosen specs)
                let total = mem.size() as u64;
                if a[0] == 0 { total } else { total.saturating_sub(self.next_frame) }
            }
            _ => u64::MAX,
        };
        self.ret(cpu, r)
    }

    fn new_object(&mut self, o: Kobj) -> u32 {
        self.next_object += 4;
        self.objects.insert(self.next_object, o);
        self.next_object
    }

    fn tid(&self) -> u32 {
        self.current.map_or(0, |i| self.threads[i].id)
    }

    /// Block the running thread; the machine will reschedule.
    fn block(&mut self, cpu: &mut Cpu, handles: Vec<u32>, all: bool, deadline: Option<u64>, messages: bool) {
        if let Some(i) = self.current {
            self.threads[i].state = TState::Blocked { handles, all, deadline, messages };
            let _ = cpu;
        }
        self.resched = true;
    }

    /// Is `h` signalled for thread `tid`? (No side effects.)
    fn signalled(&self, h: u32, tid: u32) -> Option<bool> {
        Some(match self.objects.get(&h)? {
            Kobj::Event { set, .. } => *set,
            Kobj::Mutex { owner, .. } => *owner == 0 || *owner == tid,
            Kobj::Semaphore { count, .. } => *count > 0,
            Kobj::Thread(i) => matches!(self.threads[*i].state, TState::Done(_)),
        })
    }

    fn acquire(&mut self, h: u32, tid: u32) {
        match self.objects.get_mut(&h) {
            Some(Kobj::Event { manual: false, set }) => *set = false,
            Some(Kobj::Mutex { owner, count }) => {
                *owner = tid;
                *count += 1;
            }
            Some(Kobj::Semaphore { count, .. }) => *count -= 1,
            _ => {}
        }
    }

    /// Try to satisfy a wait now: Some(result) with side effects applied.
    fn try_wait(&mut self, handles: &[u32], all: bool, tid: u32) -> Option<u64> {
        let sig: Vec<Option<bool>> = handles.iter().map(|&h| self.signalled(h, tid)).collect();
        if sig.iter().any(|s| s.is_none()) {
            return Some(u32::MAX as u64); // WAIT_FAILED: bad handle
        }
        if all {
            if !handles.is_empty() && sig.iter().all(|s| *s == Some(true)) {
                for &h in handles {
                    self.acquire(h, tid);
                }
                return Some(0);
            }
            None
        } else {
            let k = sig.iter().position(|s| *s == Some(true))?;
            self.acquire(handles[k], tid);
            Some(k as u64)
        }
    }

    /// Re-check blocked threads; returns true if any became ready.
    pub fn wake(&mut self, now: u64) -> bool {
        let mut woke = false;
        for i in 0..self.threads.len() {
            let TState::Blocked { handles, all, deadline, messages } = self.threads[i].state.clone() else { continue };
            let tid = self.threads[i].id;
            let result = if messages {
                (self.gui.has_work(now) || self.gui.dialog_answer.is_some()).then_some(0)
            } else if !handles.is_empty() {
                self.try_wait(&handles, all, tid)
            } else {
                None
            };
            let result = result.or_else(|| deadline.filter(|&d| d <= now).map(|_| if handles.is_empty() { 0 } else { WAIT_TIMEOUT }));
            if let Some(r) = result {
                self.threads[i].ctx.regs[0] = r;
                self.threads[i].state = TState::Ready;
                woke = true;
            }
        }
        woke
    }

    /// Earliest deadline of a blocked thread.
    pub fn next_deadline(&self) -> Option<u64> {
        self.threads.iter().filter_map(|t| match &t.state {
            TState::Blocked { deadline, .. } => *deadline,
            _ => None,
        }).min()
    }

    /// Save the running thread and switch to the next ready one (round
    /// robin). Returns false if no thread can run (the CPU should idle).
    pub fn schedule(&mut self, cpu: &mut Cpu) -> bool {
        let n = self.threads.len();
        if let Some(i) = self.current {
            // the running thread's registers live in the CPU
            self.threads[i].ctx = Ctx::save(cpu);
        }
        let start = self.current.map_or(0, |i| i + 1);
        let pick = (0..n).map(|k| (start + k) % n).find(|&k| self.threads[k].state == TState::Ready);
        self.current = pick;
        match pick {
            Some(k) => {
                self.threads[k].ctx.clone().load(cpu);
                let ready = self.threads.iter().filter(|t| t.state == TState::Ready).count();
                self.slice_end = if ready > 1 { cpu.icount + SLICE } else { u64::MAX };
                true
            }
            None => {
                self.slice_end = u64::MAX;
                false
            }
        }
    }

    fn thread_call(&mut self, n: u64, a: [u64; 4], cpu: &mut Cpu, mem: &mut Memory) -> bool {
        let tid = self.tid();
        let now = self.now(cpu.icount);
        let r: u64 = match n {
            70 => {
                // create(start, param, flags, stack size) -> handle | id << 32
                let size = a[3].clamp(64 << 10, 16 << 20);
                let Ok(stack) = self.alloc(cpu, mem, size) else { return self.ret(cpu, 0) };
                let Ok(teb) = self.alloc(cpu, mem, 0x2000) else { return self.ret(cpu, 0) };
                let id = 8 + 4 * self.threads.len() as u32;
                let top = stack + size;
                for (o, v) in [(0x08, top), (0x10, stack), (0x30, teb), (0x40, 4), (0x48, id as u64), (0x60, PEB)] {
                    self.w64(mem, teb + o, v);
                }
                if let Some((start, len, zero)) = self.tls {
                    if let (Ok(block), Ok(array)) = (self.alloc(cpu, mem, len + zero + 16), self.alloc(cpu, mem, 64)) {
                        if let Some(tpl) = self.read(mem, start, len as usize) {
                            self.write(mem, block, &tpl);
                        }
                        self.w64(mem, array, block);
                        self.w64(mem, teb + 0x58, array);
                    }
                }
                let rsp = top - 16 - 8;
                self.w64(mem, rsp, THREAD_EXIT_STUB);
                let mut ctx = Ctx::save(cpu);
                ctx.regs = [0; 16];
                ctx.regs[1] = a[1];
                ctx.regs[4] = rsp;
                ctx.rip = a[0];
                ctx.rflags = 0x202;
                ctx.xmm = [0; 16];
                ctx.mxcsr = 0x1f80;
                ctx.fpu = crate::cpu::Fpu::default();
                ctx.gs_base = teb;
                let idx = self.threads.len();
                let h = self.new_object(Kobj::Thread(idx));
                let state = if a[2] & 4 != 0 { TState::Suspended } else { TState::Ready };
                self.threads.push(Thread { id, handle: h, state, ctx });
                self.resched_if_multi();
                h as u64 | (id as u64) << 32
            }
            71 => {
                if let Some(i) = self.current {
                    self.threads[i].state = TState::Done(a[0] as u32);
                }
                self.wake(now);
                self.resched = true;
                0
            }
            72 => {
                // wait(handles*, n, all, timeout ms) -> index / WAIT_TIMEOUT
                let k = (a[1] as usize).min(64);
                let Some(raw) = self.read(mem, a[0], k * 8) else { return self.ret(cpu, u32::MAX as u64) };
                let hs: Vec<u32> = raw.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()) as u32).collect();
                match self.try_wait(&hs, a[2] != 0, tid) {
                    Some(r) => r,
                    None if a[3] == 0 => WAIT_TIMEOUT,
                    None => {
                        let deadline = (a[3] != u32::MAX as u64).then(|| now + a[3] * 1_000_000);
                        self.block(cpu, hs, a[2] != 0, deadline, false);
                        0 // replaced when the thread wakes
                    }
                }
            }
            73 => self.new_object(Kobj::Event { manual: a[0] != 0, set: a[1] != 0 }) as u64,
            74 | 75 => match self.objects.get_mut(&(a[0] as u32)) {
                Some(Kobj::Event { set, .. }) => {
                    *set = n == 74;
                    if n == 74 {
                        self.wake(now);
                        self.resched_if_multi();
                    }
                    1
                }
                _ => 0,
            },
            76 => self.new_object(Kobj::Mutex { owner: if a[0] != 0 { tid } else { 0 }, count: (a[0] != 0) as u32 }) as u64,
            77 => match self.objects.get_mut(&(a[0] as u32)) {
                Some(Kobj::Mutex { owner, count }) if *owner == tid && *count > 0 => {
                    *count -= 1;
                    if *count == 0 {
                        *owner = 0;
                        self.wake(now);
                        self.resched_if_multi();
                    }
                    1
                }
                _ => 0,
            },
            78 => self.new_object(Kobj::Semaphore { count: a[0] as i64, max: (a[1] as i64).max(1) }) as u64,
            79 => match self.objects.get_mut(&(a[0] as u32)) {
                Some(Kobj::Semaphore { count, max }) if *count + (a[1] as i64) <= *max => {
                    let prev = *count;
                    *count += a[1] as i64;
                    if a[2] != 0 {
                        self.write(mem, a[2], &(prev as i32).to_le_bytes());
                    }
                    self.wake(now);
                    self.resched_if_multi();
                    1
                }
                _ => 0,
            },
            80 => self.objects.contains_key(&(a[0] as u32)) as u64, // handles stay valid (no reuse)
            81 => {
                self.resched = true;
                0
            }
            83 => tid as u64,
            84 | 85 => match self.objects.get(&(a[0] as u32)) {
                Some(Kobj::Thread(i)) => {
                    let i = *i;
                    let was = self.threads[i].state == TState::Suspended;
                    if n == 84 && was {
                        self.threads[i].state = TState::Ready;
                        self.resched_if_multi();
                    } else if n == 85 && self.threads[i].state == TState::Ready && Some(i) != self.current {
                        self.threads[i].state = TState::Suspended;
                    }
                    was as u64
                }
                _ => u32::MAX as u64,
            },
            86 => match self.objects.get(&(a[0] as u32)) {
                Some(Kobj::Thread(i)) => match self.threads[*i].state {
                    TState::Done(c) => c as u64,
                    _ => STILL_ACTIVE,
                },
                _ => u32::MAX as u64,
            },
            _ => u64::MAX,
        };
        self.ret(cpu, r)
    }

    /// After a thread became ready: make sure preemption is on.
    fn resched_if_multi(&mut self) {
        if self.threads.iter().filter(|t| t.state == TState::Ready).count() > 1 && self.slice_end == u64::MAX {
            self.slice_end = 0; // switch at the next check
        }
    }

    /// Current time in nanoseconds: virtual (instructions plus Sleep) or
    /// the host's wall clock.
    pub fn now(&self, icount: u64) -> u64 {
        if self.realtime { self.host_us * 1000 } else { icount + self.sleep_ns }
    }

    /// Idle until `t` (virtual time only).
    pub fn advance_to(&mut self, icount: u64, t: u64) {
        let now = self.now(icount);
        if t > now && !self.realtime {
            self.sleep_ns += t - now;
        }
    }

    fn gui_call(&mut self, g: &mut crate::gui::Gui, n: u64, a: [u64; 4], cpu: &mut Cpu, mem: &mut Memory, out: &mut Vec<u8>) -> u64 {
        use crate::gui::*;
        let s = |p: &WinProcess, mem: &Memory, va: u64| String::from_utf8_lossy(&p.cstr(mem, va, 4096).unwrap_or_default()).into_owned();
        let h = a[0] as u32;
        let i32s = |v: u64| (v as u32 as i32, (v >> 32) as u32 as i32);
        match n {
            32 => {
                // create(params): exstyle, style, x, y, w, h, parent, id, class, title
                let Some(raw) = self.read(mem, a[0], 80) else { return 0 };
                let q = |k: usize| u64::from_le_bytes(raw[k * 8..k * 8 + 8].try_into().unwrap());
                let (class, title) = (s(self, mem, q(8)), if q(9) != 0 { s(self, mem, q(9)) } else { String::new() });
                g.create(&class, &title, q(1) as u32, q(0) as u32, q(2) as i32, q(3) as i32, q(4) as i32, q(5) as i32, q(6) as u32, q(7)) as u64
            }
            33 => {
                g.destroy(h);
                1
            }
            34 => {
                let now = self.now(cpu.icount);
                match g.next_message(a[1] as u32, a[2] != 0, now) {
                    Some(m) => {
                        let (mx, my) = g.mouse;
                        let mut msg = Vec::with_capacity(48);
                        msg.extend((m.hwnd as u64).to_le_bytes());
                        msg.extend(m.msg.to_le_bytes());
                        msg.extend([0; 4]);
                        msg.extend(m.wparam.to_le_bytes());
                        msg.extend(m.lparam.to_le_bytes());
                        msg.extend(((now / 1_000_000) as u32).to_le_bytes());
                        msg.extend(mx.to_le_bytes());
                        msg.extend(my.to_le_bytes());
                        msg.extend([0; 4]);
                        self.write(mem, a[0], &msg);
                        1
                    }
                    None => 0,
                }
            }
            35 => {
                // wait for a GUI message: block this thread
                self.block(cpu, Vec::new(), false, None, true);
                0
            }
            36 => {
                if a[1] as u32 == WM_QUIT {
                    g.quit = Some(a[2]);
                } else {
                    g.post(h, a[1] as u32, a[2], a[3]);
                }
                1
            }
            37 => g.show(h, a[1] as u32) as u64,
            38 => {
                g.invalidate(h, a[1] != 0);
                1
            }
            39 => {
                // BeginPaint: returns hdc; writes PAINTSTRUCT
                let Some(w) = g.windows.get_mut(&h) else { return 0 };
                let erase = std::mem::take(&mut w.erase);
                w.invalid = false;
                let (cw, ch) = w.client_size();
                let hdc = g.get_dc(h);
                let mut ps = vec![0u8; 72];
                ps[..8].copy_from_slice(&(hdc as u64).to_le_bytes());
                ps[8..12].copy_from_slice(&(erase as u32).to_le_bytes());
                ps[20..24].copy_from_slice(&cw.to_le_bytes());
                ps[24..28].copy_from_slice(&ch.to_le_bytes());
                self.write(mem, a[1], &ps);
                hdc as u64
            }
            40 => {
                if let Some(w) = g.windows.get_mut(&h) {
                    w.invalid = false;
                }
                1
            }
            41 => g.get_dc(h) as u64,
            42 => {
                g.release_dc(h);
                1
            }
            43 => {
                // rect(hwnd, RECT*, 0 client / 1 window (screen))
                let Some(w) = g.windows.get(&h) else { return 0 };
                let r = if a[2] == 0 {
                    let (cw, ch) = w.client_size();
                    [0, 0, cw, ch]
                } else {
                    [w.x, w.y, w.x + w.w, w.y + w.h]
                };
                let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
                self.write(mem, a[1], &bytes) as u64
            }
            44 => {
                let t = s(self, mem, a[1]);
                if let Some(w) = g.windows.get_mut(&h) {
                    w.title = t;
                    if w.parent != 0 {
                        w.invalid = true;
                    }
                }
                1
            }
            45 => {
                let Some(w) = g.windows.get(&h) else { return 0 };
                let mut t = w.title.clone().into_bytes();
                if a[2] > 0 {
                    t.truncate(a[2] as usize - 1);
                    let n = t.len();
                    t.push(0);
                    self.write(mem, a[1], &t);
                    n as u64
                } else {
                    w.title.len() as u64
                }
            }
            46 => {
                let Some(w) = g.windows.get(&h) else { return 0 };
                let (mut x, mut y) = i32s(a[1]);
                let (mut ww, mut hh) = i32s(a[2]);
                if a[3] & 2 != 0 {
                    (x, y) = (w.x, w.y);
                }
                if a[3] & 1 != 0 {
                    (ww, hh) = (w.w, w.h);
                }
                g.move_window(h, x, y, ww, hh);
                1
            }
            47 => {
                if a[2] == u64::MAX {
                    g.timers.remove(&(h, a[1])).is_some() as u64
                } else {
                    let ns = a[2].max(10) * 1_000_000;
                    let now = self.now(cpu.icount);
                    g.timers.insert((h, a[1]), (ns, now + ns, 0)); // TIMERPROCs are kept by the runtime
                    a[1].max(1)
                }
            }
            48 => match a[0] {
                0 | 16 | 78 => DESK_W as u64,
                1 | 17 | 79 => DESK_H as u64,
                4 => CAPTION as u64,
                5 | 6 => 1,
                7 | 8 | 32 | 33 => BORDER as u64,
                19 => 1,
                43 => 3,
                _ => 0,
            },
            49 => {
                if g.keys[(a[0] & 255) as usize] { 0x8000 } else { 0 }
            }
            50 => {
                let (x, y) = g.mouse;
                self.write(mem, a[0], &[x.to_le_bytes(), y.to_le_bytes()].concat()) as u64
            }
            51 => {
                // MessageBox: 0 = still waiting for an answer
                if let Some(r) = g.dialog_answer.take() {
                    g.dialog = None;
                    return r as u64;
                }
                if g.dialog.is_none() {
                    let (text, cap) = (s(self, mem, a[0]), s(self, mem, a[1]));
                    out.extend_from_slice(format!("[MessageBox] {cap}: {text}\n").as_bytes());
                    if g.auto_dialogs {
                        return 1; // IDOK
                    }
                    g.dialog = Some((text, cap, a[2] as u32));
                }
                0
            }
            52 => std::mem::replace(&mut g.focus, h) as u64,
            53 => g.windows.get(&h).map_or(0, |w| w.parent as u64),
            54 => g.set_capture(h) as u64,
            55 => {
                // style(hwnd, which 0 style / 1 exstyle / 2 id, new or u64::MAX)
                let Some(w) = g.windows.get_mut(&h) else { return 0 };
                let slot_old = match a[1] {
                    0 => w.style as u64,
                    1 => w.exstyle as u64,
                    _ => w.id,
                };
                if a[2] != u64::MAX {
                    match a[1] {
                        0 => w.style = a[2] as u32,
                        1 => w.exstyle = a[2] as u32,
                        _ => w.id = a[2],
                    }
                }
                slot_old
            }
            56 => g.windows.contains_key(&h) as u64,
            57 => {
                // client origin in screen coordinates: x | y << 32
                let (x, y) = g.client_origin_pub(h);
                (x as u32 as u64) | ((y as u32 as u64) << 32)
            }
            58 => {
                // child window with this id
                g.windows.iter().find(|(_, w)| w.parent == h && w.id == a[1]).map_or(0, |(k, _)| *k as u64)
            }
            HC_GDI => {
                let n = (a[2] as usize).min(16);
                let Some(raw) = self.read(mem, a[1], n * 8) else { return 0 };
                let args: Vec<u64> = raw.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
                let mut gm = GuestMem { p: self, cpu, mem };
                g.gdi(a[0] as u32, &args, &mut gm)
            }
            _ => u64::MAX,
        }
    }

    fn ret(&self, cpu: &mut Cpu, v: u64) -> bool {
        cpu.regs[0] = v;
        true
    }
}

fn norm_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = p.strip_prefix("C:/").or_else(|| p.strip_prefix("c:/")).unwrap_or(&p);
    // resolve "." and ".." (leading ".." stays: files outside the exe's folder)
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

/// Windows wildcard match ('*' and '?'), case already folded.
fn wild(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|k| go(&p[1..], &n[k..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    pat == "*.*" || go(&p, &n)
}

/// The usual Windows directories, present (and writable) for every program.
const HUSK_DIRS: &[&str] = &[
    "c:/windows/system32/drivers/etc",
    "c:/windows/syswow64",
    "c:/windows/fonts",
    "c:/windows/temp",
    "c:/program files/common files",
    "c:/program files (x86)/common files",
    "c:/programdata",
    "c:/users/public/documents",
    "c:/users/player/appdata/roaming",
    "c:/users/player/appdata/locallow",
    "c:/users/player/appdata/local/temp",
    "c:/users/player/documents/my games",
    "c:/users/player/saved games",
    "c:/users/player/desktop",
    "c:/users/player/downloads",
    "c:/games",
    "c:/temp",
];

/// Small files programs commonly look for.
const HUSK_FILES: &[(&str, &str)] = &[
    ("c:/windows/win.ini", "; for 16-bit app support\r\n[fonts]\r\n[extensions]\r\n[mci extensions]\r\n[files]\r\n[Mail]\r\nMAPI=1\r\n"),
    ("c:/windows/system.ini", "; for 16-bit app support\r\n[386Enh]\r\nwoafont=dosapp.fon\r\n[drivers]\r\nwave=mmdrv.dll\r\ntimer=timer.drv\r\n[mci]\r\n"),
    ("c:/windows/system32/drivers/etc/hosts", "127.0.0.1 localhost\r\n::1 localhost\r\n"),
];
