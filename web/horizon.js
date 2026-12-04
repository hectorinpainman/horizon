// HORIZON browser runtime: loads the core and runs guest code, using the
// WebAssembly block translator (JIT) for hot code and the interpreter for
// everything else. Shared by index.html and test.mjs.

export const STATUS = ['running', 'halted', 'page fault', 'invalid opcode', 'divide error', 'general protection fault', 'waiting for input', 'triple fault'];
export const WAITING = 6;
export const REG_NAMES = ['rax', 'rcx', 'rdx', 'rbx', 'rsp', 'rbp', 'rsi', 'rdi', 'r8', 'r9', 'r10', 'r11', 'r12', 'r13', 'r14', 'r15'];

export async function loadCore(source) {
  const bytes = source instanceof ArrayBuffer || ArrayBuffer.isView(source) ? source : await (await fetch(source)).arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  return instance.exports;
}

export class Machine {
  constructor(ex, { ram = 4 << 20, jit = true, threshold = 2, loopBudget = 1_000_000 } = {}) {
    this.ex = ex;
    this.ram = ram;
    this.jit = jit;
    this.threshold = threshold;
    this.loopBudget = loopBudget;
    this.clock = false;
    this.reset();
  }

  reset() {
    this.ptr = this.ex.hz_init(this.ram);
    this.cache = new Map();
    this.hits = new Map();
    this.gen = this.ex.hz_code_gen();
    this.stats = { blocks: 0, calls: 0, compileMs: 0, flushes: 0, rejected: 0 };
    this.output = '';
  }

  /** Boot from a HORIZON disk image (see tools/mkdisk.py). */
  boot(disk) {
    const ptr = this.ex.hz_disk_alloc(disk.length);
    new Uint8Array(this.ex.memory.buffer, ptr, disk.length).set(disk);
    if (this.ex.hz_boot() !== 0) throw new Error('not a bootable HORIZON disk');
    this.cache.clear(); this.hits.clear();
    this.gen = this.ex.hz_code_gen();
  }

  /** Start a Windows x64 program (an .exe file's bytes). Throws with the
   *  loader's explanation if it cannot be loaded. */
  startWindows(exe) {
    const ptr = this.ex.hz_disk_alloc(exe.length);
    new Uint8Array(this.ex.memory.buffer, ptr, exe.length).set(exe);
    const failed = this.ex.hz_win_start() !== 0;
    this.cache.clear(); this.hits.clear();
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
    let n = 0;
    while (st === 0) {
      if (!ex.hz_runnable()) {
        st = ex.hz_run(1);
      } else {
        const gen = ex.hz_code_gen();
        if (gen !== this.gen) { this.gen = gen; this.cache.clear(); this.hits.clear(); this.stats.flushes++; }
        const rip = ex.hz_rip();
        let fn = this.cache.get(rip);
        if (fn === undefined) {
          const h = (this.hits.get(rip) || 0) + 1;
          this.hits.set(rip, h);
          if (h >= this.threshold) { fn = this.compile(rip); this.cache.set(rip, fn); }
        }
        if (fn) {
          this.stats.calls++;
          const r = fn(Math.min(ex.hz_budget(), this.loopBudget));
          st = r === 1 ? ex.hz_run(1) : r === 2 ? ex.hz_run_block(10000) : 0;
        } else {
          st = ex.hz_run_block(10000);
        }
      }
      if (st === 0) st = ex.hz_poll();
      if ((++n & 255) === 0 && performance.now() > end) break;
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
