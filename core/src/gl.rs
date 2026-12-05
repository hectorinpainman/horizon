//! OpenGL forwarding (Windows level 4): opengl32.dll packs each call into a
//! packet (hypercall 120); the host copies the memory it reads or writes
//! out of the guest and hands the call to the page's WebGL2 (`hz_gl`, a
//! WebAssembly import). Natively a small recorder stands in, for tests.

/// A call as the page sees it: `[id, n, a[16], ptr[4], len[4], out bits, blobs]`
/// (all u64), with blob pointers in host memory.
pub const PACKET_WORDS: usize = 28;
/// Presenting a frame: a[0], a[1] = window client size.
pub const OP_PRESENT: u64 = 0xffff_0000;
/// The context became current for a window of this client size (0x0: none).
pub const OP_ATTACH: u64 = 0xffff_0001;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "horizon")]
extern "C" {
    fn hz_gl(packet: *const u64) -> u32;
}

/// Hand one call to the backend.
pub fn call(packet: &[u64; PACKET_WORDS], rec: &mut Recorder) -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = rec;
        unsafe { hz_gl(packet.as_ptr()) as u64 }
    }
    #[cfg(not(target_arch = "wasm32"))]
    rec.call(packet)
}

/// Native stand-in: logs calls and answers like a working driver would
/// (names count up, compiles and links succeed, framebuffers complete).
#[derive(Default)]
pub struct Recorder {
    pub log: Vec<String>,
    next: u32,
}

impl Recorder {
    pub fn call(&mut self, p: &[u64; PACKET_WORDS]) -> u64 {
        let id = p[0];
        let name = match id {
            OP_PRESENT => "present",
            OP_ATTACH => "attach",
            _ => crate::glnames::GL_NAMES.get(id as usize).copied().unwrap_or("?"),
        };
        let n = (p[1] as usize).min(16);
        self.log.push(format!("{name}({})", p[2..2 + n].iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(",")));
        let blob = |k: usize| -> Option<&mut [u8]> {
            let (ptr, len) = (p[18 + k], p[22 + k]);
            (ptr != 0 && len != 0).then(|| unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, len as usize) })
        };
        match name {
            "glGenBuffers" | "glGenTextures" | "glGenVertexArrays" | "glGenFramebuffers" | "glGenRenderbuffers" => {
                if let Some(b) = blob(0) {
                    for c in b.chunks_mut(4) {
                        self.next += 1;
                        c.copy_from_slice(&self.next.to_le_bytes());
                    }
                }
                0
            }
            "glCreateShader" | "glCreateProgram" => {
                self.next += 1;
                self.next as u64
            }
            "glGetShaderiv" | "glGetProgramiv" => {
                if let Some(b) = blob(0) {
                    b.copy_from_slice(&1u32.to_le_bytes());
                }
                0
            }
            "glCheckFramebufferStatus" => 0x8cd5,
            "glGetUniformLocation" | "glGetAttribLocation" => 0,
            _ => 0,
        }
    }
}
