// HorizonGPU renderers for the browser: WebGPU, WebGL2 and software.
// All three draw the same state (see core/src/gpu.rs): buffers, textures
// and the draw list of the last presented frame. The software renderer is
// the Rust reference; the other two are tested against it (browser-test.py).

const VERTEX_WORDS = 6; // x y z u v (16.16) + RGBA8

/** Read the core's GPU state. Byte views point into wasm memory and are
 *  valid until the guest submits more commands. */
export function snapshot(ex) {
  const ptr = ex.hz_gpu_snapshot(), n = ex.hz_gpu_snapshot_len();
  const w = new Uint32Array(ex.memory.buffer, ptr, n).slice();
  const f = new Float32Array(w.buffer);
  const mem = ex.memory.buffer;
  let i = 1;
  const s = { frames: w[i++], buffers: new Map(), textures: new Map(), draws: [] };
  for (let k = w[i++]; k > 0; k--, i += 4) s.buffers.set(w[i], { version: w[i + 1], bytes: new Uint8Array(mem, w[i + 2], w[i + 3]) });
  for (let k = w[i++]; k > 0; k--, i += 5) s.textures.set(w[i], { version: w[i + 1], bytes: new Uint8Array(mem, w[i + 2], w[i + 3] * w[i + 4] * 4), w: w[i + 3], h: w[i + 4] });
  for (let k = w[i++]; k > 0; k--) {
    if (w[i] === 3) { s.draws.push({ clear: w[i + 1] }); i += 2; }
    else { s.draws.push({ vb: w[i + 1], ib: w[i + 2], count: w[i + 3], tex: w[i + 4], m: f.slice(i + 5, i + 21) }); i += 21; }
  }
  return s;
}

/** 24-byte guest vertices -> floats: x y z u v r g b a */
function vertices(bytes) {
  const n = Math.floor(bytes.length / 24), words = new Int32Array(bytes.slice(0, n * 24).buffer);
  const out = new Float32Array(n * 9);
  for (let v = 0; v < n; v++) {
    const o = v * VERTEX_WORDS;
    for (let k = 0; k < 5; k++) out[v * 9 + k] = words[o + k] / 65536;
    const c = words[o + 5];
    for (let k = 0; k < 4; k++) out[v * 9 + 5 + k] = ((c >>> (8 * k)) & 255) / 255;
  }
  return out;
}

function indices(bytes) {
  return new Uint16Array(bytes.slice(0, bytes.length & ~1).buffer);
}

const rgba = c => [(c & 255) / 255, ((c >>> 8) & 255) / 255, ((c >>> 16) & 255) / 255, ((c >>> 24) & 255) / 255];

/** Keeps host copies of guest resources, recreated when their version changes. */
class Cache {
  constructor(make, free) { this.make = make; this.free = free; this.map = new Map(); }
  get(id, res) {
    if (!res) return null;
    const e = this.map.get(id);
    if (e && e.version === res.version) return e.obj;
    if (e) this.free(e.obj);
    const obj = this.make(res);
    this.map.set(id, { version: res.version, obj });
    return obj;
  }
}

// ------------------------------------------------------------------ software
export class SoftwareRenderer {
  constructor(canvas, ex) { this.canvas = canvas; this.ex = ex; this.name = 'software'; }
  /** Renders the core's current state (the snapshot argument is not needed). */
  render() {
    const w = this.canvas.width, h = this.canvas.height;
    const ptr = this.ex.hz_gpu_render(w, h); // may grow memory: take the view after
    this.px = new Uint8ClampedArray(this.ex.memory.buffer, ptr, w * h * 4).slice();
    this.canvas.getContext('2d').putImageData(new ImageData(this.px, w, h), 0, 0);
  }
  pixels() { this.render(); return new Uint8Array(this.px.buffer); }
}

// ------------------------------------------------------------------ WebGL2
const GLSL_VS = `#version 300 es
uniform mat4 u_m;
layout(location=0) in vec3 a_pos; layout(location=1) in vec2 a_uv; layout(location=2) in vec4 a_c;
out vec2 v_uv; out vec4 v_c;
void main() {
  vec4 p = u_m * vec4(a_pos, 1.0);
  gl_Position = vec4(p.x, p.y, 2.0 * p.z - p.w, p.w); // Direct3D depth 0..1 -> GL -1..1
  v_uv = a_uv; v_c = a_c;
}`;
const GLSL_FS = `#version 300 es
precision highp float;
uniform sampler2D u_t; in vec2 v_uv; in vec4 v_c; out vec4 o;
void main() { o = texture(u_t, v_uv) * v_c; }`;

export class WebGL2Renderer {
  constructor(canvas) {
    const gl = canvas.getContext('webgl2', { antialias: false, preserveDrawingBuffer: true, premultipliedAlpha: false, alpha: false });
    if (!gl) throw new Error('WebGL2 not available');
    this.gl = gl; this.canvas = canvas; this.name = 'WebGL2';
    const sh = (type, src) => {
      const s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
      return s;
    };
    const p = this.prog = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, GLSL_VS)); gl.attachShader(p, sh(gl.FRAGMENT_SHADER, GLSL_FS));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
    this.uM = gl.getUniformLocation(p, 'u_m');
    this.white = this.texture({ w: 1, h: 1, bytes: new Uint8Array([255, 255, 255, 255]) });
    this.vbs = new Cache(r => { const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, vertices(r.bytes), gl.STATIC_DRAW); return b; }, b => gl.deleteBuffer(b));
    this.ibs = new Cache(r => { const b = gl.createBuffer(); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, b); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices(r.bytes), gl.STATIC_DRAW); return b; }, b => gl.deleteBuffer(b));
    this.texs = new Cache(r => this.texture(r), t => gl.deleteTexture(t));
    this.vao = gl.createVertexArray();
  }
  texture(r) {
    const gl = this.gl, t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, r.w, r.h, 0, gl.RGBA, gl.UNSIGNED_BYTE, r.bytes.slice());
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.REPEAT], [gl.TEXTURE_WRAP_T, gl.REPEAT]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
    return t;
  }
  render(s) {
    const gl = this.gl;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.useProgram(this.prog);
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LESS); gl.disable(gl.CULL_FACE); gl.disable(gl.BLEND);
    gl.bindVertexArray(this.vao);
    for (const d of s.draws) {
      if (d.clear !== undefined) {
        gl.clearColor(...rgba(d.clear)); gl.clearDepth(1); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        continue;
      }
      const vb = this.vbs.get(d.vb, s.buffers.get(d.vb)), ib = this.ibs.get(d.ib, s.buffers.get(d.ib));
      if (!vb || !ib) continue;
      gl.bindBuffer(gl.ARRAY_BUFFER, vb);
      gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 36, 0); gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 36, 12); gl.enableVertexAttribArray(1);
      gl.vertexAttribPointer(2, 4, gl.FLOAT, false, 36, 20); gl.enableVertexAttribArray(2);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, (d.tex && this.texs.get(d.tex, s.textures.get(d.tex))) || this.white);
      gl.uniformMatrix4fv(this.uM, true, d.m); // row-major
      const count = Math.min(d.count - d.count % 3, s.buffers.get(d.ib).bytes.length >> 1);
      gl.drawElements(gl.TRIANGLES, count, gl.UNSIGNED_SHORT, 0);
    }
  }
  pixels() {
    const gl = this.gl, w = this.canvas.width, h = this.canvas.height, p = new Uint8Array(w * h * 4);
    gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, p);
    const out = new Uint8Array(p.length); // GL rows start at the bottom
    for (let y = 0; y < h; y++) out.set(p.subarray((h - 1 - y) * w * 4, (h - y) * w * 4), y * w * 4);
    return out;
  }
}

// ------------------------------------------------------------------ WebGPU
const WGSL = `
struct U { m: mat4x4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var t: texture_2d<f32>;
@group(0) @binding(2) var s: sampler;
struct VO { @builtin(position) p: vec4f, @location(0) uv: vec2f, @location(1) c: vec4f };
@vertex fn vs(@location(0) pos: vec3f, @location(1) uv: vec2f, @location(2) c: vec4f) -> VO {
  var o: VO; o.p = u.m * vec4f(pos, 1.0); o.uv = uv; o.c = c; return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4f { return textureSample(t, s, i.uv) * i.c; }`;

export class WebGPURenderer {
  static async create(canvas) {
    if (!navigator.gpu) throw new Error('WebGPU not available');
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) throw new Error('no WebGPU adapter');
    return new WebGPURenderer(canvas, await adapter.requestDevice());
  }
  constructor(canvas, device) {
    this.canvas = canvas; this.device = device; this.name = 'WebGPU';
    this.ctx = canvas.getContext('webgpu');
    this.format = navigator.gpu.getPreferredCanvasFormat();
    this.ctx.configure({ device, format: this.format, alphaMode: 'opaque' });
    const module = device.createShaderModule({ code: WGSL });
    this.pipelines = new Map();
    this.pipeline = fmt => {
      if (!this.pipelines.has(fmt)) this.pipelines.set(fmt, device.createRenderPipeline({
        layout: 'auto',
        vertex: { module, entryPoint: 'vs', buffers: [{ arrayStride: 36, attributes: [
          { shaderLocation: 0, offset: 0, format: 'float32x3' }, { shaderLocation: 1, offset: 12, format: 'float32x2' }, { shaderLocation: 2, offset: 20, format: 'float32x4' }] }] },
        fragment: { module, entryPoint: 'fs', targets: [{ format: fmt }] },
        primitive: { topology: 'triangle-list', cullMode: 'none' },
        depthStencil: { format: 'depth32float', depthWriteEnabled: true, depthCompare: 'less' },
      }));
      return this.pipelines.get(fmt);
    };
    this.sampler = device.createSampler({ magFilter: 'nearest', minFilter: 'nearest', addressModeU: 'repeat', addressModeV: 'repeat' });
    this.white = this.texture({ w: 1, h: 1, bytes: new Uint8Array([255, 255, 255, 255]) });
    const buf = (data, usage) => {
      const b = device.createBuffer({ size: Math.max(16, (data.byteLength + 3) & ~3), usage: usage | GPUBufferUsage.COPY_DST });
      const padded = new Uint8Array(b.size); padded.set(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
      device.queue.writeBuffer(b, 0, padded);
      return b;
    };
    this.vbs = new Cache(r => buf(vertices(r.bytes), GPUBufferUsage.VERTEX), b => b.destroy());
    this.ibs = new Cache(r => buf(indices(r.bytes), GPUBufferUsage.INDEX), b => b.destroy());
    this.texs = new Cache(r => this.texture(r), t => t.destroy());
  }
  texture(r) {
    const t = this.device.createTexture({ size: [r.w, r.h], format: 'rgba8unorm', usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    this.device.queue.writeTexture({ texture: t }, r.bytes.slice(), { bytesPerRow: r.w * 4 }, [r.w, r.h]);
    return t;
  }
  /** Draw into `target` (a GPUTexture; default: the canvas). */
  render(s, target) {
    const dev = this.device, w = this.canvas.width, h = this.canvas.height;
    const tex = target || this.ctx.getCurrentTexture();
    const pipe = this.pipeline(tex.format);
    if (!this.depth || this.depth.width !== w || this.depth.height !== h) {
      this.depth?.destroy();
      this.depth = dev.createTexture({ size: [w, h], format: 'depth32float', usage: GPUTextureUsage.RENDER_ATTACHMENT });
    }
    const meshes = s.draws.filter(d => d.clear === undefined);
    const ubuf = dev.createBuffer({ size: Math.max(1, meshes.length) * 256, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    const enc = dev.createCommandEncoder();
    let pass = null, k = 0;
    const begin = clear => {
      pass?.end();
      pass = enc.beginRenderPass({
        colorAttachments: [{ view: tex.createView(), loadOp: clear ? 'clear' : 'load', clearValue: clear || [0, 0, 0, 1], storeOp: 'store' }],
        depthStencilAttachment: { view: this.depth.createView(), depthLoadOp: clear || !pass ? 'clear' : 'load', depthClearValue: 1, depthStoreOp: 'store' },
      });
      pass.setPipeline(pipe);
    };
    for (const d of s.draws) {
      if (d.clear !== undefined) { begin(rgba(d.clear)); continue; }
      if (!pass) begin(null);
      const vb = this.vbs.get(d.vb, s.buffers.get(d.vb)), ib = this.ibs.get(d.ib, s.buffers.get(d.ib));
      if (!vb || !ib) continue;
      const cm = new Float32Array(16); // row-major -> column-major
      for (let r = 0; r < 4; r++) for (let c = 0; c < 4; c++) cm[c * 4 + r] = d.m[r * 4 + c];
      dev.queue.writeBuffer(ubuf, k * 256, cm);
      const t = (d.tex && this.texs.get(d.tex, s.textures.get(d.tex))) || this.white;
      pass.setBindGroup(0, dev.createBindGroup({ layout: pipe.getBindGroupLayout(0), entries: [
        { binding: 0, resource: { buffer: ubuf, offset: k * 256, size: 64 } },
        { binding: 1, resource: t.createView() }, { binding: 2, resource: this.sampler }] }));
      pass.setVertexBuffer(0, vb);
      pass.setIndexBuffer(ib, 'uint16');
      const count = Math.min(d.count - d.count % 3, s.buffers.get(d.ib).bytes.length >> 1);
      pass.drawIndexed(count);
      k++;
    }
    if (!pass) begin([0, 0, 0, 1]);
    pass.end();
    dev.queue.submit([enc.finish()]);
    ubuf.destroy();
  }
  /** Render offscreen and read back RGBA pixels (for tests). */
  async pixels(s) {
    const dev = this.device, w = this.canvas.width, h = this.canvas.height;
    const t = dev.createTexture({ size: [w, h], format: 'rgba8unorm', usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
    this.render(s, t);
    const row = Math.ceil(w * 4 / 256) * 256;
    const b = dev.createBuffer({ size: row * h, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    const enc = dev.createCommandEncoder();
    enc.copyTextureToBuffer({ texture: t }, { buffer: b, bytesPerRow: row }, [w, h]);
    dev.queue.submit([enc.finish()]);
    await b.mapAsync(GPUMapMode.READ);
    const src = new Uint8Array(b.getMappedRange()), out = new Uint8Array(w * h * 4);
    for (let y = 0; y < h; y++) out.set(src.subarray(y * row, y * row + w * 4), y * w * 4);
    b.unmap(); b.destroy(); t.destroy();
    return out;
  }
}

/** Best available renderer: WebGPU, then WebGL2, then software. */
export async function createRenderer(canvas, ex, prefer = 'auto') {
  if (prefer === 'auto' || prefer === 'webgpu') {
    try { return await WebGPURenderer.create(canvas); } catch (e) { if (prefer === 'webgpu') throw e; }
  }
  if (prefer === 'auto' || prefer === 'webgl2') {
    try { return new WebGL2Renderer(canvas); } catch (e) { if (prefer === 'webgl2') throw e; }
  }
  return new SoftwareRenderer(canvas, ex);
}

/** Compare two RGBA images: share of pixels differing by more than `tol`
 *  in any channel, and the largest difference. */
export function compare(a, b, tol = 24) {
  let bad = 0, max = 0;
  for (let i = 0; i < a.length; i += 4) {
    let d = 0;
    for (let k = 0; k < 3; k++) d = Math.max(d, Math.abs(a[i + k] - b[i + k]));
    max = Math.max(max, d);
    if (d > tol) bad++;
  }
  return { mismatched: bad / (a.length / 4), max };
}
