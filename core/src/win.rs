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
fn served(dll: &str) -> bool {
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
        _ if served(dll) => 1,
        "comctl32" | "comdlg32" | "shell32" | "advapi32" | "ole32" | "oleaut32" | "shlwapi" | "version" | "imm32" => 2,
        "ddraw" | "dsound" | "winmm" | "dinput" | "dinput8" | "xinput1_3" | "xinput1_4" | "xinput9_1_0" | "ws2_32" | "wsock32" | "d3d8" => 3,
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
    /// Extra virtual time from Sleep, in nanoseconds.
    sleep_ns: u64,
    /// Level 2: windows and GDI.
    pub gui: crate::gui::Gui,
    /// Use the host's wall clock (set by the page) instead of virtual time.
    pub realtime: bool,
    pub host_us: u64,
    /// Set by the wait hypercall: the CPU should idle until there is work.
    pub wait: bool,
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
    fn imports(&mut self, mem: &mut Memory, base: u64, pe: &Pe, rt: &HashMap<String, u64>, stub_code: &mut Vec<u8>) -> Result<(), String> {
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
                let target = if ok_dll { rt.get(&fname).copied() } else { None };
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
                self.imports.push(Import { dll: dll.clone(), name: fname, provided: target.is_some(), level: level_of(&dll) });
                self.w64(mem, base + iat + k * 8, addr);
                k += 1;
            }
            d += 20;
        }
        Ok(())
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
    pub fn start(cpu: &mut Cpu, mem: &mut Memory, exe: &[u8], cmdline: &str) -> Result<WinProcess, String> {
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
            sleep_ns: 0,
            gui: crate::gui::Gui::default(),
            realtime: false,
            host_us: 0,
            wait: false,
        };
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
        p.imports(mem, p.image_base, &pe, &rt, &mut stubs)?;
        if stubs.len() > (STUB_PAGES as usize - 1) * 4096 {
            return Err("too many unsupported imports".into());
        }
        p.write(mem, STUBS + 0x1000, &stubs);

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
        if let Some(main) = rt.get("DllMainCRTStartup") {
            init_calls.push((*main, true));
        }
        let (tls_rva, tls_size) = pe.dir(9);
        if tls_size >= 40 {
            let t = p.read(mem, p.image_base + tls_rva, 40).ok_or("bad TLS directory")?;
            let (start, end, index, callbacks, zero) =
                (u64_at(&t, 0).unwrap(), u64_at(&t, 8).unwrap(), u64_at(&t, 16).unwrap(), u64_at(&t, 24).unwrap(), u32_at(&t, 32).unwrap());
            let delta = p.image_base.wrapping_sub(pe.base);
            let (start, end, index, callbacks) = (start.wrapping_add(delta), end.wrapping_add(delta), index.wrapping_add(delta), callbacks.wrapping_add(delta));
            let len = end.saturating_sub(start).min(1 << 20);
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
            let handle = if *f >= p.runtime_base && *f < p.runtime_base + rtpe.size { p.runtime_base } else { p.image_base };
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

        cpu.rip = STUBS;
        cpu.regs[4] = STACK_TOP - 8; // as if called: rsp = 8 mod 16
        cpu.cpl = 3;
        cpu.cs = 0x33;
        cpu.ss = 0x2b;
        cpu.rflags = 0x202;
        cpu.flush_tlb();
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
                self.sleep_ns += a.min(1 << 40) * 1_000_000;
                0
            }
            HC_FOPEN => {
                let Some(name) = self.cstr(mem, a, 1024) else { return self.ret(cpu, u64::MAX) };
                let name = norm_path(&String::from_utf8_lossy(&name));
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
                self.wait = true;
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
    let p = p.trim_start_matches("./");
    let p = p.strip_prefix("C:/").or_else(|| p.strip_prefix("c:/")).unwrap_or(p);
    p.to_ascii_lowercase()
}
