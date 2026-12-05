#!/usr/bin/env python3
"""Generate HORIZON's OpenGL forwarding layer from one function list.

Outputs:
  win/deps/opengl32_gen.h  C stubs (guest side): pack arguments, hypercall 120
  core/src/glnames.rs      function names by id (host side, for logs/tests)
  web/glspec.js            [name, argument kinds] by id (page side)

Argument kinds:
  i int, u unsigned, e enum, b boolean, f float, d double, z size/offset
  B buffer, T texture, V vertex array, F framebuffer, R renderbuffer,
  S shader, P program, L uniform location     (object names, mapped by the page)
  o pointer used as an offset into a bound buffer (passed as a number)
  in:EXPR / out:EXPR  memory the call reads / writes, EXPR bytes (C, args p0..)
  s  NUL-terminated string (in)
"""
import os

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..')

# (return kind or '', name, [arg kinds])  return kinds: i u b ('' = void)
SPEC = [
    ('', 'glClear', ['u']), ('', 'glClearColor', ['f', 'f', 'f', 'f']), ('', 'glClearDepth', ['d']),
    ('', 'glClearDepthf', ['f']), ('', 'glClearStencil', ['i']), ('', 'glColorMask', ['b', 'b', 'b', 'b']),
    ('', 'glDepthMask', ['b']), ('', 'glStencilMask', ['u']), ('', 'glEnable', ['e']), ('', 'glDisable', ['e']),
    ('b', 'glIsEnabled', ['e']), ('', 'glBlendFunc', ['e', 'e']), ('', 'glBlendFuncSeparate', ['e', 'e', 'e', 'e']),
    ('', 'glBlendEquation', ['e']), ('', 'glBlendEquationSeparate', ['e', 'e']), ('', 'glBlendColor', ['f', 'f', 'f', 'f']),
    ('', 'glDepthFunc', ['e']), ('', 'glDepthRange', ['d', 'd']), ('', 'glDepthRangef', ['f', 'f']),
    ('', 'glCullFace', ['e']), ('', 'glFrontFace', ['e']), ('', 'glViewport', ['i', 'i', 'i', 'i']),
    ('', 'glScissor', ['i', 'i', 'i', 'i']), ('', 'glLineWidth', ['f']), ('', 'glPointSize', ['f']),
    ('', 'glPolygonOffset', ['f', 'f']), ('', 'glPolygonMode', ['e', 'e']), ('', 'glFlush', []), ('', 'glFinish', []),
    ('u', 'glGetError', []), ('', 'glHint', ['e', 'e']), ('', 'glStencilFunc', ['e', 'i', 'u']),
    ('', 'glStencilOp', ['e', 'e', 'e']), ('', 'glStencilFuncSeparate', ['e', 'e', 'i', 'u']),
    ('', 'glStencilOpSeparate', ['e', 'e', 'e', 'e']), ('', 'glStencilMaskSeparate', ['e', 'u']),
    ('', 'glSampleCoverage', ['f', 'b']), ('', 'hzPixelStorei', ['e', 'i']),
    # buffers
    ('', 'glGenBuffers', ['i', 'out:p0*4']), ('', 'glDeleteBuffers', ['i', 'in:p0*4']), ('', 'glBindBuffer', ['e', 'B']),
    ('', 'glBufferData', ['e', 'z', 'in:p1', 'e']), ('', 'glBufferSubData', ['e', 'z', 'z', 'in:p2']),
    ('b', 'glIsBuffer', ['B']), ('', 'glBindBufferBase', ['e', 'u', 'B']), ('', 'glBindBufferRange', ['e', 'u', 'B', 'z', 'z']),
    ('', 'glGetBufferParameteriv', ['e', 'e', 'out:4']), ('', 'glCopyBufferSubData', ['e', 'e', 'z', 'z', 'z']),
    # vertex arrays and drawing
    ('', 'glGenVertexArrays', ['i', 'out:p0*4']), ('', 'glDeleteVertexArrays', ['i', 'in:p0*4']),
    ('', 'glBindVertexArray', ['V']), ('b', 'glIsVertexArray', ['V']), ('', 'glEnableVertexAttribArray', ['u']),
    ('', 'glDisableVertexAttribArray', ['u']), ('', 'glVertexAttribPointer', ['u', 'i', 'e', 'b', 'i', 'o']),
    ('', 'glVertexAttribIPointer', ['u', 'i', 'e', 'i', 'o']), ('', 'glVertexAttribDivisor', ['u', 'u']),
    ('', 'glVertexAttrib1f', ['u', 'f']), ('', 'glVertexAttrib2f', ['u', 'f', 'f']), ('', 'glVertexAttrib3f', ['u', 'f', 'f', 'f']),
    ('', 'glVertexAttrib4f', ['u', 'f', 'f', 'f', 'f']), ('', 'glVertexAttrib4fv', ['u', 'in:16']),
    ('', 'glDrawArrays', ['e', 'i', 'i']), ('', 'glDrawElements', ['e', 'i', 'e', 'o']),
    ('', 'glDrawArraysInstanced', ['e', 'i', 'i', 'i']), ('', 'glDrawElementsInstanced', ['e', 'i', 'e', 'o', 'i']),
    ('', 'glDrawRangeElements', ['e', 'u', 'u', 'i', 'e', 'o']), ('', 'glDrawBuffers', ['i', 'in:p0*4']),
    ('', 'glDrawBuffer', ['e']), ('', 'glReadBuffer', ['e']),
    # textures
    ('', 'glGenTextures', ['i', 'out:p0*4']), ('', 'glDeleteTextures', ['i', 'in:p0*4']), ('', 'glBindTexture', ['e', 'T']),
    ('b', 'glIsTexture', ['T']), ('', 'glActiveTexture', ['e']), ('', 'glTexParameteri', ['e', 'e', 'i']),
    ('', 'glTexParameterf', ['e', 'e', 'f']), ('', 'glTexParameteriv', ['e', 'e', 'in:16']), ('', 'glTexParameterfv', ['e', 'e', 'in:16']),
    ('', 'glTexImage2D', ['e', 'i', 'i', 'i', 'i', 'i', 'e', 'e', 'in:hz_tex(p3,p4,1,p6,p7)']),
    ('', 'glTexSubImage2D', ['e', 'i', 'i', 'i', 'i', 'i', 'e', 'e', 'in:hz_tex(p4,p5,1,p6,p7)']),
    ('', 'glTexImage3D', ['e', 'i', 'i', 'i', 'i', 'i', 'i', 'e', 'e', 'in:hz_tex(p3,p4,p5,p7,p8)']),
    ('', 'glTexSubImage3D', ['e', 'i', 'i', 'i', 'i', 'i', 'i', 'i', 'e', 'e', 'in:hz_tex(p5,p6,p7,p8,p9)']),
    ('', 'glTexStorage2D', ['e', 'i', 'e', 'i', 'i']), ('', 'glTexStorage3D', ['e', 'i', 'e', 'i', 'i', 'i']),
    ('', 'glCompressedTexImage2D', ['e', 'i', 'e', 'i', 'i', 'i', 'i', 'in:p6']),
    ('', 'glCompressedTexSubImage2D', ['e', 'i', 'i', 'i', 'i', 'i', 'e', 'i', 'in:p7']),
    ('', 'glCopyTexSubImage2D', ['e', 'i', 'i', 'i', 'i', 'i', 'i', 'i']), ('', 'glGenerateMipmap', ['e']),
    # framebuffers
    ('', 'glGenFramebuffers', ['i', 'out:p0*4']), ('', 'glDeleteFramebuffers', ['i', 'in:p0*4']),
    ('', 'glBindFramebuffer', ['e', 'F']), ('b', 'glIsFramebuffer', ['F']),
    ('', 'glFramebufferTexture2D', ['e', 'e', 'e', 'T', 'i']), ('', 'glFramebufferTextureLayer', ['e', 'e', 'T', 'i', 'i']),
    ('', 'glFramebufferRenderbuffer', ['e', 'e', 'e', 'R']), ('u', 'glCheckFramebufferStatus', ['e']),
    ('', 'glGenRenderbuffers', ['i', 'out:p0*4']), ('', 'glDeleteRenderbuffers', ['i', 'in:p0*4']),
    ('', 'glBindRenderbuffer', ['e', 'R']), ('b', 'glIsRenderbuffer', ['R']), ('', 'glRenderbufferStorage', ['e', 'e', 'i', 'i']),
    ('', 'glRenderbufferStorageMultisample', ['e', 'i', 'e', 'i', 'i']),
    ('', 'glBlitFramebuffer', ['i', 'i', 'i', 'i', 'i', 'i', 'i', 'i', 'u', 'e']),
    ('', 'glInvalidateFramebuffer', ['e', 'i', 'in:p1*4']),
    # shaders and programs
    ('u', 'glCreateShader', ['e']), ('', 'glDeleteShader', ['S']), ('', 'hzShaderSource', ['S', 's']),
    ('', 'glCompileShader', ['S']), ('', 'glGetShaderiv', ['S', 'e', 'out:4']),
    ('', 'glGetShaderInfoLog', ['S', 'i', 'out:4', 'out:p1']), ('b', 'glIsShader', ['S']),
    ('u', 'glCreateProgram', []), ('', 'glDeleteProgram', ['P']), ('', 'glAttachShader', ['P', 'S']),
    ('', 'glDetachShader', ['P', 'S']), ('', 'glLinkProgram', ['P']), ('', 'glUseProgram', ['P']),
    ('', 'glValidateProgram', ['P']), ('', 'glGetProgramiv', ['P', 'e', 'out:4']),
    ('', 'glGetProgramInfoLog', ['P', 'i', 'out:4', 'out:p1']), ('b', 'glIsProgram', ['P']),
    ('', 'glBindAttribLocation', ['P', 'u', 's']), ('i', 'glGetAttribLocation', ['P', 's']),
    ('i', 'glGetUniformLocation', ['P', 's']), ('', 'glBindFragDataLocation', ['P', 'u', 's']),
    ('', 'glGetActiveUniform', ['P', 'u', 'i', 'out:4', 'out:4', 'out:4', 'out:p2']),
    ('', 'glGetActiveAttrib', ['P', 'u', 'i', 'out:4', 'out:4', 'out:4', 'out:p2']),
    ('u', 'glGetUniformBlockIndex', ['P', 's']), ('', 'glUniformBlockBinding', ['P', 'u', 'u']),
    # uniforms
    ('', 'glUniform1i', ['L', 'i']), ('', 'glUniform2i', ['L', 'i', 'i']), ('', 'glUniform3i', ['L', 'i', 'i', 'i']),
    ('', 'glUniform4i', ['L', 'i', 'i', 'i', 'i']), ('', 'glUniform1f', ['L', 'f']), ('', 'glUniform2f', ['L', 'f', 'f']),
    ('', 'glUniform3f', ['L', 'f', 'f', 'f']), ('', 'glUniform4f', ['L', 'f', 'f', 'f', 'f']),
    ('', 'glUniform1iv', ['L', 'i', 'in:p1*4']), ('', 'glUniform2iv', ['L', 'i', 'in:p1*8']),
    ('', 'glUniform3iv', ['L', 'i', 'in:p1*12']), ('', 'glUniform4iv', ['L', 'i', 'in:p1*16']),
    ('', 'glUniform1fv', ['L', 'i', 'in:p1*4']), ('', 'glUniform2fv', ['L', 'i', 'in:p1*8']),
    ('', 'glUniform3fv', ['L', 'i', 'in:p1*12']), ('', 'glUniform4fv', ['L', 'i', 'in:p1*16']),
    ('', 'glUniformMatrix2fv', ['L', 'i', 'b', 'in:p1*16']), ('', 'glUniformMatrix3fv', ['L', 'i', 'b', 'in:p1*36']),
    ('', 'glUniformMatrix4fv', ['L', 'i', 'b', 'in:p1*64']),
    # queries and pixels
    ('', 'hzGetIntegerv', ['e', 'out:64']), ('', 'glGetFloatv', ['e', 'out:64']), ('', 'glGetBooleanv', ['e', 'out:16']),
    ('', 'glReadPixels', ['i', 'i', 'i', 'i', 'e', 'e', 'out:hz_texp(p2,p3,1,p4,p5)']),
]

CT = {'i': 'int', 'u': 'unsigned', 'e': 'unsigned', 'b': 'unsigned char', 'f': 'float', 'd': 'double',
      'z': 'i64', 'o': 'const void *', 's': 'const char *'}
RT = {'': 'void', 'i': 'int', 'u': 'unsigned', 'b': 'unsigned char'}


def ctype(k):
    if k.startswith('in:'):
        return 'const void *'
    if k.startswith('out:'):
        return 'void *'
    return CT.get(k, 'unsigned')  # object names are GLuint (L is GLint)


def gen_c():
    out = ['/* Generated by tools/glgen.py: do not edit. */']
    for n, (ret, name, args) in enumerate(SPEC):
        params = ', '.join(f'{("int" if k == "L" else ctype(k))} p{i}' for i, k in enumerate(args)) or 'void'
        body = [f'HZGLP p = {{ {n}, {len(args)} }};']
        nb = 0
        for i, k in enumerate(args):
            if k == 'f':
                body.append(f'p.a[{i}] = hz_fbits(p{i});')
            elif k == 'd':
                body.append(f'p.a[{i}] = hz_dbits(p{i});')
            elif k in ('o',):
                body.append(f'p.a[{i}] = (u64)p{i};')
            elif k == 's' or k.startswith('in:') or k.startswith('out:'):
                expr = f'(p{i} ? hz_strlen(p{i}) + 1 : 0)' if k == 's' else f'(p{i} ? (u64)({k.split(":", 1)[1]}) : 0)'
                body.append(f'p.a[{i}] = {nb}; p.bp[{nb}] = (u64)p{i}; p.bl[{nb}] = {expr};')
                if k.startswith('out:'):
                    body.append(f'p.bdir |= {1 << nb};')
                nb += 1
            elif k in ('i', 'L'):
                body.append(f'p.a[{i}] = (u64)(i64)p{i};')
            else:
                body.append(f'p.a[{i}] = (u64)p{i};')
        body.append(f'p.nb = {nb};')
        call = 'hz_glcall(&p)'
        body.append(f'return ({RT[ret]}){call};' if ret else f'{call};')
        export = 'static' if name.startswith('hz') else 'API'
        out.append(f'{export} {RT[ret]} {name}({params}) {{ {" ".join(body)} }}')
    out.append('static const struct { const char *name; void *fn; } hz_gl_procs[] = {')
    for ret, name, args in SPEC:
        if not name.startswith('hz'):
            out.append(f'    {{ "{name}", (void *){name} }},')
    out.append('};')
    return '\n'.join(out) + '\n'


def gen_rs():
    names = ', '.join(f'"{name}"' for _, name, _ in SPEC)
    return f'//! Generated by tools/glgen.py: do not edit.\n/// OpenGL calls forwarded to the page, by id.\npub const GL_NAMES: &[&str] = &[{names}];\n'


def gen_js():
    rows = ',\n'.join(f"  ['{name}', {[k for k in args]!r}, '{ret}']" for ret, name, args in SPEC)
    return f'// Generated by tools/glgen.py: do not edit.\n// [name, argument kinds, return kind] by call id.\nexport const GL_SPEC = [\n{rows}\n];\n'


for path, text in [('win/deps/opengl32_gen.h', gen_c()), ('core/src/glnames.rs', gen_rs()), ('web/glspec.js', gen_js())]:
    with open(os.path.join(ROOT, path), 'w') as f:
        f.write(text)
print(len(SPEC), 'GL functions')
