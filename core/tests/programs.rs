//! End-to-end tests: run assembled programs from `programs/` and check their output.
//! Expected values were computed independently (Python), not by this emulator.

use horizon_core::{Machine, HALTED};

const LOAD: u64 = 0x1000;

fn run(bin: &[u8], mem: usize) -> (Machine, String) {
    let mut m = Machine::new(mem);
    m.mem.load(LOAD, bin).unwrap();
    m.cpu.reset(LOAD, mem as u64);
    let status = m.run(2_000_000_000);
    assert_eq!(status, HALTED, "stopped with {:?} at rip {:#x}", m.last, m.cpu.rip);
    let out = String::from_utf8(m.cpu.output.clone()).unwrap();
    (m, out)
}

#[test]
fn fibonacci() {
    let (_, out) = run(include_bytes!("../../programs/fib.bin"), 1 << 20);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 91);
    assert_eq!(lines[0], "fib(0) = 0");
    assert_eq!(lines[10], "fib(10) = 55");
    assert_eq!(lines[90], "fib(90) = 2880067194370816120");
}

#[test]
fn primes() {
    let (_, out) = run(include_bytes!("../../programs/primes.bin"), 2 << 20);
    assert_eq!(out.trim(), "Primes below 1,000,000: 78498");
}

#[test]
fn bench_checksum() {
    let (m, out) = run(include_bytes!("../../programs/bench.bin"), 1 << 20);
    assert_eq!(out.trim(), "Checksum: 17609137766154202583");
    assert!(m.cpu.icount > 200_000_000);
}
