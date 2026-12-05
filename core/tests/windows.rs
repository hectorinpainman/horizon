//! Milestone 5: real Windows x64 programs (built with zig from win/tests/*.c)
//! run on HORIZON with the level-1 Windows runtime.

use horizon_core::{Machine, HALTED};

/// HORIZON's own system DLLs that the page fetches on demand (vendor/deps).
pub fn deps(m: &mut Machine) {
    for (n, d) in [
        ("winmm.dll", &include_bytes!("../../web/vendor/deps/winmm.dll")[..]),
        ("dsound.dll", include_bytes!("../../web/vendor/deps/dsound.dll")),
        ("dinput8.dll", include_bytes!("../../web/vendor/deps/dinput8.dll")),
        ("xinput1_4.dll", include_bytes!("../../web/vendor/deps/xinput1_4.dll")),
        ("opengl32.dll", include_bytes!("../../web/vendor/deps/opengl32.dll")),
    ] {
        m.files.insert(format!("C:/Windows/System32/{n}"), d.to_vec());
    }
}

pub fn run_exe(exe: &[u8]) -> (Machine, String) {
    let mut m = Machine::new(64 << 20);
    deps(&mut m);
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
    assert_eq!(w.vfs["c:/games/program/data.txt"], b"line 0: 0\nline 1: 1\nline 2: 4\nline 3: 9\nline 4: 16\n");
}

#[test]
fn floating_point_nbody() {
    check(include_bytes!("../../win/tests/nbody.exe"), include_str!("../../win/tests/nbody.expected"));
}

#[test]
fn message_box_runs_at_level_2() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/level2.exe"));
    let w = m.win.as_ref().unwrap();
    assert_eq!(out, "about to open a message box\n[MessageBox] HORIZON: Hello\nnot reached\n", "{}", report(&m, &out));
    assert_eq!((w.needed_level(), w.exit_code), (1, Some(0)));
}

#[test]
fn level_3_api_is_reported() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/level3.exe"));
    let w = m.win.as_ref().unwrap();
    assert_eq!(out, "asking for DirectDraw\n");
    assert_eq!(w.needed_level(), 3);
    let e = w.error.as_deref().unwrap_or("");
    assert!(e.contains("DDRAW.dll!DirectDrawCreate") && e.contains("level 3") && e.contains("up to level 2"), "{e}");
}

#[test]
fn threads_and_synchronisation() {
    check(include_bytes!("../../win/tests/threads.exe"), include_str!("../../win/tests/threads.expected"));
}

#[test]
fn direct_input_and_xinput() {
    let mut m = Machine::new(64 << 20);
    deps(&mut m);
    m.start_windows(include_bytes!("../../win/tests/input.exe"), "program.exe").unwrap();
    m.key_vk(0x41, true, 0);
    m.key_vk(0x25, true, 0);
    m.mouse(10, 20, 1);
    m.win.as_mut().unwrap().pads[0] = horizon_core::win::Pad { connected: true, buttons: 0x1001, rt: 255, lx: -32768, ly: 1200, ..Default::default() };
    m.run(2_000_000_000);
    let out = String::from_utf8_lossy(&m.cpu.output).into_owned();
    let got = format!("{out}[exit {}]\n", m.win.as_ref().unwrap().exit_code.map_or(999, |c| c as i32));
    assert_eq!(got, include_str!("../../win/tests/input.expected"), "{}", report(&m, &out));
}

#[test]
fn wave_out_and_direct_sound() {
    let m = check(include_bytes!("../../win/tests/sound.exe"), include_str!("../../win/tests/sound.expected"));
    // the DirectSound buffer (0x1010 at -6 dB) reached the mixer output
    let ring = &m.win.as_ref().unwrap().audio.ring;
    assert!(ring.iter().any(|f| f[0] > 0x700 && f[0] < 0x900), "{:?}", ring.iter().take(4).collect::<Vec<_>>());
}

#[test]
fn program_folder_with_its_own_dll() {
    let mut m = Machine::new(64 << 20);
    m.files.insert("engine.dll".into(), include_bytes!("../../win/tests/game/engine.dll").to_vec());
    m.files.insert("data/level.txt".into(), b"forest\n".to_vec());
    m.files.insert("plugins/bonus.dll".into(), include_bytes!("../../win/tests/game/bonus.dll").to_vec());
    m.start_windows(include_bytes!("../../win/tests/game/game.exe"), "game.exe").unwrap();
    m.run(2_000_000_000);
    let out = String::from_utf8_lossy(&m.cpu.output).into_owned();
    assert_eq!(out, "started as game.exe\nengine ready 42, 2+3=5\nlevel: forest\nexe: C:\\games\\game\\game.exe\nplugin: 1007\nmissing dll: not found\nsave exists: 1\nwin.ini: 1, fonts dir: 1\nfound 1 data file(s), last level.txt\n", "{}", report(&m, &out));
    assert!(m.win.as_ref().unwrap().vfs.contains_key("c:/users/player/appdata/roaming/mygame/save.dat"));
    assert!(m.win.as_ref().unwrap().missing().is_empty());
}

#[test]
fn import_scan_lists_dlls_to_fetch() {
    let pe = horizon_core::win::Pe::parse(include_bytes!("../../win/tests/game/game.exe")).unwrap();
    let dlls = pe.import_dlls();
    assert!(dlls.contains(&"engine.dll".to_string()), "{dlls:?}");
    assert!(dlls.iter().any(|d| d == "kernel32.dll"));
}

#[test]
fn opengl_calls_reach_the_backend() {
    let (m, out) = run_exe(include_bytes!("../../win/tests/gltri.exe"));
    let w = m.win.as_ref().unwrap();
    assert!(out.starts_with("GL 3.3.0 HORIZON, GLSL 3.30\nlinked: 1\n"), "{}", report(&m, &out));
    assert_eq!(w.exit_code, Some(0), "{}", report(&m, &out));
    let log = w.gl.log.join("\n");
    for want in ["attach(", "hzShaderSource(", "glBufferData(0x8892,0x18,0x0,0x88e4)", "glVertexAttribPointer(0x0,0x2,0x1406,0x0,0x8,0x0)", "glDrawArrays(0x4,0x0,0x3)", "glReadPixels(", "present("] {
        assert!(log.contains(want), "missing {want} in\n{log}");
    }
    assert_eq!(w.gl_frames, 3);
    assert!(w.gl_window.is_some());
}
