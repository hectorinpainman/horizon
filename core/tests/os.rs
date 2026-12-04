//! Milestone 3: boot the test kernel from a virtual disk and run its ring-3
//! programs (see os/). Checks paging, protection, interrupts, syscalls,
//! the timer, the disk and the framebuffer.

use horizon_core::{Machine, HALTED};

const DISK: &[u8] = include_bytes!("../../os/disk.img");

pub fn boot() -> Machine {
    let mut m = Machine::new(16 << 20);
    m.boot(DISK.to_vec()).unwrap();
    m
}

fn output(m: &Machine) -> String {
    String::from_utf8_lossy(&m.cpu.output).into_owned()
}

#[test]
fn boots_and_runs_every_program() {
    let mut m = boot();
    let st = m.run(3_000_000_000);
    let out = output(&m);
    println!("{out}");
    assert_eq!(st, HALTED, "status {st}, last {:?}, rip {:#x}\n{out}", m.last, m.cpu.rip);
    assert!(out.contains("paging on"));
    assert!(out.contains("Hello from ring 3 on HORIZON!"));
    assert!(out.contains("2880067194370816120")); // fib(90)
    assert!(out.contains("Checksum: 17609137766154202583"));
    assert!(out.contains("All 6 programs finished"));
}

#[test]
fn protection_kills_bad_programs() {
    let mut m = boot();
    m.run(3_000_000_000);
    let out = output(&m);
    // reading kernel memory: page fault, error code 5 = present | user
    assert!(out.contains("[killed: exception 14"), "{out}");
    assert!(out.contains("address 0x0000000000100000"), "{out}");
    assert!(!out.contains("SECURITY FAILURE"), "{out}");
    // int 0x80 is allowed, cli is not (#GP)
    assert!(out.contains("(int 0x80 handled in the kernel)"));
    assert!(out.contains("[killed: exception 13"), "{out}");
}

#[test]
fn framebuffer_and_timer() {
    let mut m = boot();
    m.run(3_000_000_000);
    assert!(m.dev.fb_on && m.dev.fb_w == 320 && m.dev.fb_h == 200);
    // the last frame (119) wrote this pixel: x=10, y=20
    let px = m.mem.read(m.dev.fb_addr + (20 * 320 + 10) * 4, 4).unwrap() as u32;
    let (x, y, f) = (10u32, 20u32, 119u32);
    let b = (x ^ y) + f;
    let expect = ((b << 9) ^ b) | ((y + f) << 17) | 0xff00_0000;
    assert_eq!(px, expect);
    let out = output(&m);
    let ticks: u64 = out.rsplit("Timer ticks: ").next().unwrap().split('.').next().unwrap().parse().unwrap();
    assert!(ticks > 120, "ticks {ticks}");
}
