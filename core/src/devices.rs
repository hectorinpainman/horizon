//! HORIZON virtual hardware (Milestone 3).
//!
//! HORIZON is its own simple machine rather than a copy of a 1980s PC, so
//! every device is a handful of I/O ports. Time is measured in guest
//! instructions, which makes runs fully repeatable; the host can also supply
//! a wall clock.
//!
//! | Port(s)        | Device       | Use                                              |
//! |----------------|--------------|--------------------------------------------------|
//! | 0xE9 out       | console      | write a character (handled by the CPU)           |
//! | 0x40 out       | timer        | interrupt every N instructions (0 = off), IRQ 0x20 |
//! | 0x48/0x49 in   | clock        | host time in microseconds, low/high 32 bits      |
//! | 0x60 in        | keyboard     | next key code (0 if none), IRQ 0x21              |
//! | 0x64 in        | keyboard     | bit 0 = a key is waiting                         |
//! | 0x1F0 out      | disk         | sector number                                    |
//! | 0x1F1/0x1F5 out| disk         | physical buffer address, low/high 32 bits        |
//! | 0x1F2 out      | disk         | sector count                                     |
//! | 0x1F3 out/in   | disk         | command 1 = read, 2 = write / status 0 = ok      |
//! | 0x1F4 in       | disk         | disk size in sectors                             |
//! | 0x300-0x303 out| framebuffer  | address, width, height, enable (32-bit BGRA)     |
//! | 0x400/0x404 out| GPU          | command list address, low/high 32 bits           |
//! | 0x401 out      | GPU          | command list length in bytes: run it (doorbell)  |
//! | 0x402/0x403 in | GPU          | last error / frames presented                    |
//! | 0x500/0x504 out| network      | frame to send: address low/high                  |
//! | 0x501 out      | network      | length of that frame: send it                    |
//! | 0x502 in       | network      | length of the next received frame (0 = none)     |
//! | 0x507/0x503 out| network      | receive the next frame to this address (high, then low) |
//! | 0x506 in       | network      | received frames waiting                          |
//! | 0xF4 out       | power        | power off                                        |
//!
//! The GPU and network card read and write guest memory through the CPU's
//! current page tables, so programs can pass ordinary pointers. Their work
//! is done by the machine right after the port write (see `Machine::service`).

use crate::cpu::Io;
use crate::gpu::Gpu;
use crate::memory::Memory;
use crate::net::Net;
use std::collections::VecDeque;

pub const SECTOR: usize = 512;
pub const IRQ_TIMER: u8 = 0x20;
pub const IRQ_KEYBOARD: u8 = 0x21;

#[derive(Default)]
pub struct Devices {
    pub timer_period: u64,
    pub timer_next: u64,
    pub timer_pending: bool,
    pub keys: VecDeque<u8>,
    pub key_pending: bool,
    pub clock_us: u64,
    pub disk: Vec<u8>,
    disk_lba: u64,
    disk_addr: u64,
    disk_count: u64,
    disk_status: u64,
    pub fb_addr: u64,
    pub fb_w: u32,
    pub fb_h: u32,
    pub fb_on: bool,
    pub power_off: bool,
    pub gpu: Gpu,
    gpu_addr: u64,
    /// GPU command list waiting to run: (address, length).
    pub gpu_doorbell: Option<(u64, u64)>,
    pub net: Net,
    tx_addr: u64,
    rx_addr_hi: u64,
    /// Frame to send: (address, length).
    pub net_tx: Option<(u64, u64)>,
    /// Address to receive the next frame into.
    pub net_rx: Option<u64>,
}

impl Devices {
    pub fn key(&mut self, code: u8) {
        if self.keys.len() < 64 {
            self.keys.push_back(code);
            self.key_pending = true;
        }
    }

    fn disk_io(&mut self, write: bool, mem: &mut Memory) -> u64 {
        let start = self.disk_lba as usize * SECTOR;
        let len = self.disk_count as usize * SECTOR;
        if start.checked_add(len).map_or(true, |e| e > self.disk.len()) {
            return 1;
        }
        if write {
            match mem.slice(self.disk_addr, len) {
                Ok(src) => {
                    let src = src.to_vec();
                    self.disk[start..start + len].copy_from_slice(&src);
                    0
                }
                Err(_) => 1,
            }
        } else {
            match mem.load(self.disk_addr, &self.disk[start..start + len]) {
                Ok(()) => 0,
                Err(_) => 1,
            }
        }
    }
}

impl Io for Devices {
    fn port_in(&mut self, port: u16, _size: u8) -> u64 {
        match port {
            0x48 => self.clock_us & 0xffff_ffff,
            0x49 => self.clock_us >> 32,
            0x60 => self.keys.pop_front().unwrap_or(0) as u64,
            0x64 => !self.keys.is_empty() as u64,
            0x1F3 => self.disk_status,
            0x1F4 => (self.disk.len() / SECTOR) as u64,
            0x402 => self.gpu.error as u64,
            0x403 => self.gpu.frames & 0xffff_ffff,
            0x502 => self.net.rx.front().map_or(0, |f| f.len()) as u64,
            0x506 => self.net.rx.len() as u64,
            _ => 0xffff_ffff,
        }
    }

    fn port_out(&mut self, port: u16, _size: u8, v: u64, mem: &mut Memory, now: u64) {
        match port {
            0x40 => {
                self.timer_period = v;
                self.timer_next = now + v;
                self.timer_pending = false;
            }
            0x1F0 => self.disk_lba = v,
            0x1F1 => self.disk_addr = (self.disk_addr & !0xffff_ffff) | v,
            0x1F5 => self.disk_addr = (self.disk_addr & 0xffff_ffff) | (v << 32),
            0x1F2 => self.disk_count = v,
            0x1F3 => self.disk_status = if v == 1 || v == 2 { self.disk_io(v == 2, mem) } else { 1 },
            0x300 => self.fb_addr = v,
            0x301 => self.fb_w = v as u32,
            0x302 => self.fb_h = v as u32,
            0x303 => self.fb_on = v != 0,
            0xF4 => self.power_off = true,
            0x400 => self.gpu_addr = (self.gpu_addr & !0xffff_ffff) | v,
            0x404 => self.gpu_addr = (self.gpu_addr & 0xffff_ffff) | (v << 32),
            0x401 => self.gpu_doorbell = Some((self.gpu_addr, v)),
            0x500 => self.tx_addr = (self.tx_addr & !0xffff_ffff) | v,
            0x504 => self.tx_addr = (self.tx_addr & 0xffff_ffff) | (v << 32),
            0x501 => self.net_tx = Some((self.tx_addr, v)),
            0x507 => self.rx_addr_hi = v,
            0x503 => self.net_rx = Some((self.rx_addr_hi << 32) | v),
            _ => {}
        }
    }
}

/// Disk directory (sector 0): "HZDISK1\0", u32 count, 4 bytes padding, then
/// 32-byte entries: name (24 bytes, zero padded), first sector (u32), size
/// in bytes (u32). Built by tools/mkdisk.py.
pub fn find_file(disk: &[u8], name: &str) -> Option<(usize, usize)> {
    if disk.len() < SECTOR || &disk[..8] != b"HZDISK1\0" {
        return None;
    }
    let count = u32::from_le_bytes(disk[8..12].try_into().ok()?) as usize;
    for i in 0..count.min(15) {
        let e = &disk[16 + i * 32..48 + i * 32];
        let n = e[..24].split(|&b| b == 0).next()?;
        if n == name.as_bytes() {
            let start = u32::from_le_bytes(e[24..28].try_into().ok()?) as usize * SECTOR;
            let size = u32::from_le_bytes(e[28..32].try_into().ok()?) as usize;
            return Some((start, size));
        }
    }
    None
}
