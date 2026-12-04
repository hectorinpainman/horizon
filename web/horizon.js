// HORIZON browser runtime: loads the core and runs guest code, using the
// WebAssembly block translator (JIT) for hot code and the interpreter for
// everything else. Shared by index.html and test.mjs.

export const STATUS = ['running', 'halted', 'page fault', 'invalid opcode', 'divide error'];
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

  /** Run for about `ms` milliseconds (or until the guest stops). Returns the status. */
  run(ms = 12) {
    const ex = this.ex, end = performance.now() + ms;
    let st = ex.hz_status();
    if (!this.jit) {
      let chunk = 1 << 18;
      while (st === 0 && performance.now() < end) st = ex.hz_run(chunk);
      this.drain();
      return st;
    }
    let n = 0;
    while (st === 0) {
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
        if (fn(this.loopBudget) === 1) st = ex.hz_run(1);
        else st = ex.hz_status();
      } else {
        st = ex.hz_run_block(10000);
      }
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
