// HORIZON browser runtime: loads the core and runs guest code, using the
// WebAssembly block translator (JIT) for hot code and the interpreter for
// everything else. Shared by index.html and test.mjs.

export const STATUS = ['running', 'halted', 'page fault', 'invalid opcode', 'divide error', 'general protection fault', 'waiting for input', 'triple fault'];
export const WAITING = 6;
export const REG_NAMES = ['rax', 'rcx', 'rdx', 'rbx', 'rsp', 'rbp', 'rsi', 'rdi', 'r8', 'r9', 'r10', 'r11', 'r12', 'r13', 'r14', 'r15'];

// OpenGL calls from Windows programs go to whatever handler the page sets
// (see glhost.js); without one they do nothing.
let glHandler = () => 0;
export function setGLHandler(f) { glHandler = f; }

export async function loadCore(source) {
  const bytes = source instanceof ArrayBuffer || ArrayBuffer.isView(source) ? source : await (await fetch(source)).arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, { horizon: { hz_gl: p => glHandler(p) } });
  return instance.exports;
}

export class Machine {
  constructor(ex, { ram = 4 << 20, jit = true, loopBudget = 1_000_000 } = {}) {
    this.ex = ex;
    this.ram = ram;
    this.jit = jit;
    this.loopBudget = loopBudget;
    this.clock = false;
    this.reset();
  }

  reset() {
    this.ptr = this.ex.hz_init(this.ram);
    this.fns = [];
    this.gen = this.ex.hz_code_gen();
    this.stats = { blocks: 0, calls: 0, compileMs: 0, flushes: 0, rejected: 0 };
    this.output = '';
  }

  /** Boot from a HORIZON disk image (see tools/mkdisk.py). */
  boot(disk) {
    const ptr = this.ex.hz_disk_alloc(disk.length);
    new Uint8Array(this.ex.memory.buffer, ptr, disk.length).set(disk);
    if (this.ex.hz_boot() !== 0) throw new Error('not a bootable HORIZON disk');
    this.fns = [];
    this.gen = this.ex.hz_code_gen();
  }

  /** Start a Windows x64 program (an .exe file's bytes). Throws with the
   *  loader's explanation if it cannot be loaded. */
  /** Give the next Windows program a file of its folder (path relative
   *  to the .exe's folder), and its command line. Call before startWindows. */
  addFile(path, data) {
    const name = new TextEncoder().encode(path);
    const ptr = this.ex.hz_disk_alloc(name.length + 1 + data.length);
    const mem = new Uint8Array(this.ex.memory.buffer, ptr, name.length + 1 + data.length);
    mem.set(name); mem[name.length] = 0; mem.set(data, name.length + 1);
    this.ex.hz_win_file();
  }
  /** DLLs a Windows file imports that HORIZON does not provide itself. */
  peImports(data) {
    const ptr = this.ex.hz_disk_alloc(data.length);
    new Uint8Array(this.ex.memory.buffer, ptr, data.length).set(data);
    const n = this.ex.hz_pe_imports();
    const s = new TextDecoder().decode(new Uint8Array(this.ex.memory.buffer, this.ex.hz_note_ptr(), n));
    return s ? s.split('\n') : [];
  }
  cmdline(s) {
    const b = new TextEncoder().encode(s);
    const ptr = this.ex.hz_disk_alloc(b.length);
    new Uint8Array(this.ex.memory.buffer, ptr, b.length).set(b);
    this.ex.hz_win_cmdline();
  }
  startWindows(exe) {
    const ptr = this.ex.hz_disk_alloc(exe.length);
    new Uint8Array(this.ex.memory.buffer, ptr, exe.length).set(exe);
    const failed = this.ex.hz_win_start() !== 0;
    this.fns = [];
    this.gen = this.ex.hz_code_gen();
    if (failed) throw new Error(this.winInfo().error || 'could not load the program');
  }

  /** { loaded, level, imports, missing: [...], exit_code, error } */
  winInfo() {
    const ptr = this.ex.hz_win_info(); // may grow memory: view after
    const n = this.ex.hz_win_info_len();
    return JSON.parse(new TextDecoder().decode(new Uint8Array(this.ex.memory.buffer, ptr, n).slice()));
  }

  key(code) { this.ex.hz_key(code); }

  /** Windows programs: mouse in desktop pixels, buttons 1 = left, 2 = right. */
  mouse(x, y, buttons) { this.ex.hz_mouse(x | 0, y | 0, buttons); }
  /** Windows programs: virtual-key code, down?, typed character code (0 if none). */
  // Play the host mixer's output (44.1 kHz stereo) with Web Audio.
  audio() {
    const n = this.ex.hz_audio_take();
    if (!n) return;
    try { this.ac ||= new AudioContext({ sampleRate: 44100 }); } catch { return; }
    if (this.ac.state === 'suspended') this.ac.resume();
    const pcm = new Int16Array(this.ex.memory.buffer, this.ex.hz_audio_ptr(), n * 2);
    const buf = this.ac.createBuffer(2, n, 44100);
    const l = buf.getChannelData(0), r = buf.getChannelData(1);
    for (let i = 0; i < n; i++) { l[i] = pcm[2 * i] / 32768; r[i] = pcm[2 * i + 1] / 32768; }
    const src = this.ac.createBufferSource();
    src.buffer = buf; src.connect(this.ac.destination);
    const t = this.ac.currentTime;
    if (!this.at || this.at < t + 0.02 || this.at > t + 0.5) this.at = t + 0.05;
    src.start(this.at); this.at += n / 44100;
  }
  // Poll browser gamepads (standard mapping) into XInput layout.
  pads() {
    if (!navigator.getGamepads) return;
    const B = [0x1000, 0x2000, 0x4000, 0x8000, 0x100, 0x200, 0, 0, 0x20, 0x10, 0x40, 0x80, 1, 2, 4, 8];
    const ax = v => Math.max(-32768, Math.min(32767, Math.round(v * 32767)));
    const list = navigator.getGamepads();
    for (let i = 0; i < 4; i++) {
      const g = list[i];
      if (!g) { this.ex.hz_pad(i, 0, 0, 0, 0, 0, 0, 0, 0); continue; }
      let b = 0;
      g.buttons.forEach((x, k) => { if (x.pressed && B[k]) b |= B[k]; });
      const t = k => Math.round((g.buttons[k]?.value || 0) * 255);
      const a = g.axes;
      this.ex.hz_pad(i, 1, b, t(6), t(7), ax(a[0] || 0), ax(-(a[1] || 0)), ax(a[2] || 0), ax(-(a[3] || 0)));
    }
  }
  keyVk(vk, down, ch = 0) { this.ex.hz_key_vk(vk, down ? 1 : 0, ch); }
  /** Use wall-clock time for Windows timers and ask before answering message boxes. */
  realtime(on) { this.ex.hz_win_realtime(on ? 1 : 0); this.clock = on; }
  /** A pending MessageBox { caption, text, type }, or null. */
  dialog() {
    const ptr = this.ex.hz_dialog(), n = this.ex.hz_win_info_len();
    if (!n) return null;
    const [caption, text, type] = new TextDecoder().decode(new Uint8Array(this.ex.memory.buffer, ptr, n).slice()).split('\n');
    return { caption, text, type: +type };
  }
  answer(result) { this.ex.hz_dialog_answer(result); }

  /** The framebuffer as { w, h, pixels: Uint8Array (BGRA) }, or null. */
  framebuffer() {
    const ptr = this.ex.hz_fb_ptr();
    if (!ptr) return null;
    const w = this.ex.hz_fb_w(), h = this.ex.hz_fb_h();
    return { w, h, pixels: new Uint8Array(this.ex.memory.buffer, ptr, w * h * 4) };
  }

  load(bin, at = 0x1000) {
    new Uint8Array(this.ex.memory.buffer, this.ptr, this.ram).set(bin, at);
    this.ex.hz_reset(BigInt(at), BigInt(this.ram));
    this.gen = this.ex.hz_code_gen();
  }

  status() { return this.ex.hz_status(); }
  icount() { return this.ex.hz_icount(); }

  compile(rip) {
    const t = performance.now();
    const len = this.ex.hz_translate(rip);
    let fn = null;
    if (len) {
      const code = new Uint8Array(this.ex.memory.buffer, this.ex.hz_jit_ptr(), len).slice();
      const inst = new WebAssembly.Instance(new WebAssembly.Module(code), { env: { memory: this.ex.memory } });
      fn = inst.exports.b;
      this.stats.blocks++;
    } else {
      this.stats.rejected++;
    }
    this.stats.compileMs += performance.now() - t;
    return fn;
  }

  /** Run for about `ms` milliseconds, until the guest stops, or until it
   *  waits for input (status WAITING). Returns the status. */
  run(ms = 12) {
    const ex = this.ex, end = performance.now() + ms;
    if (this.clock) ex.hz_set_clock(BigInt(Math.round(performance.now() * 1000)));
    let st = ex.hz_poll();
    if (!this.jit) {
      while (st === 0 && performance.now() < end) st = ex.hz_run(1 << 18);
      this.drain();
      return st;
    }
    // Dispatch runs inside the core; it only comes back here to run a
    // translated block or to have a hot block translated.
    let n = 0;
    for (;;) {
      const gen = ex.hz_code_gen();
      if (gen !== this.gen) { this.gen = gen; this.fns = []; this.stats.flushes++; }
      st = ex.hz_dispatch(1 << 18);
      if (st === 100) {
        this.stats.calls++;
        const r = this.fns[ex.hz_block_id()](Math.min(ex.hz_budget(), this.loopBudget));
        if (r === 1) ex.hz_run(1);
        else if (r === 2) ex.hz_run_block(10000);
      } else if (st === 101) {
        const rip = ex.hz_rip();
        const fn = this.compile(rip);
        if (fn) { this.fns.push(fn); ex.hz_block_set(rip, this.fns.length - 1); }
        else ex.hz_block_reject(rip);
      } else if (st !== 0) {
        break;
      }
      // check the clock after every interpreter slice, and every 64 block calls
      if ((st === 0 || (++n & 63) === 0) && performance.now() > end) { st = ex.hz_status(); break; }
    }
    this.drain();
    return st;
  }

  drain() {
    const n = this.ex.hz_out_len();
    if (!n) return;
    this.output += new TextDecoder().decode(new Uint8Array(this.ex.memory.buffer, this.ex.hz_out_ptr(), n).slice());
    this.ex.hz_out_clear();
  }

  regs() {
    const r = REG_NAMES.map((_, i) => BigInt.asUintN(64, this.ex.hz_reg(i)));
    r.push(BigInt.asUintN(64, this.ex.hz_rip()));
    return r;
  }
}
