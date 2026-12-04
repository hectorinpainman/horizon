//! Overhead of the JIT dispatch loop (no translation) versus plain
//! interpretation, natively. Run with --nocapture to see the numbers.
use horizon_core::{Machine, RUN_BLOCK, TRANSLATE, HALTED, RUNNING};
use std::time::Instant;

#[test]
fn dispatch_overhead() {
    let exe = include_bytes!("../../win/tests/nbody.exe");
    let mut a = Machine::new(64 << 20);
    a.start_windows(exe, "program.exe").unwrap();
    let t = Instant::now();
    while a.run(1 << 20) == RUNNING {}
    let plain = t.elapsed();
    let mut b = Machine::new(64 << 20);
    b.start_windows(exe, "program.exe").unwrap();
    let t = Instant::now();
    loop {
        match b.dispatch(1 << 20) {
            TRANSLATE => { let r = b.cpu.rip; b.block_reject(r); }
            RUN_BLOCK => unreachable!(),
            RUNNING => {}
            _ => break,
        }
    }
    let disp = t.elapsed();
    assert_eq!(b.status(), HALTED);
    assert_eq!(a.cpu.icount, b.cpu.icount);
    eprintln!("plain {plain:?}, dispatch {disp:?} ({:.2}x)", disp.as_secs_f64() / plain.as_secs_f64());
}
