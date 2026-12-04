//! HorizonGPU (Milestone 4): the virtual graphics card.
//!
//! Guest code writes a command list to memory and rings the doorbell (port
//! 0x401). The core validates it and keeps the GPU state: buffers, textures
//! and the draw list of the last presented frame. The host draws that state
//! with WebGPU, WebGL2, or the software renderer below, which is also the
//! reference the other two are tested against.
//!
//! Addresses in commands are virtual addresses in the address space that
//! rang the doorbell (the GPU shares the CPU's page tables).
//!
//! Command words (u32, little endian):
//!
//! | op | words | meaning |
//! |----|-------|---------|
//! | 0  | -     | end of list |
//! | 1  | id, bytes, addr lo, addr hi | create/replace vertex or index buffer |
//! | 2  | id, w, h, addr lo, addr hi  | create/replace RGBA8 texture |
//! | 3  | rgba  | clear colour (and depth to 1) |
//! | 4  | vb, ib, count, tex, m[16]   | draw `count` indices (u16) as triangles, textured with `tex` (0 = none), transformed by the row-major 4x4 matrix `m` (16.16 fixed point) |
//! | 5  | -     | present: the frame built so far becomes the visible one |
//! | 6  | id    | delete buffer |
//! | 7  | id    | delete texture |
//!
//! Vertices are 24 bytes: x, y, z, u, v (i32 16.16 fixed point) and an RGBA8
//! colour. Clip space follows Direct3D: visible z/w is 0..1, y points up.
//! Colours and texels are bytes R, G, B, A in memory.

use std::collections::BTreeMap;

pub const VERTEX_BYTES: usize = 24;
pub const MAX_BUFFER: usize = 4 << 20;
pub const MAX_TEXTURE: u32 = 1024;
pub const MAX_DRAWS: usize = 4096;

pub const ERR_NONE: u32 = 0;
pub const ERR_BAD_COMMAND: u32 = 1;
pub const ERR_TOO_LARGE: u32 = 2;
pub const ERR_BAD_ADDRESS: u32 = 3;
pub const ERR_TOO_MANY_DRAWS: u32 = 4;

pub struct Buffer {
    pub data: Vec<u8>,
    pub version: u32,
}

pub struct Texture {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Clear { rgba: u32 },
    Mesh { vb: u32, ib: u32, count: u32, tex: u32, mvp: [f32; 16] },
}

#[derive(Default)]
pub struct Gpu {
    pub buffers: BTreeMap<u32, Buffer>,
    pub textures: BTreeMap<u32, Texture>,
    building: Vec<Draw>,
    /// Draw list of the last presented frame.
    pub frame: Vec<Draw>,
    pub frames: u64,
    pub error: u32,
    version: u32,
}

impl Gpu {
    /// Run a command list. `read(addr, len)` reads guest memory.
    pub fn submit(&mut self, cmd: &[u8], read: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>) -> u32 {
        let words: Vec<u32> = cmd.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let mut i = 0;
        let arg = |i: usize, n: usize| words.get(i + 1..i + 1 + n);
        self.error = ERR_NONE;
        while i < words.len() {
            let (used, err) = match words[i] {
                0 => break,
                1 => match arg(i, 4) {
                    Some(a) => {
                        let (id, len, addr) = (a[0], a[1] as usize, a[2] as u64 | (a[3] as u64) << 32);
                        if len > MAX_BUFFER {
                            (4, ERR_TOO_LARGE)
                        } else if let Some(data) = read(addr, len) {
                            self.version += 1;
                            self.buffers.insert(id, Buffer { data, version: self.version });
                            (4, ERR_NONE)
                        } else {
                            (4, ERR_BAD_ADDRESS)
                        }
                    }
                    None => (0, ERR_BAD_COMMAND),
                },
                2 => match arg(i, 5) {
                    Some(a) => {
                        let (id, w, h, addr) = (a[0], a[1], a[2], a[3] as u64 | (a[4] as u64) << 32);
                        if w == 0 || h == 0 || w > MAX_TEXTURE || h > MAX_TEXTURE {
                            (5, ERR_TOO_LARGE)
                        } else if let Some(data) = read(addr, (w * h * 4) as usize) {
                            self.version += 1;
                            self.textures.insert(id, Texture { w, h, data, version: self.version });
                            (5, ERR_NONE)
                        } else {
                            (5, ERR_BAD_ADDRESS)
                        }
                    }
                    None => (0, ERR_BAD_COMMAND),
                },
                3 => match arg(i, 1) {
                    Some(a) => self.push(Draw::Clear { rgba: a[0] }, 1),
                    None => (0, ERR_BAD_COMMAND),
                },
                4 => match arg(i, 20) {
                    Some(a) => {
                        let mut mvp = [0f32; 16];
                        for (k, m) in mvp.iter_mut().enumerate() {
                            *m = a[4 + k] as i32 as f32 / 65536.0;
                        }
                        self.push(Draw::Mesh { vb: a[0], ib: a[1], count: a[2], tex: a[3], mvp }, 20)
                    }
                    None => (0, ERR_BAD_COMMAND),
                },
                5 => {
                    self.frame = std::mem::take(&mut self.building);
                    self.frames += 1;
                    (0, ERR_NONE)
                }
                6 | 7 => match arg(i, 1) {
                    Some(a) => {
                        if words[i] == 6 {
                            self.buffers.remove(&a[0]);
                        } else {
                            self.textures.remove(&a[0]);
                        }
                        (1, ERR_NONE)
                    }
                    None => (0, ERR_BAD_COMMAND),
                },
                _ => (0, ERR_BAD_COMMAND),
            };
            if err != ERR_NONE {
                self.error = err;
                if err == ERR_BAD_COMMAND {
                    break;
                }
            }
            i += 1 + used;
        }
        self.error
    }

    fn push(&mut self, d: Draw, used: usize) -> (usize, u32) {
        if self.building.len() >= MAX_DRAWS {
            return (used, ERR_TOO_MANY_DRAWS);
        }
        self.building.push(d);
        (used, ERR_NONE)
    }

    /// Describe the visible state for the host renderers (see web/gpu.js).
    /// Pointers refer to this module's memory and stay valid until the next
    /// command list is submitted.
    pub fn snapshot(&self) -> Vec<u32> {
        let mut s = vec![0x5550_4748, self.frames as u32, self.buffers.len() as u32];
        for (id, b) in &self.buffers {
            s.extend([*id, b.version, b.data.as_ptr() as usize as u32, b.data.len() as u32]);
        }
        s.push(self.textures.len() as u32);
        for (id, t) in &self.textures {
            s.extend([*id, t.version, t.data.as_ptr() as usize as u32, t.w, t.h]);
        }
        s.push(self.frame.len() as u32);
        for d in &self.frame {
            match d {
                Draw::Clear { rgba } => s.extend([3, *rgba]),
                Draw::Mesh { vb, ib, count, tex, mvp } => {
                    s.extend([4, *vb, *ib, *count, *tex]);
                    s.extend(mvp.iter().map(|f| f.to_bits()));
                }
            }
        }
        s
    }

    /// Software renderer: draw the visible frame into a w x h RGBA image.
    pub fn render(&self, w: u32, h: u32) -> Vec<u8> {
        let (w, h) = (w as usize, h as usize);
        let mut color = vec![0u8; w * h * 4];
        let mut depth = vec![1f32; w * h];
        for d in &self.frame {
            match d {
                Draw::Clear { rgba } => {
                    let c = rgba.to_le_bytes();
                    for px in color.chunks_exact_mut(4) {
                        px.copy_from_slice(&c);
                    }
                    depth.fill(1.0);
                }
                Draw::Mesh { vb, ib, count, tex, mvp } => {
                    let (Some(vb), Some(ib)) = (self.buffers.get(vb), self.buffers.get(ib)) else { continue };
                    let tex = self.textures.get(tex);
                    let nv = vb.data.len() / VERTEX_BYTES;
                    let idx = |k: usize| ib.data.get(k * 2..k * 2 + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
                    for t in 0..(*count as usize / 3) {
                        let tri: Option<Vec<Vtx>> = (0..3)
                            .map(|k| idx(t * 3 + k).filter(|&i| i < nv).map(|i| Vtx::load(&vb.data[i * VERTEX_BYTES..], mvp, w, h)))
                            .collect();
                        if let Some(tri) = tri {
                            raster(&tri, tex, w, h, &mut color, &mut depth);
                        }
                    }
                }
            }
        }
        color
    }
}

/// A vertex after transformation: screen position, depth, 1/w and
/// attributes divided by w (for perspective-correct interpolation).
#[derive(Clone, Copy)]
struct Vtx {
    sx: f32,
    sy: f32,
    z: f32,
    iw: f32,
    attr: [f32; 6], // u, v, r, g, b, a  (each / w)
    ok: bool,
}

impl Vtx {
    fn load(b: &[u8], m: &[f32; 16], w: usize, h: usize) -> Vtx {
        let f = |o: usize| i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f32 / 65536.0;
        let (x, y, z, u, v) = (f(0), f(4), f(8), f(12), f(16));
        let c = [b[20], b[21], b[22], b[23]].map(|c| c as f32 / 255.0);
        let row = |r: usize| m[r * 4] * x + m[r * 4 + 1] * y + m[r * 4 + 2] * z + m[r * 4 + 3];
        let (cx, cy, cz, cw) = (row(0), row(1), row(2), row(3));
        let iw = 1.0 / cw;
        Vtx {
            sx: (cx * iw * 0.5 + 0.5) * w as f32,
            sy: (0.5 - cy * iw * 0.5) * h as f32,
            z: cz * iw,
            iw,
            attr: [u * iw, v * iw, c[0] * iw, c[1] * iw, c[2] * iw, c[3] * iw],
            ok: cw > 1e-6,
        }
    }
}

fn edge(a: &Vtx, b: &Vtx, x: f32, y: f32) -> f32 {
    (b.sx - a.sx) * (y - a.sy) - (b.sy - a.sy) * (x - a.sx)
}

/// Top-left fill rule (as GPUs use), for a triangle with positive area in
/// this edge function's orientation.
fn top_left(a: &Vtx, b: &Vtx) -> bool {
    let (dx, dy) = (b.sx - a.sx, b.sy - a.sy);
    (dy == 0.0 && dx < 0.0) || dy > 0.0
}

fn raster(t: &[Vtx], tex: Option<&Texture>, w: usize, h: usize, color: &mut [u8], depth: &mut [f32]) {
    // triangles reaching behind the camera are skipped (no near clipping)
    if t.iter().any(|v| !v.ok) {
        return;
    }
    let (mut a, b, mut c) = (t[0], t[1], t[2]);
    let mut area = edge(&a, &b, c.sx, c.sy);
    if area == 0.0 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut a, &mut c);
        area = -area;
    }
    let minx = a.sx.min(b.sx).min(c.sx).floor().max(0.0) as usize;
    let maxx = (a.sx.max(b.sx).max(c.sx).ceil() as isize).clamp(0, w as isize) as usize;
    let miny = a.sy.min(b.sy).min(c.sy).floor().max(0.0) as usize;
    let maxy = (a.sy.max(b.sy).max(c.sy).ceil() as isize).clamp(0, h as isize) as usize;
    let (tl0, tl1, tl2) = (top_left(&b, &c), top_left(&c, &a), top_left(&a, &b));
    for py in miny..maxy {
        for px in minx..maxx {
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            let (w0, w1, w2) = (edge(&b, &c, x, y), edge(&c, &a, x, y), edge(&a, &b, x, y));
            let inside = |e: f32, tl: bool| e > 0.0 || (e == 0.0 && tl);
            if !(inside(w0, tl0) && inside(w1, tl1) && inside(w2, tl2)) {
                continue;
            }
            let (l0, l1, l2) = (w0 / area, w1 / area, w2 / area);
            let z = l0 * a.z + l1 * b.z + l2 * c.z;
            let i = py * w + px;
            if !(0.0..=1.0).contains(&z) || z >= depth[i] {
                continue;
            }
            let iw = l0 * a.iw + l1 * b.iw + l2 * c.iw;
            let at = |k: usize| (l0 * a.attr[k] + l1 * b.attr[k] + l2 * c.attr[k]) / iw;
            let mut rgba = [at(2), at(3), at(4), at(5)];
            if let Some(t) = tex {
                let (u, v) = (at(0), at(1));
                let tx = (((u - u.floor()) * t.w as f32) as usize).min(t.w as usize - 1);
                let ty = (((v - v.floor()) * t.h as f32) as usize).min(t.h as usize - 1);
                let o = (ty * t.w as usize + tx) * 4;
                for (k, ch) in rgba.iter_mut().enumerate() {
                    *ch *= t.data[o + k] as f32 / 255.0;
                }
            }
            depth[i] = z;
            for (k, ch) in rgba.iter().enumerate() {
                color[i * 4 + k] = (ch.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}
