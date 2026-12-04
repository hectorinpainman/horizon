//! Milestone 5: real Windows x64 programs (built with zig from win/tests/*.c)
//! run on HORIZON with the level-1 Windows runtime.

use horizon_core::{Machine, HALTED};

pub fn run_exe(exe: &[u8]) -> (Machine, String) {
    let mut m = Machine::new(64 << 20);
    m.start_windows(exe, "program.exe").unwrap();
    m.run(2_000_000_000);
    let out = String::from_utf8_lossy(&m.cpu.output).into_owned();
    (m, out)
}

fn report(m: &Machine, out: &str) -> String {
    let w = m.win.as_ref().unwrap();
    format!("status {} last {:?} rip {:#x}\nerror {:?}\nexit {:?}\nmissing {:?}\n--- output ---\n{out}", m.status(), m.last, m.cpu.rip, w.error, w.exit_code, w.missing())
}

#[test]
fn hello_kernel32() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/hello.exe"));
    assert_eq!(m.status(), HALTED, "{}", report(&m, &out));
    assert_eq!(out, "Hello from a real Windows .exe running on HORIZON!\n", "{}", report(&m, &out));
    assert_eq!(m.win.as_ref().unwrap().exit_code, Some(0));
}

#[test]
fn c_runtime_basics() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/basics.exe"));
    let w = m.win.as_ref().unwrap();
    let got = format!("{out}[exit {}]\n", w.exit_code.unwrap_or(999));
    assert_eq!(got, include_str!("../../win/tests/basics.expected"), "{}", report(&m, &out));
}

fn check(exe: &[u8], expected: &str) -> Machine {
    let (m, out) = run_exe(exe);
    let w = m.win.as_ref().unwrap();
    let got = format!("{out}[exit {}]\n", w.exit_code.map_or(999, |c| c as i32));
    assert_eq!(got, expected, "{}", report(&m, &out));
    m
}

#[test]
fn files_formatting_strings() {
    let m = check(include_bytes!("../../win/tests/files.exe"), include_str!("../../win/tests/files.expected"));
    // the file the program wrote is visible to the host
    let w = m.win.as_ref().unwrap();
    assert_eq!(w.vfs["data.txt"], b"line 0: 0\nline 1: 1\nline 2: 4\nline 3: 9\nline 4: 16\n");
}

#[test]
fn floating_point_nbody() {
    check(include_bytes!("../../win/tests/nbody.exe"), include_str!("../../win/tests/nbody.expected"));
}

#[test]
fn level_2_api_is_reported() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/level2.exe"));
    let w = m.win.as_ref().unwrap();
    assert_eq!(out, "about to open a message box\n");
    assert_eq!(w.needed_level(), 2);
    let e = w.error.as_deref().unwrap_or("");
    assert!(e.contains("USER32.dll!MessageBoxA") && e.contains("level 2"), "{e}");
}
