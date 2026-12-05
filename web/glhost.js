// HORIZON's OpenGL backend in the page: desktop OpenGL 3.3 calls from
// Windows programs (forwarded by opengl32.dll through the core) run on
// WebGL2. Bridges: the window's default framebuffer is an offscreen one
// shown on SwapBuffers; GLSL 1.x/3.30 is rewritten as GLSL ES 3.00; object
// names (numbers) map to WebGL objects; BGRA and desktop-only enums.
import { GL_SPEC } from './glspec.js';

const OP_PRESENT = 0xffff0000, OP_ATTACH = 0xffff0001;
const IGNORED_CAPS = new Set([0x809D, 0x8DB9, 0x8642, 0x884F, 0x0B20, 0x0B41, 0x0B42, 0x0BC0, 0x864F, 0x0B10, 0x2A02, 0x0B21, 0x8037]);

export class GLHost {
  constructor(canvas, memory) {
    this.canvas = canvas;
    this.mem = memory; // () => ArrayBuffer of the core's memory
    this.gl = null;
    this.w = 0; this.h = 0;
    this.names = { B: new Map(), T: new Map(), V: new Map(), F: new Map(), R: new Map(), S: new Map() };
    this.shaderType = new Map();
    this.locs = [null]; this.locIds = new Map();
    this.fb = null; this.readFb = null; this.drawFb = null;
    this.frames = 0;
    this.log = [];
  }

  ensure() {
    if (this.gl) return this.gl;
    const gl = this.canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error('WebGL2 is not available');
    this.gl = gl;
    return gl;
  }

  // the window's own framebuffer (GL name 0), sized to its client area
  resize(w, h) {
    const gl = this.ensure();
    w = Math.max(1, w | 0); h = Math.max(1, h | 0);
    if (this.fb && w === this.w && h === this.h) return;
    this.w = w; this.h = h;
    this.canvas.width = w; this.canvas.height = h;
    if (!this.fb) { this.fb = gl.createFramebuffer(); this.color = gl.createRenderbuffer(); this.depth = gl.createRenderbuffer(); }
    const prevR = gl.getParameter(gl.RENDERBUFFER_BINDING);
    gl.bindRenderbuffer(gl.RENDERBUFFER, this.color);
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, w, h);
    gl.bindRenderbuffer(gl.RENDERBUFFER, this.depth);
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH24_STENCIL8, w, h);
    gl.bindRenderbuffer(gl.RENDERBUFFER, prevR);
    const prev = gl.getParameter(gl.FRAMEBUFFER_BINDING);
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.fb);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, this.color);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_STENCIL_ATTACHMENT, gl.RENDERBUFFER, this.depth);
    gl.bindFramebuffer(gl.FRAMEBUFFER, prev && prev !== this.fb ? prev : this.fb);
    if (!this.readFb) { this.readFb = this.fb; this.drawFb = this.fb; }
  }

  present(w, h) {
    const gl = this.ensure();
    if (!this.fb) this.resize(w || 640, h || 480);
    const r = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING), d = gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING);
    const sc = gl.isEnabled(gl.SCISSOR_TEST);
    gl.disable(gl.SCISSOR_TEST);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, this.fb);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
    gl.blitFramebuffer(0, 0, this.w, this.h, 0, 0, this.w, this.h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, r);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, d);
    if (sc) gl.enable(gl.SCISSOR_TEST);
    this.frames++;
    if (w && h && (w !== this.w || h !== this.h)) this.resize(w, h);
  }

  obj(kind, id, create = true) {
    if (!id) return kind === 'F' ? this.fb : null;
    const m = this.names[kind];
    let o = m.get(id);
    if (!o && create) {
      const gl = this.gl;
      o = { B: () => gl.createBuffer(), T: () => gl.createTexture(), V: () => gl.createVertexArray(), F: () => gl.createFramebuffer(), R: () => gl.createRenderbuffer() }[kind]?.();
      if (o) { o.hzId = id; m.set(id, o); }
    }
    return o || null;
  }
  idOf(o) { return !o || o === this.fb ? 0 : o.hzId || 0; }

  translate(src, type) {
    // desktop GLSL -> GLSL ES 3.00
    const frag = type === 0x8B30;
    let s = src.replace(/^[ \t]*#version[^\n]*\n?/m, '').replace(/^[ \t]*#extension[^\n]*\n?/gm, '');
    const legacy = !/\b(in|out)\s+(highp\s+|mediump\s+|lowp\s+)?\w+\s+\w+\s*;/.test(s) || /\b(attribute|varying|gl_FragColor|texture2D)\b/.test(s);
    if (legacy) {
      s = frag ? s.replace(/\bvarying\b/g, 'in') : s.replace(/\battribute\b/g, 'in').replace(/\bvarying\b/g, 'out');
    }
    s = s.replace(/\btexture2D(Lod)?\s*\(/g, (m, l) => l ? 'textureLod(' : 'texture(').replace(/\btextureCube\s*\(/g, 'texture(')
      .replace(/\btexture2DProj\s*\(/g, 'textureProj(').replace(/\bshadow2D\s*\(/g, 'texture(');
    let head = '#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\nprecision highp sampler3D;\nprecision highp sampler2DArray;\nprecision highp samplerCube;\nprecision highp sampler2DShadow;\n';
    if (frag && /\bgl_Frag(Color|Data)\b/.test(s)) {
      head += 'out vec4 hz_FragColor;\n';
      s = s.replace(/\bgl_FragColor\b/g, 'hz_FragColor').replace(/\bgl_FragData\s*\[\s*0\s*\]/g, 'hz_FragColor');
    }
    return head + s;
  }

  // one call: p = address of the packet (28 u64 words) in the core's memory
  call(p) {
    const buf = this.mem();
    const w = new BigUint64Array(buf, p, 28);
    const id = Number(w[0]), n = Number(w[1]);
    const a = Array.from(w.slice(2, 2 + n));
    const blob = k => { const ptr = Number(w[18 + k]), len = Number(w[22 + k]); return ptr && len ? new Uint8Array(buf, ptr, len) : null; };
    if (id === OP_ATTACH) { if (a[0]) this.resize(Number(a[0]), Number(a[1])); else this.ensure(); return 0; }
    if (id === OP_PRESENT) { this.present(Number(a[0]), Number(a[1])); return 0; }
    const spec = GL_SPEC[id];
    if (!spec) return 0;
    const gl = this.ensure();
    if (!this.fb) this.resize(640, 480);
    const [name, kinds] = spec;
    const i32 = v => Number(BigInt.asIntN(32, v)), u32 = v => Number(BigInt.asUintN(32, v));
    const f32 = v => { const t = new DataView(new ArrayBuffer(4)); t.setUint32(0, u32(v), true); return t.getFloat32(0, true); };
    const f64 = v => { const t = new DataView(new ArrayBuffer(8)); t.setBigUint64(0, v, true); return t.getFloat64(0, true); };
    const arg = k => {
      const kind = kinds[k], v = a[k];
      if (kind === 'i' || kind === 'L') return i32(v);
      if (kind === 'f') return f32(v);
      if (kind === 'd') return f64(v);
      if (kind === 'b') return u32(v) !== 0;
      if (kind === 'z' || kind === 'o') return Number(v);
      if (kind === 's') { const b = blob(Number(v)); return b ? new TextDecoder().decode(b.subarray(0, b.length - 1)) : ''; }
      if (kind.startsWith('in:') || kind.startsWith('out:')) return blob(Number(v));
      if ('BTVFRS'.includes(kind)) return u32(v);
      return u32(v);
    };
    const A = kinds.map((_, k) => arg(k));
    const h = this.handlers[name];
    try {
      if (h) return h.call(this, gl, A, kinds) >>> 0;
      // generic: same name in WebGL2, objects mapped
      const fn = name[2].toLowerCase() + name.slice(3);
      if (typeof gl[fn] !== 'function') { this.note('unsupported ' + name); return 0; }
      const r = gl[fn](...A.map((v, k) => 'BTVFR'.includes(kinds[k]) ? this.obj(kinds[k], v) : kinds[k] === 'S' || kinds[k] === 'P' ? this.obj('S', v, false) : v));
      return typeof r === 'boolean' ? +r : (r >>> 0) || 0;
    } catch (e) { this.note(name + ': ' + e.message); return 0; }
  }
  note(s) { if (this.log.length < 200) this.log.push(s); }
}

const ints = b => new Int32Array(b.buffer, b.byteOffset, b.length >> 2);
const floats = b => new Float32Array(b.buffer, b.byteOffset, b.length >> 2);
function writeStr(out, s, lenOut) {
  if (out) { const e = new TextEncoder().encode(s).subarray(0, Math.max(0, out.length - 1)); out.set(e); out[e.length] = 0; if (lenOut) ints(lenOut)[0] = e.length; }
  else if (lenOut) ints(lenOut)[0] = 0;
}
function gen(kind) { return function (gl, [n, out]) { if (!out) return 0; const v = ints(out); for (let i = 0; i < n; i++) { let id; do id = ++this.nextName; while (this.names[kind].has(id)); this.obj(kind, id); v[i] = id; } return 0; }; }
function del(kind, f) { return function (gl, [n, ids]) { if (!ids) return 0; const v = ints(ids); for (let i = 0; i < n; i++) { const o = this.names[kind].get(v[i]); if (o) { gl[f](o); this.names[kind].delete(v[i]); } } return 0; }; }
function query(gl, pname, host) {
  switch (pname) {
    case 0x821B: case 0x821C: return 3;           // MAJOR/MINOR_VERSION
    case 0x9126: return 1;                          // CONTEXT_PROFILE_MASK: core
    case 0x821E: return 0;                          // CONTEXT_FLAGS
    case 0x8CA6: case 0x8CAA: return host.idOf(gl.getParameter(pname)); // (draw/read) framebuffer binding
  }
  let v;
  try { v = gl.getParameter(pname); } catch { v = null; }
  if (v === null || v === undefined) { gl.getError(); return 0; }
  if (typeof v === 'object' && !ArrayBuffer.isView(v) && !Array.isArray(v)) return host.idOf(v);
  return v;
}

GLHost.prototype.nextName = 0;
GLHost.prototype.handlers = {
  glEnable(gl, [c]) { if (!IGNORED_CAPS.has(c)) gl.enable(c); },
  glDisable(gl, [c]) { if (!IGNORED_CAPS.has(c)) gl.disable(c); },
  glIsEnabled(gl, [c]) { return IGNORED_CAPS.has(c) ? 0 : +gl.isEnabled(c); },
  glClearDepth(gl, [d]) { gl.clearDepth(d); },
  glClearDepthf(gl, [d]) { gl.clearDepth(d); },
  glDepthRange(gl, [n, f]) { gl.depthRange(n, f); },
  glDepthRangef(gl, [n, f]) { gl.depthRange(n, f); },
  glPolygonMode() {}, glPointSize() {}, glHint() {},
  hzPixelStorei(gl, [p, v]) { if ([0x0CF5, 0x0D05, 0x0CF2, 0x0CF3, 0x0CF4, 0x0D02, 0x0D03, 0x0D04, 0x806E, 0x806D].includes(p)) gl.pixelStorei(p, v); },
  glGenBuffers: gen('B'), glGenTextures: gen('T'), glGenVertexArrays: gen('V'), glGenFramebuffers: gen('F'), glGenRenderbuffers: gen('R'),
  glDeleteBuffers: del('B', 'deleteBuffer'), glDeleteTextures: del('T', 'deleteTexture'), glDeleteVertexArrays: del('V', 'deleteVertexArray'),
  glDeleteFramebuffers: del('F', 'deleteFramebuffer'), glDeleteRenderbuffers: del('R', 'deleteRenderbuffer'),
  glBufferData(gl, [t, size, data, usage]) { if (data) gl.bufferData(t, data, usage); else gl.bufferData(t, size, usage); },
  glBufferSubData(gl, [t, off, size, data]) { if (data) gl.bufferSubData(t, off, data); },
  glGetBufferParameteriv(gl, [t, p, out]) { ints(out)[0] = gl.getBufferParameter(t, p) | 0; },
  glVertexAttribPointer(gl, [i, size, type, norm, stride, off]) { gl.vertexAttribPointer(i, size === 0x80E1 ? 4 : size, type, norm, stride, off); },
  glVertexAttrib4fv(gl, [i, v]) { gl.vertexAttrib4fv(i, floats(v)); },
  glDrawBuffer(gl, [b]) { this.handlers.glDrawBuffers.call(this, gl, [1, null], null, [b]); },
  glDrawBuffers(gl, [n, list], _k, direct) {
    const bufs = direct || Array.from(ints(list)).slice(0, n);
    const fb = gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING);
    gl.drawBuffers(bufs.map(b => fb === this.fb ? (b === 0 ? 0 : gl.COLOR_ATTACHMENT0) : b));
  },
  glReadBuffer(gl, [b]) { const fb = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING); gl.readBuffer(fb === this.fb ? (b === 0 ? 0 : gl.COLOR_ATTACHMENT0) : b); },
  glTexParameteri(gl, [t, p, v]) { if (v === 0x812D || v === 0x2900) v = gl.CLAMP_TO_EDGE; if (p !== 0x84FE && p !== 0x1004) gl.texParameteri(t, p, v); },
  glTexParameterf(gl, [t, p, v]) { if (p === 0x84FE || p === 0x1004) return; if (p === 0x2802 || p === 0x2803 || p === 0x8072) { gl.texParameteri(t, p, v === 0x812D || v === 0x2900 ? gl.CLAMP_TO_EDGE : v); } else gl.texParameterf(t, p, v); },
  glTexParameteriv(gl, [t, p, v]) { if (p !== 0x1004 && p !== 0x8E46) this.handlers.glTexParameteri.call(this, gl, [t, p, ints(v)[0]]); },
  glTexParameterfv(gl, [t, p, v]) { if (p !== 0x1004) this.handlers.glTexParameterf.call(this, gl, [t, p, floats(v)[0]]); },
  glTexImage2D(gl, [t, lv, ifmt, w, h, b, fmt, type, px]) {
    [ifmt, fmt, type, px] = texFormat(gl, ifmt, fmt, type, px);
    gl.texImage2D(t, lv, ifmt, w, h, 0, fmt, type, px ? typed(type, px) : null);
  },
  glTexSubImage2D(gl, [t, lv, x, y, w, h, fmt, type, px]) {
    let ifmt; [ifmt, fmt, type, px] = texFormat(gl, 0, fmt, type, px);
    if (px) gl.texSubImage2D(t, lv, x, y, w, h, fmt, type, typed(type, px));
  },
  glTexImage3D(gl, [t, lv, ifmt, w, h, d, b, fmt, type, px]) {
    [ifmt, fmt, type, px] = texFormat(gl, ifmt, fmt, type, px);
    gl.texImage3D(t, lv, ifmt, w, h, d, 0, fmt, type, px ? typed(type, px) : null);
  },
  glTexSubImage3D(gl, [t, lv, x, y, z, w, h, d, fmt, type, px]) {
    let ifmt; [ifmt, fmt, type, px] = texFormat(gl, 0, fmt, type, px);
    if (px) gl.texSubImage3D(t, lv, x, y, z, w, h, d, fmt, type, typed(type, px));
  },
  glCompressedTexImage2D(gl, [t, lv, f, w, h, b, size, data]) { if (data) gl.compressedTexImage2D(t, lv, f, w, h, 0, data); },
  glCompressedTexSubImage2D(gl, [t, lv, x, y, w, h, f, size, data]) { if (data) gl.compressedTexSubImage2D(t, lv, x, y, w, h, f, data); },
  glBindFramebuffer(gl, [t, id]) { gl.bindFramebuffer(t, id ? this.obj('F', id) : this.fb); },
  glFramebufferTexture2D(gl, [t, att, tt, tex, lv]) { gl.framebufferTexture2D(t, att, tt, this.obj('T', tex), lv); },
  glFramebufferTextureLayer(gl, [t, att, tex, lv, layer]) { gl.framebufferTextureLayer(t, att, this.obj('T', tex), lv, layer); },
  glFramebufferRenderbuffer(gl, [t, att, rt, rb]) { gl.framebufferRenderbuffer(t, att, rt, this.obj('R', rb)); },
  glRenderbufferStorage(gl, [t, f, w, h]) { gl.renderbufferStorage(t, f === 0x1902 ? gl.DEPTH_COMPONENT24 : f === 0x84F9 ? gl.DEPTH24_STENCIL8 : f === 0x1908 ? gl.RGBA8 : f, w, h); },
  glInvalidateFramebuffer(gl, [t, n, list]) { const fb = gl.getParameter(t === gl.READ_FRAMEBUFFER ? gl.READ_FRAMEBUFFER_BINDING : gl.DRAW_FRAMEBUFFER_BINDING); gl.invalidateFramebuffer(t, Array.from(ints(list)).slice(0, n).map(b => fb === this.fb && (b === 0x1800 || b === 0x0405 || b === 0x0404) ? gl.COLOR_ATTACHMENT0 : b === 0x1801 || b === 0x1802 ? gl.DEPTH_STENCIL_ATTACHMENT : b)); },
  // shaders and programs share one name space, as in OpenGL
  glCreateShader(gl, [type]) { const s = gl.createShader(type); const id = ++this.nextName; s.hzId = id; this.names.S.set(id, s); this.shaderType.set(id, type); return id; },
  glCreateProgram(gl) { const p = gl.createProgram(); const id = ++this.nextName; p.hzId = id; this.names.S.set(id, p); return id; },
  glDeleteShader(gl, [id]) { const s = this.names.S.get(id); if (s) { gl.deleteShader(s); this.names.S.delete(id); } },
  glDeleteProgram(gl, [id]) { const p = this.names.S.get(id); if (p) { gl.deleteProgram(p); this.names.S.delete(id); } },
  hzShaderSource(gl, [id, src]) { const s = this.names.S.get(id); if (s) gl.shaderSource(s, this.translate(src, this.shaderType.get(id))); },
  glGetShaderiv(gl, [id, p, out]) {
    const s = this.names.S.get(id); const v = ints(out);
    if (p === 0x8B84) { v[0] = (gl.getShaderInfoLog(s) || '').length + 1; return; } // INFO_LOG_LENGTH
    if (p === 0x8B88) { v[0] = (gl.getShaderSource(s) || '').length + 1; return; }
    const r = gl.getShaderParameter(s, p); v[0] = typeof r === 'boolean' ? +r : r | 0;
  },
  glGetShaderInfoLog(gl, [id, max, len, out]) { writeStr(out, gl.getShaderInfoLog(this.names.S.get(id)) || '', len); },
  glGetProgramiv(gl, [id, p, out]) {
    const pr = this.names.S.get(id); const v = ints(out);
    if (p === 0x8B84) { v[0] = (gl.getProgramInfoLog(pr) || '').length + 1; return; }
    if (p === 0x8B87) { let m = 0; const n = gl.getProgramParameter(pr, gl.ACTIVE_UNIFORMS); for (let i = 0; i < n; i++) m = Math.max(m, gl.getActiveUniform(pr, i).name.length + 1); v[0] = m; return; }
    if (p === 0x8B8A) { let m = 0; const n = gl.getProgramParameter(pr, gl.ACTIVE_ATTRIBUTES); for (let i = 0; i < n; i++) m = Math.max(m, gl.getActiveAttrib(pr, i).name.length + 1); v[0] = m; return; }
    const r = gl.getProgramParameter(pr, p); v[0] = typeof r === 'boolean' ? +r : r | 0;
  },
  glGetProgramInfoLog(gl, [id, max, len, out]) { writeStr(out, gl.getProgramInfoLog(this.names.S.get(id)) || '', len); },
  glAttachShader(gl, [p, s]) { gl.attachShader(this.names.S.get(p), this.names.S.get(s)); },
  glDetachShader(gl, [p, s]) { gl.detachShader(this.names.S.get(p), this.names.S.get(s)); },
  glLinkProgram(gl, [p]) { gl.linkProgram(this.names.S.get(p)); },
  glValidateProgram(gl, [p]) { gl.validateProgram(this.names.S.get(p)); },
  glUseProgram(gl, [p]) { this.program = p; gl.useProgram(p ? this.names.S.get(p) : null); },
  glIsShader(gl, [id]) { return +(this.names.S.get(id) instanceof WebGLShader); },
  glIsProgram(gl, [id]) { return +(this.names.S.get(id) instanceof WebGLProgram); },
  glBindAttribLocation(gl, [p, i, name]) { gl.bindAttribLocation(this.names.S.get(p), i, name); },
  glGetAttribLocation(gl, [p, name]) { return gl.getAttribLocation(this.names.S.get(p), name); },
  glBindFragDataLocation() {},
  glGetUniformBlockIndex(gl, [p, name]) { return gl.getUniformBlockIndex(this.names.S.get(p), name); },
  glUniformBlockBinding(gl, [p, i, b]) { gl.uniformBlockBinding(this.names.S.get(p), i, b); },
  glGetUniformLocation(gl, [p, name]) {
    const key = p + ':' + name;
    if (this.locIds.has(key)) return this.locIds.get(key);
    const l = gl.getUniformLocation(this.names.S.get(p), name);
    if (!l) return -1;
    this.locs.push(l); this.locIds.set(key, this.locs.length - 1);
    return this.locs.length - 1;
  },
  glGetActiveUniform(gl, [p, i, max, len, size, type, name]) { const u = gl.getActiveUniform(this.names.S.get(p), i); if (!u) return; ints(size)[0] = u.size; ints(type)[0] = u.type; writeStr(name, u.name, len); },
  glGetActiveAttrib(gl, [p, i, max, len, size, type, name]) { const u = gl.getActiveAttrib(this.names.S.get(p), i); if (!u) return; ints(size)[0] = u.size; ints(type)[0] = u.type; writeStr(name, u.name, len); },
  hzGetIntegerv(gl, [p, out]) { const v = query(gl, p, this), o = ints(out); if (typeof v === 'object') Array.from(v).forEach((x, i) => o[i] = typeof x === 'boolean' ? +x : x); else o[0] = typeof v === 'boolean' ? +v : v; },
  glGetFloatv(gl, [p, out]) { const v = query(gl, p, this), o = floats(out); if (typeof v === 'object') Array.from(v).forEach((x, i) => o[i] = +x); else o[0] = +v; },
  glGetBooleanv(gl, [p, out]) { const v = query(gl, p, this); if (typeof v === 'object') Array.from(v).forEach((x, i) => out[i] = x ? 1 : 0); else out[0] = v ? 1 : 0; },
  glReadPixels(gl, [x, y, w, h, fmt, type, out]) {
    if (!out) return;
    if (fmt === 0x80E1) { // BGRA: read RGBA and swap
      gl.readPixels(x, y, w, h, gl.RGBA, type, out);
      for (let i = 0; i + 3 < out.length; i += 4) { const t = out[i]; out[i] = out[i + 2]; out[i + 2] = t; }
    } else gl.readPixels(x, y, w, h, fmt, type, typed(type, out));
  },
  glCheckFramebufferStatus(gl, [t]) { return gl.checkFramebufferStatus(t); },
  glGetError(gl) { return gl.getError(); },
};
// uniforms: location numbers -> WebGL locations
for (const n of ['1i', '2i', '3i', '4i', '1f', '2f', '3f', '4f']) {
  GLHost.prototype.handlers['glUniform' + n] = function (gl, [l, ...v]) { const loc = this.locs[l]; if (l > 0 && loc) gl['uniform' + n](loc, ...v); };
}
for (const n of ['1iv', '2iv', '3iv', '4iv', '1fv', '2fv', '3fv', '4fv']) {
  GLHost.prototype.handlers['glUniform' + n] = function (gl, [l, count, data]) { const loc = this.locs[l]; if (l > 0 && loc && data) gl['uniform' + n](loc, n.includes('i') ? ints(data) : floats(data)); };
}
for (const n of ['2fv', '3fv', '4fv']) {
  GLHost.prototype.handlers['glUniformMatrix' + n] = function (gl, [l, count, tr, data]) { const loc = this.locs[l]; if (l > 0 && loc && data) gl['uniformMatrix' + n](loc, tr, floats(data)); };
}
function typed(type, b) {
  switch (type) {
    case 0x1406: return new Float32Array(b.buffer, b.byteOffset, b.length >> 2);
    case 0x1403: case 0x140B: case 0x8363: case 0x8033: case 0x8034: return new Uint16Array(b.buffer, b.byteOffset, b.length >> 1);
    case 0x1402: return new Int16Array(b.buffer, b.byteOffset, b.length >> 1);
    case 0x1405: case 0x84FA: case 0x8368: case 0x8C3B: case 0x8C3E: return new Uint32Array(b.buffer, b.byteOffset, b.length >> 2);
    case 0x1404: return new Int32Array(b.buffer, b.byteOffset, b.length >> 2);
    case 0x1400: return new Int8Array(b.buffer, b.byteOffset, b.length);
    default: return b;
  }
}
// desktop texture formats -> WebGL2 (sized internal formats, BGRA swapped)
function texFormat(gl, ifmt, fmt, type, px) {
  if (fmt === 0x80E1 || fmt === 0x80E0) { // BGRA / BGR
    const n = fmt === 0x80E1 ? 4 : 3;
    if (px && type === gl.UNSIGNED_BYTE) { px = px.slice(); for (let i = 0; i + 2 < px.length; i += n) { const t = px[i]; px[i] = px[i + 2]; px[i + 2] = t; } }
    if (type === 0x8367) type = gl.UNSIGNED_BYTE; // UNSIGNED_INT_8_8_8_8_REV is BGRA bytes
    fmt = n === 4 ? gl.RGBA : gl.RGB;
  }
  const map = { 0x1908: gl.RGBA8, 0x1907: gl.RGB8, 0x1903: gl.R8, 0x8227: gl.RG8, 0x1902: gl.DEPTH_COMPONENT24, 0x84F9: gl.DEPTH24_STENCIL8, 4: gl.RGBA8, 3: gl.RGB8, 0x80E1: gl.RGBA8, 0x8C40: gl.SRGB8, 0x8C42: gl.SRGB8_ALPHA8 };
  if (ifmt && type === gl.UNSIGNED_BYTE && map[ifmt]) ifmt = map[ifmt];
  else if (ifmt === 0x1902) { ifmt = type === gl.FLOAT ? gl.DEPTH_COMPONENT32F : gl.DEPTH_COMPONENT24; if (type === gl.UNSIGNED_SHORT) ifmt = gl.DEPTH_COMPONENT16; }
  else if (ifmt === 0x84F9) ifmt = gl.DEPTH24_STENCIL8;
  else if (ifmt === 0x1908 && type === gl.FLOAT) ifmt = gl.RGBA32F;
  else if (ifmt === 0x1908 && type === gl.HALF_FLOAT) ifmt = gl.RGBA16F;
  if (ifmt === gl.DEPTH_COMPONENT24 && type !== gl.UNSIGNED_INT) type = gl.UNSIGNED_INT;
  return [ifmt, fmt, type, px];
}
