//! Windows compatibility level 2: the window manager and GDI (host side).
//!
//! The desktop is an 800x600 32-bit image composed from the windows'
//! surfaces plus their frames (title bar, border, close box). Window
//! procedures and the message loop run in the guest runtime
//! (win/runtime/hzrt.c); this module keeps window state, produces messages
//! (input, paint, timers, close) and does all drawing.
//!
//! Pixels are u32 0xAARRGGBB (bytes B, G, R, A in memory). COLORREF values
//! from programs are 0x00BBGGRR.

use crate::font;
use std::collections::{BTreeMap, VecDeque};

pub const DESK_W: usize = 800;
pub const DESK_H: usize = 600;
pub const CAPTION: i32 = 22;
pub const BORDER: i32 = 2;
const DESKTOP_COLOR: u32 = 0xff00_8080;
const FRAME_COLOR: u32 = 0xffc0_c0c0;
const CAPTION_ACTIVE: u32 = 0xff00_0080;
const CAPTION_INACTIVE: u32 = 0xff80_8080;

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_PAINT: u32 = 0x000f;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;

pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CAPTION: u32 = 0x00c0_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_DLGFRAME: u32 = 0x0040_0000;
const CW_USEDEFAULT: i32 = i32::MIN;

pub fn rgb(c: u32) -> u32 {
    0xff00_0000 | (c & 0xff) << 16 | (c & 0xff00) | (c >> 16) & 0xff
}
pub fn colorref(p: u32) -> u32 {
    (p >> 16) & 0xff | (p & 0xff00) | (p & 0xff) << 16
}

/// Windows' classic system colours (GetSysColor indexes), as COLORREF.
pub fn sys_color(i: u32) -> u32 {
    match i {
        1 => 0x0080_8000, // desktop
        2 => 0x0080_0000, // active caption
        4 | 15 | 22 => 0x00c0_c0c0, // menu, button face, light
        5 => 0x00ff_ffff, // window
        6 | 7 | 18 | 9 => 0x0000_0000, // frame, menu text, button text, caption text
        8 => 0x0000_0000, // window text
        16 => 0x0080_8080, // button shadow
        20 => 0x00ff_ffff, // button highlight
        13 => 0x0080_0000, // highlight
        14 => 0x00ff_ffff, // highlight text
        _ => 0x00c0_c0c0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Msg {
    pub hwnd: u32,
    pub msg: u32,
    pub wparam: u64,
    pub lparam: u64,
}

pub struct Window {
    pub class: String,
    pub title: String,
    pub style: u32,
    pub exstyle: u32,
    pub parent: u32,
    pub id: u64,
    /// outer rectangle: screen coordinates for top-level windows, parent
    /// client coordinates for children
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub visible: bool,
    pub surface: Vec<u32>,
    pub invalid: bool,
    pub erase: bool,
}

impl Window {
    fn chrome(&self) -> (i32, i32) {
        // (border, caption)
        let border = if self.style & (WS_CAPTION | WS_BORDER | WS_THICKFRAME | WS_DLGFRAME) != 0 { BORDER } else { 0 };
        let caption = if self.style & WS_CAPTION == WS_CAPTION { CAPTION } else { 0 };
        (border, caption)
    }
    /// Client rectangle size.
    pub fn client_size(&self) -> (i32, i32) {
        let (b, c) = self.chrome();
        ((self.w - 2 * b).max(0), (self.h - 2 * b - c).max(0))
    }
    /// Client origin relative to the outer rectangle.
    fn client_off(&self) -> (i32, i32) {
        let (b, c) = self.chrome();
        (b, b + c)
    }
    fn resize_surface(&mut self) {
        let (cw, ch) = self.client_size();
        let n = (cw * ch) as usize;
        if self.surface.len() != n {
            self.surface = vec![0xffff_ffff; n];
        }
    }
}

#[derive(Clone)]
pub enum Obj {
    Pen { color: u32, width: i32, null: bool },
    Brush { color: u32, null: bool },
    Font { height: i32, weight: i32 },
    Bitmap(Bitmap),
}

#[derive(Clone)]
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    /// DIB section: pixels also live in guest memory (address, bits per
    /// pixel, top-down) and are synchronised around drawing.
    pub dib: Option<(u64, u16, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Window(u32),
    Bitmap(u32),
    None,
}

#[derive(Clone)]
struct Dc {
    target: Target,
    pen: u32,
    brush: u32,
    font: u32,
    text: u32,
    bk: u32,
    opaque: bool,
    pos: (i32, i32),
}

/// Guest memory access for GDI calls that take pointers.
pub trait Guest {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, va: u64, data: &[u8]) -> bool;
    fn alloc(&mut self, len: u64) -> u64;
}

pub struct Gui {
    pub windows: BTreeMap<u32, Window>,
    /// top-level windows, back to front
    pub z: Vec<u32>,
    next_hwnd: u32,
    pub queue: VecDeque<Msg>,
    pub quit: Option<u64>,
    /// (hwnd, id) -> (interval ns, next due ns, TIMERPROC)
    pub timers: BTreeMap<(u32, u64), (u64, u64, u64)>,
    objs: BTreeMap<u32, Obj>,
    dcs: BTreeMap<u32, Dc>,
    next_obj: u32,
    pub focus: u32,
    pub mouse: (i32, i32),
    pub buttons: u32,
    drag: Option<(u32, i32, i32)>,
    capture: u32,
    pub keys: [bool; 256],
    pub desktop: Vec<u32>,
    cascade: i32,
    /// MessageBox waiting for an answer: (text, caption, type); answer.
    pub dialog: Option<(String, String, u32)>,
    pub dialog_answer: Option<u32>,
    /// Answer message boxes immediately (headless runs and tests).
    pub auto_dialogs: bool,
    pub log: Vec<String>,
}

impl Default for Gui {
    fn default() -> Self {
        let mut g = Gui {
            windows: BTreeMap::new(),
            z: Vec::new(),
            next_hwnd: 0x10010,
            queue: VecDeque::new(),
            quit: None,
            timers: BTreeMap::new(),
            objs: BTreeMap::new(),
            dcs: BTreeMap::new(),
            next_obj: 0x2000,
            focus: 0,
            mouse: (0, 0),
            buttons: 0,
            drag: None,
            capture: 0,
            keys: [false; 256],
            desktop: vec![DESKTOP_COLOR; DESK_W * DESK_H],
            cascade: 0,
            dialog: None,
            dialog_answer: None,
            auto_dialogs: true,
            log: Vec::new(),
        };
        // stock objects 0x1000 + index (GetStockObject)
        let stock = [
            Obj::Brush { color: 0x00ff_ffff, null: false }, // WHITE_BRUSH
            Obj::Brush { color: 0x00c0_c0c0, null: false }, // LTGRAY_BRUSH
            Obj::Brush { color: 0x0080_8080, null: false }, // GRAY_BRUSH
            Obj::Brush { color: 0x0040_4040, null: false }, // DKGRAY_BRUSH
            Obj::Brush { color: 0, null: false },           // BLACK_BRUSH
            Obj::Brush { color: 0, null: true },            // NULL_BRUSH
            Obj::Pen { color: 0x00ff_ffff, width: 1, null: false }, // WHITE_PEN
            Obj::Pen { color: 0, width: 1, null: false },   // BLACK_PEN
            Obj::Pen { color: 0, width: 1, null: true },    // NULL_PEN
            Obj::Font { height: 16, weight: 400 },          // 9 (unused)
            Obj::Font { height: 16, weight: 400 },          // OEM_FIXED_FONT
            Obj::Font { height: 16, weight: 400 },          // ANSI_FIXED_FONT
            Obj::Font { height: 16, weight: 400 },          // ANSI_VAR_FONT
            Obj::Font { height: 16, weight: 700 },          // SYSTEM_FONT
            Obj::Font { height: 16, weight: 400 },          // DEVICE_DEFAULT_FONT
            Obj::Font { height: 16, weight: 400 },          // DEFAULT_PALETTE (unused)
            Obj::Font { height: 16, weight: 400 },          // SYSTEM_FIXED_FONT
            Obj::Font { height: 16, weight: 400 },          // DEFAULT_GUI_FONT
            Obj::Brush { color: 0x00ff_ffff, null: false }, // DC_BRUSH
            Obj::Pen { color: 0, width: 1, null: false },   // DC_PEN
        ];
        for (i, o) in stock.into_iter().enumerate() {
            g.objs.insert(0x1000 + i as u32, o);
        }
        // 1x1 default bitmap for memory DCs
        g.objs.insert(0x1fff, Obj::Bitmap(Bitmap { w: 1, h: 1, px: vec![0xff00_0000], dib: None }));
        g
    }
}

impl Gui {
    fn new_obj(&mut self, o: Obj) -> u32 {
        self.next_obj += 4;
        self.objs.insert(self.next_obj, o);
        self.next_obj
    }

    // ------------------------------------------------------------ windows

    /// Create a window; sizes may be CW_USEDEFAULT.
    #[allow(clippy::too_many_arguments)]
    pub fn create(&mut self, class: &str, title: &str, style: u32, exstyle: u32, mut x: i32, mut y: i32, mut w: i32, mut h: i32, parent: u32, id: u64) -> u32 {
        let child = style & WS_CHILD != 0 && self.windows.contains_key(&parent);
        if w == CW_USEDEFAULT || (w == 0 && h == 0 && !child) {
            w = 400;
            h = 300;
        }
        if x == CW_USEDEFAULT {
            x = 40 + self.cascade;
            y = 40 + self.cascade;
            self.cascade = (self.cascade + 24) % 200;
        }
        if y == CW_USEDEFAULT {
            y = 40;
        }
        let hwnd = self.next_hwnd;
        self.next_hwnd += 4;
        let mut win = Window {
            class: class.into(),
            title: title.into(),
            style,
            exstyle,
            parent: if child { parent } else { 0 },
            id,
            x,
            y,
            w: w.clamp(0, 4096),
            h: h.clamp(0, 4096),
            visible: false,
            surface: Vec::new(),
            invalid: true,
            erase: true,
        };
        win.resize_surface();
        self.windows.insert(hwnd, win);
        if !child {
            self.z.push(hwnd);
        }
        hwnd
    }

    pub fn destroy(&mut self, hwnd: u32) -> Vec<u32> {
        // children first; returns all destroyed handles (parents last)
        let kids: Vec<u32> = self.windows.iter().filter(|(_, w)| w.parent == hwnd).map(|(h, _)| *h).collect();
        let mut gone = Vec::new();
        for k in kids {
            gone.extend(self.destroy(k));
        }
        if self.windows.remove(&hwnd).is_some() {
            gone.push(hwnd);
        }
        self.z.retain(|&h| h != hwnd);
        self.timers.retain(|(h, _), _| *h != hwnd);
        self.queue.retain(|m| m.hwnd != hwnd);
        if self.focus == hwnd {
            self.focus = self.z.last().copied().unwrap_or(0);
        }
        gone
    }

    pub fn show(&mut self, hwnd: u32, cmd: u32) -> bool {
        let Some(w) = self.windows.get_mut(&hwnd) else { return false };
        let was = w.visible;
        w.visible = cmd != 0;
        if w.visible && !was {
            w.invalid = true;
            w.erase = true;
            if w.parent == 0 {
                self.focus = hwnd;
                self.z.retain(|&h| h != hwnd);
                self.z.push(hwnd);
            }
        }
        was
    }

    pub fn invalidate(&mut self, hwnd: u32, erase: bool) {
        if let Some(w) = self.windows.get_mut(&hwnd) {
            w.invalid = true;
            w.erase |= erase;
        }
    }

    /// The window a device context draws into.
    pub fn dc_window(&self, hdc: u32) -> Option<u32> {
        match self.dcs.get(&hdc)?.target {
            Target::Window(h) => Some(h),
            _ => None,
        }
    }

    /// Client area size of a window.
    pub fn client_size_of(&self, hwnd: u32) -> Option<(i32, i32)> {
        self.windows.get(&hwnd).map(|w| w.client_size())
    }

    pub fn client_origin_pub(&self, hwnd: u32) -> (i32, i32) {
        self.client_origin(hwnd)
    }

    /// Screen position of a window's client origin.
    fn client_origin(&self, hwnd: u32) -> (i32, i32) {
        let Some(w) = self.windows.get(&hwnd) else { return (0, 0) };
        let (ox, oy) = w.client_off();
        if w.parent != 0 {
            let (px, py) = self.client_origin(w.parent);
            (px + w.x + ox, py + w.y + oy)
        } else {
            (w.x + ox, w.y + oy)
        }
    }

    pub fn move_window(&mut self, hwnd: u32, x: i32, y: i32, w: i32, h: i32) {
        let Some(win) = self.windows.get_mut(&hwnd) else { return };
        let resized = win.w != w || win.h != h;
        win.x = x;
        win.y = y;
        win.w = w.clamp(0, 4096);
        win.h = h.clamp(0, 4096);
        if resized {
            win.resize_surface();
            win.invalid = true;
            win.erase = true;
            let (cw, ch) = win.client_size();
            self.post(hwnd, WM_SIZE, 0, ((ch as u64) << 16) | cw as u64);
        }
        self.post(hwnd, WM_MOVE, 0, 0);
    }

    pub fn post(&mut self, hwnd: u32, msg: u32, wparam: u64, lparam: u64) {
        if self.queue.len() < 10_000 {
            self.queue.push_back(Msg { hwnd, msg, wparam, lparam });
        }
    }

    /// Next message for `filter` (0 = any window), as GetMessage/PeekMessage
    /// produce them: posted messages and input, then WM_QUIT, then paint,
    /// then timers.
    pub fn next_message(&mut self, filter: u32, remove: bool, now: u64) -> Option<Msg> {
        let matches = |m: &Msg, g: &Gui| filter == 0 || m.hwnd == filter || g.is_child_of(m.hwnd, filter);
        if let Some(i) = self.queue.iter().position(|m| matches(m, self)) {
            let m = self.queue[i];
            if remove {
                self.queue.remove(i);
            }
            return Some(m);
        }
        if let Some(code) = self.quit {
            if remove {
                self.quit = None;
            }
            return Some(Msg { hwnd: 0, msg: WM_QUIT, wparam: code, lparam: 0 });
        }
        let paint = self.windows.iter().find(|(h, w)| w.invalid && self.shown(**h) && (filter == 0 || **h == filter)).map(|(h, _)| *h);
        if let Some(h) = paint {
            return Some(Msg { hwnd: h, msg: WM_PAINT, wparam: 0, lparam: 0 });
        }
        let due = self.timers.iter().filter(|((h, _), t)| t.1 <= now && (filter == 0 || *h == filter)).min_by_key(|(_, t)| t.1).map(|(k, t)| (*k, *t));
        if let Some(((h, id), (interval, _, proc_))) = due {
            if remove {
                self.timers.insert((h, id), (interval, now + interval, proc_));
            }
            return Some(Msg { hwnd: h, msg: WM_TIMER, wparam: id, lparam: proc_ });
        }
        None
    }

    fn is_child_of(&self, mut h: u32, ancestor: u32) -> bool {
        while let Some(w) = self.windows.get(&h) {
            if w.parent == ancestor {
                return true;
            }
            h = w.parent;
        }
        false
    }

    /// Visible, and so are all its parents.
    fn shown(&self, mut h: u32) -> bool {
        while let Some(w) = self.windows.get(&h) {
            if !w.visible {
                return false;
            }
            if w.parent == 0 {
                return true;
            }
            h = w.parent;
        }
        false
    }

    /// Earliest timer due time, if any.
    pub fn next_timer(&self) -> Option<u64> {
        self.timers.values().map(|t| t.1).min()
    }

    pub fn has_work(&self, now: u64) -> bool {
        !self.queue.is_empty() || self.quit.is_some() || self.windows.iter().any(|(h, w)| w.invalid && self.shown(*h)) || self.next_timer().is_some_and(|t| t <= now)
    }

    // ------------------------------------------------------------ input

    fn window_at(&self, x: i32, y: i32) -> Option<u32> {
        self.z.iter().rev().copied().find(|h| {
            let w = &self.windows[h];
            w.visible && x >= w.x && y >= w.y && x < w.x + w.w && y < w.y + w.h
        })
    }

    /// Deepest visible child of `h` at screen point (x, y), or `h`.
    fn child_at(&self, h: u32, x: i32, y: i32) -> u32 {
        for (&c, w) in &self.windows {
            if w.parent == h && w.visible {
                let (ox, oy) = self.client_origin(h);
                let (cx, cy) = (x - ox, y - oy);
                if cx >= w.x && cy >= w.y && cx < w.x + w.w && cy < w.y + w.h {
                    return self.child_at(c, x, y);
                }
            }
        }
        h
    }

    fn lparam_at(&self, h: u32, x: i32, y: i32) -> u64 {
        let (ox, oy) = self.client_origin(h);
        let (cx, cy) = ((x - ox) as i16 as u16 as u64, (y - oy) as i16 as u16 as u64);
        cy << 16 | cx
    }

    /// Mouse state from the host (screen coordinates, button bits 1 = left, 2 = right).
    pub fn mouse_event(&mut self, x: i32, y: i32, buttons: u32) {
        let (old, pressed, released) = (self.buttons, buttons & !self.buttons, self.buttons & !buttons);
        self.mouse = (x, y);
        self.buttons = buttons;
        if let Some((h, dx, dy)) = self.drag {
            if buttons & 1 == 0 {
                self.drag = None;
            } else if let Some(w) = self.windows.get(&h) {
                let (nw, nh) = (w.w, w.h);
                self.move_window(h, x - dx, y - dy, nw, nh);
            }
            return;
        }
        let target = if self.capture != 0 && self.windows.contains_key(&self.capture) { Some(self.capture) } else { self.window_at(x, y) };
        let Some(top) = target else { return };
        if pressed != 0 && self.capture == 0 {
            // activate
            self.z.retain(|&h| h != top);
            self.z.push(top);
            self.focus = top;
            let w = &self.windows[&top];
            let (b, c) = w.chrome();
            if c > 0 && y < w.y + b + c && y >= w.y + b {
                // title bar: close box or drag
                if x >= w.x + w.w - b - 20 {
                    self.post(top, WM_CLOSE, 0, 0);
                } else if pressed & 1 != 0 {
                    self.drag = Some((top, x - w.x, y - w.y));
                }
                return;
            }
        }
        let h = if self.capture != 0 { self.capture } else { self.child_at(top, x, y) };
        let lp = self.lparam_at(h, x, y);
        let mk = (buttons & 1) as u64 | ((buttons & 2) as u64) << 0 & 2;
        if pressed & 1 != 0 {
            self.post(h, WM_LBUTTONDOWN, mk, lp);
        }
        if pressed & 2 != 0 {
            self.post(h, WM_RBUTTONDOWN, mk, lp);
        }
        if released & 1 != 0 {
            self.post(h, WM_LBUTTONUP, mk, lp);
        }
        if released & 2 != 0 {
            self.post(h, WM_RBUTTONUP, mk, lp);
        }
        if pressed == 0 && released == 0 && (old == buttons) {
            // coalesce mouse moves
            if let Some(m) = self.queue.iter_mut().rev().find(|m| m.msg == WM_MOUSEMOVE && m.hwnd == h) {
                m.lparam = lp;
                m.wparam = mk;
            } else {
                self.post(h, WM_MOUSEMOVE, mk, lp);
            }
        }
    }

    /// Key from the host: virtual-key code, down/up, and the character it types (0 if none).
    pub fn key_event(&mut self, vk: u32, down: bool, ch: u32) {
        self.keys[(vk & 255) as usize] = down;
        let h = if self.focus != 0 { self.focus } else { self.z.last().copied().unwrap_or(0) };
        if h == 0 {
            return;
        }
        self.post(h, if down { WM_KEYDOWN } else { WM_KEYUP }, vk as u64, if down { 1 } else { 0xc000_0001 });
        if down && ch != 0 {
            self.post(h, WM_CHAR, ch as u64, 1);
        }
    }

    pub fn set_capture(&mut self, h: u32) -> u32 {
        std::mem::replace(&mut self.capture, h)
    }

    // ------------------------------------------------------------ composing

    /// Compose the desktop image from all visible windows.
    pub fn compose(&mut self) {
        self.desktop.fill(DESKTOP_COLOR);
        let order = self.z.clone();
        for h in order {
            if !self.windows[&h].visible {
                continue;
            }
            let active = self.focus == h || self.is_child_of(self.focus, h);
            self.draw_frame(h, active);
            let (ox, oy) = self.client_origin(h);
            self.blit_window(h, ox, oy);
        }
    }

    fn draw_frame(&mut self, h: u32, active: bool) {
        let w = &self.windows[&h];
        let (b, c) = w.chrome();
        let (x, y, ww, hh) = (w.x, w.y, w.w, w.h);
        let title = w.title.clone();
        if b == 0 && c == 0 {
            return;
        }
        let d = &mut self.desktop;
        fill(d, DESK_W as i32, DESK_H as i32, x, y, x + ww, y + hh, FRAME_COLOR);
        // dark outer edge
        for (x0, y0, x1, y1) in [(x, y + hh - 1, x + ww, y + hh), (x + ww - 1, y, x + ww, y + hh)] {
            fill(d, DESK_W as i32, DESK_H as i32, x0, y0, x1, y1, 0xff40_4040);
        }
        if c > 0 {
            let cap = if active { CAPTION_ACTIVE } else { CAPTION_INACTIVE };
            fill(d, DESK_W as i32, DESK_H as i32, x + b, y + b, x + ww - b, y + b + c, cap);
            draw_text(d, DESK_W as i32, DESK_H as i32, x + b + 4, y + b + (c - 16) / 2, &title, 1, false, 0xffff_ffff, None, Some((x + b, x + ww - b - 22)));
            // close box with an "x" from the font
            let (bx, by) = (x + ww - b - 20, y + b + 3);
            fill(d, DESK_W as i32, DESK_H as i32, bx, by, bx + 16, by + 16, FRAME_COLOR);
            fill(d, DESK_W as i32, DESK_H as i32, bx + 15, by, bx + 16, by + 16, 0xff40_4040);
            fill(d, DESK_W as i32, DESK_H as i32, bx, by + 15, bx + 16, by + 16, 0xff40_4040);
            draw_text(d, DESK_W as i32, DESK_H as i32, bx + 4, by, "x", 1, true, 0xff00_0000, None, None);
        }
    }

    /// Copy a window's client surface (and its children) to the desktop.
    fn blit_window(&mut self, h: u32, sx: i32, sy: i32) {
        let w = &self.windows[&h];
        let (cw, ch) = w.client_size();
        // clip to the parent's client area for children
        let (clip_l, clip_t, clip_r, clip_b) = if w.parent != 0 {
            let (px, py) = self.client_origin(w.parent);
            let (pw, ph) = self.windows[&w.parent].client_size();
            (px, py, px + pw, py + ph)
        } else {
            (0, 0, DESK_W as i32, DESK_H as i32)
        };
        for yy in 0..ch {
            let dy = sy + yy;
            if dy < clip_t.max(0) || dy >= clip_b.min(DESK_H as i32) {
                continue;
            }
            for xx in 0..cw {
                let dx = sx + xx;
                if dx < clip_l.max(0) || dx >= clip_r.min(DESK_W as i32) {
                    continue;
                }
                self.desktop[dy as usize * DESK_W + dx as usize] = w.surface[(yy * cw + xx) as usize] | 0xff00_0000;
            }
        }
        let kids: Vec<u32> = self.windows.iter().filter(|(_, c)| c.parent == h && c.visible).map(|(k, _)| *k).collect();
        for k in kids {
            let c = &self.windows[&k];
            let (b, cap) = c.chrome();
            let (kx, ky) = (sx + c.x, sy + c.y);
            if b > 0 || cap > 0 {
                // simple border for framed children
                let (ww, hh) = (c.w, c.h);
                fill(&mut self.desktop, DESK_W as i32, DESK_H as i32, kx, ky, kx + ww, ky + hh, 0xff80_8080);
            }
            self.blit_window(k, kx + b, ky + b + cap);
        }
    }

    // ------------------------------------------------------------ GDI

    pub fn get_dc(&mut self, hwnd: u32) -> u32 {
        let target = if self.windows.contains_key(&hwnd) { Target::Window(hwnd) } else { Target::None };
        self.new_dc(target)
    }

    fn new_dc(&mut self, target: Target) -> u32 {
        self.next_obj += 4;
        let h = self.next_obj;
        self.dcs.insert(h, Dc { target, pen: 0x1007, brush: 0x1000, font: 0x100d, text: 0, bk: 0x00ff_ffff, opaque: true, pos: (0, 0) });
        h
    }

    pub fn release_dc(&mut self, hdc: u32) {
        self.dcs.remove(&hdc);
    }

    /// Pixels of a DC's target: (buffer, width, height).
    fn target_mut(&mut self, hdc: u32) -> Option<(&mut Vec<u32>, i32, i32)> {
        match self.dcs.get(&hdc)?.target {
            Target::Window(h) => {
                let w = self.windows.get_mut(&h)?;
                let (cw, ch) = w.client_size();
                Some((&mut w.surface, cw, ch))
            }
            Target::Bitmap(b) => match self.objs.get_mut(&b)? {
                Obj::Bitmap(bm) => Some((&mut bm.px, bm.w, bm.h)),
                _ => None,
            },
            Target::None => None,
        }
    }

    fn pen(&self, hdc: u32) -> Option<(u32, i32)> {
        match self.objs.get(&self.dcs.get(&hdc)?.pen)? {
            Obj::Pen { color, width, null: false } => Some((rgb(*color), (*width).max(1))),
            _ => None,
        }
    }

    fn brush_color(&self, b: u32) -> Option<u32> {
        if (1..=31).contains(&b) {
            return Some(rgb(sys_color(b - 1))); // (HBRUSH)(COLOR_xxx + 1)
        }
        match self.objs.get(&b)? {
            Obj::Brush { color, null: false } => Some(rgb(*color)),
            _ => None,
        }
    }

    fn font_scale(&self, hdc: u32) -> (i32, bool) {
        match self.dcs.get(&hdc).and_then(|d| self.objs.get(&d.font)) {
            Some(Obj::Font { height, weight }) => (((height.abs() + 8) / 16).max(1), *weight >= 600),
            _ => (1, false),
        }
    }

    fn sync_in(&mut self, g: &mut dyn Guest, bm: u32) {
        if let Some(Obj::Bitmap(b)) = self.objs.get_mut(&bm) {
            if let Some((va, bpp, top)) = b.dib {
                if let Some(data) = g.read(va, dib_size(b.w, b.h, bpp)) {
                    b.px = decode_dib(&data, b.w, b.h, bpp, top, &[]);
                }
            }
        }
    }

    fn sync_out(&mut self, g: &mut dyn Guest, bm: u32) {
        if let Some(Obj::Bitmap(b)) = self.objs.get(&bm) {
            if let Some((va, bpp, top)) = b.dib {
                let data = encode_dib(&b.px, b.w, b.h, bpp, top);
                g.write(va, &data);
            }
        }
    }

    fn dc_bitmap(&self, hdc: u32) -> Option<u32> {
        match self.dcs.get(&hdc)?.target {
            Target::Bitmap(b) => Some(b),
            _ => None,
        }
    }

    /// GDI call `op` with arguments `a` (see hzrt.c). Returns the result.
    pub fn gdi(&mut self, op: u32, a: &[u64], g: &mut dyn Guest) -> u64 {
        let i = |k: usize| a.get(k).copied().unwrap_or(0) as i64 as i32;
        let u = |k: usize| a.get(k).copied().unwrap_or(0);
        let hdc = u(0) as u32;
        // DIB sections: refresh from guest memory before drawing into them
        let target_bm = self.dc_bitmap(hdc);
        let draws = matches!(op, 9..=15 | 17 | 19 | 25..=30 | 32);
        if let (Some(b), true) = (target_bm, draws) {
            self.sync_in(g, b);
        }
        let r: u64 = match op {
            0 => {
                let k = u(0) as u32;
                if k < 20 { 0x1000 + k as u64 } else { 0 }
            }
            1 => self.new_obj(Obj::Pen { color: u(2) as u32, width: i(1), null: u(0) == 5 }) as u64,
            2 => self.new_obj(Obj::Brush { color: u(0) as u32, null: false }) as u64,
            3 => self.new_obj(Obj::Font { height: if i(0) == 0 { 16 } else { i(0) }, weight: i(1) }) as u64,
            4 => {
                // SelectObject
                let obj = u(1) as u32;
                let kind = self.objs.get(&obj).cloned();
                let Some(dc) = self.dcs.get_mut(&hdc) else { return 0 };
                match kind {
                    Some(Obj::Pen { .. }) => std::mem::replace(&mut dc.pen, obj) as u64,
                    Some(Obj::Brush { .. }) => std::mem::replace(&mut dc.brush, obj) as u64,
                    Some(Obj::Font { .. }) => std::mem::replace(&mut dc.font, obj) as u64,
                    Some(Obj::Bitmap(_)) => match std::mem::replace(&mut dc.target, Target::Bitmap(obj)) {
                        Target::Bitmap(old) => old as u64,
                        _ => 0x1fff,
                    },
                    None => 0,
                }
            }
            5 => {
                let h = u(0) as u32;
                (h >= 0x2000 && self.objs.remove(&h).is_some()) as u64
            }
            6 | 7 => {
                let Some(dc) = self.dcs.get_mut(&hdc) else { return u64::MAX };
                let slot = if op == 6 { &mut dc.text } else { &mut dc.bk };
                std::mem::replace(slot, u(1) as u32) as u64
            }
            8 => {
                let Some(dc) = self.dcs.get_mut(&hdc) else { return 0 };
                let old = if dc.opaque { 2 } else { 1 };
                dc.opaque = u(1) == 2;
                old
            }
            9 => {
                let Some(dc) = self.dcs.get_mut(&hdc) else { return 0 };
                let old = dc.pos;
                dc.pos = (i(1), i(2));
                if u(3) != 0 {
                    g.write(u(3), &[old.0.to_le_bytes(), old.1.to_le_bytes()].concat());
                }
                1
            }
            10 => {
                let Some(dc) = self.dcs.get(&hdc) else { return 0 };
                let (x0, y0) = dc.pos;
                let (x1, y1) = (i(1), i(2));
                if let Some((c, w)) = self.pen(hdc) {
                    if let Some((buf, bw, bh)) = self.target_mut(hdc) {
                        line(buf, bw, bh, x0, y0, x1, y1, c, w, false);
                    }
                }
                self.dcs.get_mut(&hdc).unwrap().pos = (x1, y1);
                1
            }
            11 | 12 => {
                let (l, t, r, b) = (i(1), i(2), i(3), i(4));
                let fillc = self.dcs.get(&hdc).and_then(|d| self.brush_color(d.brush));
                let pen = self.pen(hdc);
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                if op == 11 {
                    if let Some(c) = fillc {
                        fill(buf, bw, bh, l, t, r, b, c);
                    }
                    if let Some((c, w)) = pen {
                        for (x0, y0, x1, y1) in [(l, t, r, t + w), (l, b - w, r, b), (l, t, l + w, b), (r - w, t, r, b)] {
                            fill(buf, bw, bh, x0, y0, x1, y1, c);
                        }
                    }
                } else {
                    ellipse(buf, bw, bh, l, t, r, b, fillc, pen.map(|p| p.0));
                }
                1
            }
            13 | 14 => {
                // FillRect / FrameRect(hdc, rect*, brush)
                let Some(rc) = g.read(u(1), 16) else { return 0 };
                let r4 = |k: usize| i32::from_le_bytes(rc[k * 4..k * 4 + 4].try_into().unwrap());
                let Some(c) = self.brush_color(u(2) as u32) else { return 1 };
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                let (l, t, r, b) = (r4(0), r4(1), r4(2), r4(3));
                if op == 13 {
                    fill(buf, bw, bh, l, t, r, b, c);
                } else {
                    for (x0, y0, x1, y1) in [(l, t, r, t + 1), (l, b - 1, r, b), (l, t, l + 1, b), (r - 1, t, r, b)] {
                        fill(buf, bw, bh, x0, y0, x1, y1, c);
                    }
                }
                1
            }
            15 => {
                // TextOut(hdc, x, y, utf8, len)
                let text = String::from_utf8_lossy(&g.read(u(3), (u(4) as usize).min(4096)).unwrap_or_default()).into_owned();
                let (scale, bold) = self.font_scale(hdc);
                let Some(dc) = self.dcs.get(&hdc).cloned() else { return 0 };
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                draw_text(buf, bw, bh, i(1), i(2), &text, scale, bold, rgb(dc.text), dc.opaque.then(|| rgb(dc.bk)), None);
                1
            }
            17 => {
                // DrawText(hdc, utf8, len, rect*, format) -> height
                let text = String::from_utf8_lossy(&g.read(u(1), (u(2) as usize).min(65536)).unwrap_or_default()).into_owned();
                let Some(rc) = g.read(u(3), 16) else { return 0 };
                let r4 = |k: usize| i32::from_le_bytes(rc[k * 4..k * 4 + 4].try_into().unwrap());
                let (l, t, r, b) = (r4(0), r4(1), r4(2), r4(3));
                let fmt = u(4) as u32;
                let (scale, bold) = self.font_scale(hdc);
                let (cw, lh) = (8 * scale, 16 * scale);
                let mut text = text;
                if fmt & 0x800 == 0 {
                    text = text.replace("&&", "\u{1}").replace('&', "").replace('\u{1}', "&");
                }
                let lines: Vec<String> = if fmt & 0x20 != 0 {
                    vec![text.replace(['\r', '\n'], " ")]
                } else {
                    let mut out = Vec::new();
                    for para in text.split('\n') {
                        let para = para.trim_end_matches('\r');
                        if fmt & 0x10 != 0 && cw > 0 {
                            let max = ((r - l) / cw).max(1) as usize;
                            let mut cur = String::new();
                            for word in para.split(' ') {
                                if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > max {
                                    out.push(std::mem::take(&mut cur));
                                }
                                if !cur.is_empty() {
                                    cur.push(' ');
                                }
                                cur.push_str(word);
                            }
                            out.push(cur);
                        } else {
                            out.push(para.to_string());
                        }
                    }
                    out
                };
                let height = lh * lines.len() as i32;
                if fmt & 0x400 != 0 {
                    // DT_CALCRECT
                    let wmax = lines.iter().map(|s| s.chars().count() as i32 * cw).max().unwrap_or(0);
                    let mut out = rc.clone();
                    out[8..12].copy_from_slice(&(l + wmax).to_le_bytes());
                    out[12..16].copy_from_slice(&(t + height).to_le_bytes());
                    g.write(u(3), &out);
                    return height as u64;
                }
                let Some(dc) = self.dcs.get(&hdc).cloned() else { return 0 };
                let mut y = if fmt & 0x20 != 0 && fmt & 4 != 0 {
                    t + (b - t - lh) / 2
                } else if fmt & 0x20 != 0 && fmt & 8 != 0 {
                    b - lh
                } else {
                    t
                };
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                for s in &lines {
                    let wpx = s.chars().count() as i32 * cw;
                    let x = if fmt & 1 != 0 { l + (r - l - wpx) / 2 } else if fmt & 2 != 0 { r - wpx } else { l };
                    let clip = if fmt & 0x100 != 0 { None } else { Some((l, r)) };
                    draw_text(buf, bw, bh, x, y, s, scale, bold, rgb(dc.text), dc.opaque.then(|| rgb(dc.bk)), clip);
                    y += lh;
                }
                height as u64
            }
            18 => {
                // GetTextExtentPoint32(hdc, str, len, size*)
                let (scale, _) = self.font_scale(hdc);
                let n = String::from_utf8_lossy(&g.read(u(1), (u(2) as usize).min(65536)).unwrap_or_default()).chars().count() as i32;
                g.write(u(3), &[(n * 8 * scale).to_le_bytes(), (16 * scale).to_le_bytes()].concat());
                1
            }
            19 | 20 => {
                let (x, y) = (i(1), i(2));
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return u32::MAX as u64 };
                if x < 0 || y < 0 || x >= bw || y >= bh {
                    return u32::MAX as u64;
                }
                let p = &mut buf[(y * bw + x) as usize];
                if op == 19 {
                    *p = rgb(u(3) as u32);
                }
                colorref(*p) as u64
            }
            21 => self.new_dc(Target::Bitmap(0x1fff)) as u64,
            22 => {
                self.dcs.remove(&hdc);
                1
            }
            23 => {
                let (w, h) = (i(1).clamp(1, 4096), i(2).clamp(1, 4096));
                self.new_obj(Obj::Bitmap(Bitmap { w, h, px: vec![0xff00_0000; (w * h) as usize], dib: None })) as u64
            }
            24 => {
                // CreateDIBSection(hdc, BITMAPINFO*, bits_out*)
                let Some(hdr) = g.read(u(1), 40) else { return 0 };
                let w = i32::from_le_bytes(hdr[4..8].try_into().unwrap()).clamp(1, 4096);
                let hs = i32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let bpp = u16::from_le_bytes([hdr[14], hdr[15]]);
                if !matches!(bpp, 24 | 32) {
                    return 0;
                }
                let h = hs.unsigned_abs().clamp(1, 4096) as i32;
                let va = g.alloc(dib_size(w, h, bpp) as u64);
                if va == 0 {
                    return 0;
                }
                g.write(u(2), &va.to_le_bytes());
                self.new_obj(Obj::Bitmap(Bitmap { w, h, px: vec![0xff00_0000; (w * h) as usize], dib: Some((va, bpp, hs < 0)) })) as u64
            }
            25 | 26 => {
                // BitBlt(dst, x, y, w, h, src, sx, sy, rop) / StretchBlt(..., sw, sh, rop)
                let (x, y, w, h, src, sx, sy) = (i(1), i(2), i(3), i(4), u(5) as u32, i(6), i(7));
                let (sw, sh, rop) = if op == 26 { (i(8), i(9), u(10) as u32) } else { (w, h, u(8) as u32) };
                if let Some(b) = self.dc_bitmap(src) {
                    self.sync_in(g, b);
                }
                let srcpx: Option<(Vec<u32>, i32, i32)> = match self.dcs.get(&src).map(|d| d.target) {
                    Some(Target::Window(hw)) => self.windows.get(&hw).map(|win| {
                        let (cw, ch) = win.client_size();
                        (win.surface.clone(), cw, ch)
                    }),
                    Some(Target::Bitmap(b)) => match self.objs.get(&b) {
                        Some(Obj::Bitmap(bm)) => Some((bm.px.clone(), bm.w, bm.h)),
                        _ => None,
                    },
                    _ => None,
                };
                let pat = self.dcs.get(&hdc).and_then(|d| self.brush_color(d.brush)).unwrap_or(0xffff_ffff);
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                blit(buf, bw, bh, x, y, w, h, srcpx.as_ref().map(|(p, a, b)| (p.as_slice(), *a, *b)), sx, sy, sw, sh, rop, pat);
                1
            }
            27 => {
                // StretchDIBits(hdc, x, y, w, h, sx, sy, sw, sh, bits, bmi, usage, rop)
                let (x, y, w, h, sx, sy, sw, sh) = (i(1), i(2), i(3), i(4), i(5), i(6), i(7), i(8));
                let Some(hdr) = g.read(u(10), 40) else { return 0 };
                let bwid = i32::from_le_bytes(hdr[4..8].try_into().unwrap()).clamp(1, 4096);
                let bhs = i32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let bpp = u16::from_le_bytes([hdr[14], hdr[15]]);
                let bht = bhs.unsigned_abs().clamp(1, 4096) as i32;
                let hsize = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as u64;
                let comp = u32::from_le_bytes(hdr[16..20].try_into().unwrap());
                let pal = if bpp <= 8 { g.read(u(10) + hsize, 4 << bpp).unwrap_or_default() } else if bpp == 16 && comp == 3 { g.read(u(10) + hsize, 12).unwrap_or_default() } else { Vec::new() };
                let Some(data) = g.read(u(9), dib_size(bwid, bht, bpp)) else { return 0 };
                let px = decode_dib(&data, bwid, bht, bpp, bhs < 0, &pal);
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                blit(buf, bw, bh, x, y, w, h, Some((&px, bwid, bht)), sx, sy, sw, sh, u(12) as u32, 0);
                h as u64
            }
            29 | 30 => {
                // Polygon / Polyline(hdc, POINT*, n)
                let n = (u(2) as usize).min(4096);
                let Some(raw) = g.read(u(1), n * 8) else { return 0 };
                let pts: Vec<(i32, i32)> = raw.chunks(8).map(|c| (i32::from_le_bytes(c[..4].try_into().unwrap()), i32::from_le_bytes(c[4..].try_into().unwrap()))).collect();
                let fillc = if op == 29 { self.dcs.get(&hdc).and_then(|d| self.brush_color(d.brush)) } else { None };
                let pen = self.pen(hdc);
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                if let Some(c) = fillc {
                    fill_polygon(buf, bw, bh, &pts, c);
                }
                if let Some((c, w)) = pen {
                    for k in 0..pts.len().saturating_sub(1) {
                        line(buf, bw, bh, pts[k].0, pts[k].1, pts[k + 1].0, pts[k + 1].1, c, w, false);
                    }
                    if op == 29 && pts.len() > 2 {
                        let (a, b) = (pts[pts.len() - 1], pts[0]);
                        line(buf, bw, bh, a.0, a.1, b.0, b.1, c, w, false);
                    }
                }
                1
            }
            31 => {
                // GetTextMetrics(hdc, TEXTMETRICA*)
                let (scale, bold) = self.font_scale(hdc);
                let mut tm = vec![0u8; 56];
                let put = |tm: &mut Vec<u8>, o: usize, v: i32| tm[o..o + 4].copy_from_slice(&v.to_le_bytes());
                put(&mut tm, 0, 16 * scale); // height
                put(&mut tm, 4, 12 * scale); // ascent
                put(&mut tm, 8, 4 * scale); // descent
                put(&mut tm, 20, 8 * scale); // average width
                put(&mut tm, 24, 8 * scale); // max width
                put(&mut tm, 28, if bold { 700 } else { 400 });
                g.write(u(1), &tm);
                1
            }
            32 => {
                // PatBlt(hdc, x, y, w, h, rop)
                let pat = self.dcs.get(&hdc).and_then(|d| self.brush_color(d.brush)).unwrap_or(0xffff_ffff);
                let Some((buf, bw, bh)) = self.target_mut(hdc) else { return 0 };
                blit(buf, bw, bh, i(1), i(2), i(3), i(4), None, 0, 0, i(3), i(4), u(5) as u32, pat);
                1
            }
            33 => {
                // GetObject(obj, size, buf) for bitmaps
                let Some(Obj::Bitmap(b)) = self.objs.get(&(u(0) as u32)) else { return 0 };
                let mut out = vec![0u8; 32];
                out[4..8].copy_from_slice(&b.w.to_le_bytes());
                out[8..12].copy_from_slice(&b.h.to_le_bytes());
                out[12..16].copy_from_slice(&(b.w * 4).to_le_bytes());
                out[16..18].copy_from_slice(&1u16.to_le_bytes());
                out[18..20].copy_from_slice(&32u16.to_le_bytes());
                if let Some((va, _, _)) = b.dib {
                    out[24..32].copy_from_slice(&va.to_le_bytes());
                }
                let n = (u(1) as usize).min(32);
                g.write(u(2), &out[..n]);
                n as u64
            }
            34 => match u(1) {
                8 => DESK_W as u64,
                10 => DESK_H as u64,
                12 => 32,
                14 => 1,
                24 => u32::MAX as u64,
                88 | 90 => 96,
                _ => 0,
            },
            _ => 0,
        };
        if let (Some(b), true) = (target_bm, draws) {
            self.sync_out(g, b);
        }
        r
    }
}

// ---------------------------------------------------------------- drawing

pub fn fill(buf: &mut [u32], bw: i32, bh: i32, l: i32, t: i32, r: i32, b: i32, c: u32) {
    let (l, t, r, b) = (l.max(0), t.max(0), r.min(bw), b.min(bh));
    for y in t..b {
        let row = (y * bw) as usize;
        for x in l..r {
            buf[row + x as usize] = c;
        }
    }
}

fn plot(buf: &mut [u32], bw: i32, bh: i32, x: i32, y: i32, c: u32) {
    if x >= 0 && y >= 0 && x < bw && y < bh {
        buf[(y * bw + x) as usize] = c;
    }
}

/// Bresenham line; like GDI, the end point is not drawn (unless `last`).
#[allow(clippy::too_many_arguments)]
pub fn line(buf: &mut [u32], bw: i32, bh: i32, x0: i32, y0: i32, x1: i32, y1: i32, c: u32, w: i32, last: bool) {
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y, mut err) = (x0, y0, dx + dy);
    let half = (w - 1) / 2;
    loop {
        if x == x1 && y == y1 && !last {
            break;
        }
        if w <= 1 {
            plot(buf, bw, bh, x, y, c);
        } else {
            fill(buf, bw, bh, x - half, y - half, x - half + w, y - half + w, c);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ellipse(buf: &mut [u32], bw: i32, bh: i32, l: i32, t: i32, r: i32, b: i32, fillc: Option<u32>, pen: Option<u32>) {
    let (cx, cy) = ((l + r - 1) as f64 / 2.0, (t + b - 1) as f64 / 2.0);
    let (rx, ry) = ((r - l) as f64 / 2.0, (b - t) as f64 / 2.0);
    if rx <= 0.0 || ry <= 0.0 {
        return;
    }
    let mut spans = Vec::new();
    for y in t..b {
        let dy = (y as f64 - cy) / ry;
        let k = 1.0 - dy * dy;
        if k < 0.0 {
            continue;
        }
        let half = rx * k.sqrt();
        let (x0, x1) = ((cx - half).round() as i32, (cx + half).round() as i32);
        spans.push((y, x0, x1));
    }
    if let Some(c) = fillc {
        for &(y, x0, x1) in &spans {
            fill(buf, bw, bh, x0, y, x1 + 1, y + 1, c);
        }
    }
    if let Some(c) = pen {
        for (i, &(y, x0, x1)) in spans.iter().enumerate() {
            // outline: span ends, widened to meet the neighbouring spans
            let (p0, p1) = if i > 0 { (spans[i - 1].1, spans[i - 1].2) } else { (x0, x1) };
            let (n0, n1) = if i + 1 < spans.len() { (spans[i + 1].1, spans[i + 1].2) } else { (x0, x1) };
            let edge_l = x0.min(p0.max(x0)).max(x0);
            let (ll, lr) = (x0, (p0.min(n0)).max(x0 + 1).min(x1 + 1));
            let (rl, rr) = ((p1.max(n1)).min(x1).max(x0), x1 + 1);
            let _ = edge_l;
            fill(buf, bw, bh, ll, y, lr, y + 1, c);
            fill(buf, bw, bh, rl, y, rr, y + 1, c);
            if i == 0 || i + 1 == spans.len() {
                fill(buf, bw, bh, x0, y, x1 + 1, y + 1, c);
            }
        }
    }
}

fn fill_polygon(buf: &mut [u32], bw: i32, bh: i32, pts: &[(i32, i32)], c: u32) {
    if pts.len() < 3 {
        return;
    }
    let (ymin, ymax) = (pts.iter().map(|p| p.1).min().unwrap().max(0), pts.iter().map(|p| p.1).max().unwrap().min(bh));
    for y in ymin..ymax {
        let fy = y as f64 + 0.5;
        let mut xs = Vec::new();
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            let (y0, y1) = (a.1 as f64, b.1 as f64);
            if (y0 <= fy && fy < y1) || (y1 <= fy && fy < y0) {
                xs.push(a.0 as f64 + (fy - y0) / (y1 - y0) * (b.0 - a.0) as f64);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for p in xs.chunks(2) {
            if p.len() == 2 {
                fill(buf, bw, bh, (p[0] + 0.5).floor() as i32, y, (p[1] + 0.5).floor() as i32, y + 1, c);
            }
        }
    }
}

/// Text with the built-in font, scaled by an integer factor.
#[allow(clippy::too_many_arguments)]
pub fn draw_text(buf: &mut [u32], bw: i32, bh: i32, x: i32, y: i32, s: &str, scale: i32, bold: bool, color: u32, bg: Option<u32>, clip: Option<(i32, i32)>) {
    let mut cx = x;
    for ch in s.chars() {
        let code = ch as u32;
        let g = if (32..=255).contains(&code) { &font::GLYPHS[(code - 32) as usize] } else { &font::GLYPHS[('?' as u32 - 32) as usize] };
        let (cw, chh) = (font::W as i32 * scale, font::H as i32 * scale);
        let in_clip = |px: i32| clip.is_none_or(|(l, r)| px >= l && px < r);
        if let Some(b) = bg {
            for yy in 0..chh {
                for xx in 0..cw {
                    if in_clip(cx + xx) {
                        plot(buf, bw, bh, cx + xx, y + yy, b);
                    }
                }
            }
        }
        for (row, bits) in g.iter().enumerate() {
            for col in 0..8 {
                let on = bits & (0x80 >> col) != 0 || (bold && col > 0 && bits & (0x80 >> (col - 1)) != 0);
                if on {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + col * scale + sx;
                            if in_clip(px) {
                                plot(buf, bw, bh, px, y + row as i32 * scale + sy, color);
                            }
                        }
                    }
                }
            }
        }
        cx += cw;
    }
}

#[allow(clippy::too_many_arguments)]
fn blit(dst: &mut [u32], dw: i32, dh: i32, x: i32, y: i32, w: i32, h: i32, src: Option<(&[u32], i32, i32)>, sx: i32, sy: i32, sw: i32, sh: i32, rop: u32, pat: u32) {
    if w == 0 || h == 0 {
        return;
    }
    let (aw, ah) = (w.abs(), h.abs());
    for yy in 0..ah {
        let dy = y + yy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for xx in 0..aw {
            let dx = x + xx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let s = src.map(|(p, pw, ph)| {
                let fx = if w < 0 { aw - 1 - xx } else { xx };
                let fy = if h < 0 { ah - 1 - yy } else { yy };
                let px = sx + (fx as i64 * sw as i64 / aw as i64) as i32;
                let py = sy + (fy as i64 * sh as i64 / ah as i64) as i32;
                if px >= 0 && py >= 0 && px < pw && py < ph { p[(py * pw + px) as usize] } else { 0xff00_0000 }
            });
            let d = &mut dst[(dy * dw + dx) as usize];
            let sv = s.unwrap_or(0);
            *d = 0xff00_0000
                | 0x00ff_ffff
                    & match rop {
                        0x00cc_0020 => sv,
                        0x00ee_0086 => *d | sv,
                        0x0088_00c6 => *d & sv,
                        0x0066_0046 => *d ^ sv,
                        0x0044_0328 => sv & !*d,
                        0x0033_0008 => !sv,
                        0x0000_0042 => 0,
                        0x00ff_0062 => 0xffff_ffff,
                        0x00f0_0021 => pat,
                        0x005a_0049 => *d ^ pat,
                        0x0055_0009 => !*d,
                        _ => sv,
                    };
        }
    }
}

pub fn dib_size(w: i32, h: i32, bpp: u16) -> usize {
    (((w as usize * bpp as usize + 31) / 32) * 4) * h as usize
}

fn decode_dib(data: &[u8], w: i32, h: i32, bpp: u16, top_down: bool, pal: &[u8]) -> Vec<u32> {
    let stride = ((w as usize * bpp as usize + 31) / 32) * 4;
    let mut px = vec![0xff00_0000; (w * h) as usize];
    for y in 0..h as usize {
        let src_row = if top_down { y } else { h as usize - 1 - y };
        let row = &data[(src_row * stride).min(data.len())..((src_row + 1) * stride).min(data.len())];
        for x in 0..w as usize {
            let v = match bpp {
                32 => row.get(x * 4..x * 4 + 3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0])),
                24 => row.get(x * 3..x * 3 + 3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0])),
                8 => row.get(x).and_then(|&i| pal.get(i as usize * 4..i as usize * 4 + 3)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0])),
                16 => row.get(x * 2..x * 2 + 2).map(|b| {
                    let v = u16::from_le_bytes([b[0], b[1]]) as u32;
                    // BI_BITFIELDS 5-6-5 (red mask 0xf800) or the default 5-5-5
                    let (r, g, bl) = if pal.get(0..2) == Some(&[0x00, 0xf8]) { (v >> 11 & 31, v >> 5 & 63, v & 31) } else { (v >> 10 & 31, (v >> 5 & 31) << 1 | 1, v & 31) };
                    (r * 255 / 31) << 16 | (g * 255 / 63) << 8 | bl * 255 / 31
                }),
                _ => None,
            };
            px[y * w as usize + x] = 0xff00_0000 | v.unwrap_or(0);
        }
    }
    px
}

fn encode_dib(px: &[u32], w: i32, h: i32, bpp: u16, top_down: bool) -> Vec<u8> {
    let stride = ((w as usize * bpp as usize + 31) / 32) * 4;
    let mut out = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        let dst_row = if top_down { y } else { h as usize - 1 - y };
        for x in 0..w as usize {
            let v = px[y * w as usize + x].to_le_bytes();
            let o = dst_row * stride + x * (bpp as usize / 8);
            out[o..o + 3].copy_from_slice(&v[..3]);
            if bpp == 32 {
                out[o + 3] = 0;
            }
        }
    }
    out
}

/// Windows virtual-key code to DirectInput key code (scan code set 1).
pub fn vk_to_dik(vk: u32) -> u8 {
    const ROW: &[(u8, &[u8])] = &[(0x10, b"QWERTYUIOP"), (0x1e, b"ASDFGHJKL"), (0x2c, b"ZXCVBNM")];
    for (base, keys) in ROW {
        if let Some(i) = keys.iter().position(|&c| c as u32 == vk) {
            return base + i as u8;
        }
    }
    match vk {
        0x31..=0x39 => (vk - 0x31 + 2) as u8,
        0x30 => 0x0b,
        0x70..=0x79 => (vk - 0x70 + 0x3b) as u8,
        0x7a => 0x57,
        0x7b => 0x58,
        0x60 => 0x52,
        0x61..=0x63 => [0x4f, 0x50, 0x51][(vk - 0x61) as usize],
        0x64..=0x66 => [0x4b, 0x4c, 0x4d][(vk - 0x64) as usize],
        0x67..=0x69 => [0x47, 0x48, 0x49][(vk - 0x67) as usize],
        0x6a => 0x37,
        0x6b => 0x4e,
        0x6d => 0x4a,
        0x6e => 0x53,
        0x6f => 0xb5,
        0x1b => 0x01,
        0x08 => 0x0e,
        0x09 => 0x0f,
        0x0d => 0x1c,
        0x20 => 0x39,
        0x14 => 0x3a,
        0x10 | 0xa0 => 0x2a,
        0xa1 => 0x36,
        0x11 | 0xa2 => 0x1d,
        0xa3 => 0x9d,
        0x12 | 0xa4 => 0x38,
        0xa5 => 0xb8,
        0x26 => 0xc8,
        0x25 => 0xcb,
        0x27 => 0xcd,
        0x28 => 0xd0,
        0x24 => 0xc7,
        0x23 => 0xcf,
        0x21 => 0xc9,
        0x22 => 0xd1,
        0x2d => 0xd2,
        0x2e => 0xd3,
        0x5b => 0xdb,
        0xba => 0x27,
        0xbb => 0x0d,
        0xbc => 0x33,
        0xbd => 0x0c,
        0xbe => 0x34,
        0xbf => 0x35,
        0xc0 => 0x29,
        0xdb => 0x1a,
        0xdc => 0x2b,
        0xdd => 0x1b,
        0xde => 0x28,
        _ => 0,
    }
}
