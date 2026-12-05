//! Level 2: a real Windows GUI program (win/tests/window.c) running on
//! HORIZON. Checks the message trace, exact desktop pixels (no images are
//! saved), and input through the window manager.

use horizon_core::{Machine, HALTED, RUNNING, WAITING};

const EXE: &[u8] = include_bytes!("../../win/tests/window.exe");

fn settle(m: &mut Machine) -> u32 {
    for _ in 0..200 {
        let st = m.run(50_000_000);
        if st != RUNNING {
            return st;
        }
    }
    panic!("the program never settled (busy loop?)\n{}", out(m));
}

fn out(m: &Machine) -> String {
    String::from_utf8_lossy(&m.cpu.output).into_owned()
}

fn px(m: &mut Machine, x: i32, y: i32) -> u32 {
    let (x, y) = (x as usize, y as usize);
    let g = &mut m.win.as_mut().unwrap().gui;
    g.compose();
    g.desktop[y * horizon_core::gui::DESK_W + x]
}

fn count(m: &mut Machine, (x0, y0, x1, y1): (i32, i32, i32, i32), color: u32) -> usize {
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    let g = &mut m.win.as_mut().unwrap().gui;
    g.compose();
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| g.desktop[y * horizon_core::gui::DESK_W + x] == color).count()
}

#[test]
fn window_program() {
    let mut m = Machine::new(64 << 20);
    m.start_windows(EXE, "window.exe").unwrap();
    let w = m.win.as_ref().unwrap();
    assert_eq!(w.needed_level(), 1, "missing: {:?}", w.missing());
    assert_eq!(settle(&mut m), WAITING, "{}\n{:?}", out(&m), m.win.as_ref().unwrap().error);
    let o = out(&m);
    assert!(o.starts_with("WM_CREATE\nWM_SIZE 316x214\n"), "{o}");
    assert!(o.contains("WM_PAINT\n") && o.contains("timer done\n"), "{o}");

    // window at (100, 50), 320x240: border 2, caption 22 -> client at (102, 74)
    let (cx, cy) = (102, 74);
    assert_eq!(px(&mut m, 5, 5), 0xff00_8080, "desktop");
    assert_eq!(px(&mut m, 150, 55), 0xff00_0080, "active title bar");
    assert_eq!(px(&mut m, cx + 50, cy + 30), 0xffff_0000, "red rectangle");
    assert_eq!(px(&mut m, cx + 180, cy + 35), 0xff00_00ff, "blue ellipse");
    assert_eq!(px(&mut m, cx + 120, cy + 35), 0xffff_ffff, "window background");
    assert_eq!(px(&mut m, cx + 100, cy + 80), 0xff00_8000, "green line");
    assert_eq!(px(&mut m, cx + 260 + 10, cy + 10 + 20), 0xff00_0000 | (60 << 16) | (120 << 8) | 0x80, "DIB section pixel");
    let text = count(&mut m, (cx + 10, cy + 90, cx + 130, cy + 106), 0xff00_0000);
    assert!(text > 60, "text pixels: {text}");
    assert_eq!(px(&mut m, cx + 25, cy + 145), 0xffc0_c0c0, "button face");
    let label = count(&mut m, (cx + 140, cy + 125, cx + 290, cy + 145), 0xff00_0000);
    assert!(label > 40, "label text pixels: {label}");

    // mouse click in the client area, then a key
    m.mouse(cx + 198, cy + 186, 1);
    m.mouse(cx + 198, cy + 186, 0);
    m.key_vk(65, true, 'A' as u32);
    m.key_vk(65, false, 0);
    assert_eq!(settle(&mut m), WAITING);
    assert!(out(&m).ends_with("click at 198,186\nkey 65\nchar A\n"), "{}", out(&m));

    // click the button: WM_COMMAND, message box (answered OK), close, quit
    m.mouse(cx + 70, cy + 135, 1);
    m.mouse(cx + 70, cy + 135, 0);
    assert_eq!(settle(&mut m), HALTED, "{}", out(&m));
    let o = out(&m);
    assert!(o.contains("button clicked\n[MessageBox] HORIZON: You clicked the button\nmessage box returned 1\nWM_DESTROY\nexit 7\n"), "{o}");
    assert_eq!(m.win.as_ref().unwrap().exit_code, Some(7));
}

#[test]
fn dragging_and_closing() {
    let mut m = Machine::new(64 << 20);
    m.start_windows(EXE, "window.exe").unwrap();
    settle(&mut m);
    // drag the title bar 100 px right
    m.mouse(200, 60, 1);
    m.mouse(300, 60, 1);
    m.mouse(300, 60, 0);
    settle(&mut m);
    assert_eq!(px(&mut m, 202 + 50, 74 + 30), 0xffff_0000, "red rectangle moved with the window");
    // close box at the right of the title bar
    m.mouse(200 + 320 - 2 - 12, 60, 1);
    m.mouse(200 + 320 - 2 - 12, 60, 0);
    assert_eq!(settle(&mut m), HALTED, "{}", out(&m));
    assert!(out(&m).ends_with("WM_DESTROY\nexit 7\n"));
}

#[test]
fn message_box_waits_for_an_answer() {
    // as in the browser: the message box stays up until the host answers,
    // and the machine idles meanwhile instead of spinning
    let mut m = Machine::new(64 << 20);
    m.start_windows(EXE, "window.exe").unwrap();
    {
        let w = m.win.as_mut().unwrap();
        w.gui.auto_dialogs = false;
    }
    settle(&mut m);
    let (cx, cy) = (102, 74);
    m.mouse(cx + 70, cy + 135, 1);
    m.mouse(cx + 70, cy + 135, 0);
    assert_eq!(settle(&mut m), WAITING);
    let before = m.cpu.icount;
    assert_eq!(settle(&mut m), WAITING);
    assert!(m.cpu.icount - before < 1000, "busy waiting: {} instructions", m.cpu.icount - before);
    let d = m.win.as_ref().unwrap().gui.dialog.clone().expect("a pending message box");
    assert_eq!((d.0.as_str(), d.1.as_str()), ("You clicked the button", "HORIZON"));
    // the button was repainted while the box was up
    assert_eq!(px(&mut m, cx + 25, cy + 145), 0xffc0_c0c0);
    m.win.as_mut().unwrap().gui.dialog_answer = Some(1);
    m.cpu.idle = false;
    assert_eq!(settle(&mut m), HALTED, "{}", out(&m));
    assert!(out(&m).ends_with("message box returned 1\nWM_DESTROY\nexit 7\n"));
}
