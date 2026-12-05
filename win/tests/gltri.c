/* OpenGL 3.3 core through WGL, the way games set it up: window, pixel
   format, legacy context -> wglCreateContextAttribsARB, shaders, VBO/VAO,
   a green triangle on blue, read back two pixels. */
#include <windows.h>
#include <GL/gl.h>
#include <stdio.h>
typedef char GLchar; typedef ptrdiff_t GLsizeiptr;
#define GL_ARRAY_BUFFER 0x8892
#define GL_STATIC_DRAW 0x88E4
#define GL_VERTEX_SHADER 0x8B31
#define GL_FRAGMENT_SHADER 0x8B30
#define GL_COMPILE_STATUS 0x8B81
#define GL_LINK_STATUS 0x8B82
#define F(ret, name, args) static ret (APIENTRY *name) args;
F(void, glGenBuffers, (GLsizei, GLuint *)) F(void, glBindBuffer, (GLenum, GLuint))
F(void, glBufferData, (GLenum, GLsizeiptr, const void *, GLenum)) F(void, glGenVertexArrays, (GLsizei, GLuint *))
F(void, glBindVertexArray, (GLuint)) F(void, glEnableVertexAttribArray, (GLuint))
F(void, glVertexAttribPointer, (GLuint, GLint, GLenum, GLboolean, GLsizei, const void *))
F(GLuint, glCreateShader, (GLenum)) F(void, glShaderSource, (GLuint, GLsizei, const GLchar *const *, const GLint *))
F(void, glCompileShader, (GLuint)) F(void, glGetShaderiv, (GLuint, GLenum, GLint *))
F(void, glGetShaderInfoLog, (GLuint, GLsizei, GLsizei *, GLchar *)) F(GLuint, glCreateProgram, (void))
F(void, glAttachShader, (GLuint, GLuint)) F(void, glLinkProgram, (GLuint)) F(void, glGetProgramiv, (GLuint, GLenum, GLint *))
F(void, glUseProgram, (GLuint)) F(GLint, glGetUniformLocation, (GLuint, const GLchar *)) F(void, glUniform4f, (GLint, GLfloat, GLfloat, GLfloat, GLfloat))
typedef HGLRC (WINAPI *CCA)(HDC, HGLRC, const int *);
static const char *vs = "#version 330 core\nlayout(location = 0) in vec2 pos;\nvoid main() { gl_Position = vec4(pos, 0.0, 1.0); }\n";
static const char *fs = "#version 330 core\nuniform vec4 tint;\nout vec4 color;\nvoid main() { color = tint; }\n";
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcA(h, m, w, l); }
static GLuint shader(GLenum t, const char *src) {
    GLuint s = glCreateShader(t); GLint ok = 0;
    glShaderSource(s, 1, &src, NULL); glCompileShader(s); glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
    if (!ok) { char log[512]; glGetShaderInfoLog(s, 512, NULL, log); printf("shader error: %s\n", log); }
    return s;
}
int main(void) {
    WNDCLASSA wc = { CS_OWNDC, proc, 0, 0, GetModuleHandleA(0), 0, 0, 0, 0, "gltri" };
    RegisterClassA(&wc);
    HWND w = CreateWindowA("gltri", "GL", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 320, 240, 0, 0, wc.hInstance, 0);
    HDC dc = GetDC(w);
    PIXELFORMATDESCRIPTOR pfd = { sizeof pfd, 1, PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, PFD_TYPE_RGBA, 32 };
    pfd.cDepthBits = 24; pfd.cStencilBits = 8;
    SetPixelFormat(dc, ChoosePixelFormat(dc, &pfd), &pfd);
    HGLRC old = wglCreateContext(dc); wglMakeCurrent(dc, old);
    CCA cca = (CCA)wglGetProcAddress("wglCreateContextAttribsARB");
    int attrs[] = { 0x2091, 3, 0x2092, 3, 0x9126, 1, 0 }; /* 3.3 core */
    HGLRC rc = cca(dc, 0, attrs); wglMakeCurrent(dc, rc); wglDeleteContext(old);
#define L(n) *(PROC *)&n = wglGetProcAddress(#n); if (!n) { printf("missing %s\n", #n); return 1; }
    L(glGenBuffers) L(glBindBuffer) L(glBufferData) L(glGenVertexArrays) L(glBindVertexArray) L(glEnableVertexAttribArray)
    L(glVertexAttribPointer) L(glCreateShader) L(glShaderSource) L(glCompileShader) L(glGetShaderiv) L(glGetShaderInfoLog)
    L(glCreateProgram) L(glAttachShader) L(glLinkProgram) L(glGetProgramiv) L(glUseProgram) L(glGetUniformLocation) L(glUniform4f)
    printf("GL %s, GLSL %s\n", glGetString(GL_VERSION), glGetString(0x8B8C));
    GLuint p = glCreateProgram(); GLint ok = 0;
    glAttachShader(p, shader(GL_VERTEX_SHADER, vs)); glAttachShader(p, shader(GL_FRAGMENT_SHADER, fs));
    glLinkProgram(p); glGetProgramiv(p, GL_LINK_STATUS, &ok);
    printf("linked: %d\n", ok);
    float tri[] = { -0.8f, -0.8f, 0.8f, -0.8f, 0.0f, 0.8f };
    GLuint vao, vbo;
    glGenVertexArrays(1, &vao); glBindVertexArray(vao);
    glGenBuffers(1, &vbo); glBindBuffer(GL_ARRAY_BUFFER, vbo);
    glBufferData(GL_ARRAY_BUFFER, sizeof tri, tri, GL_STATIC_DRAW);
    glEnableVertexAttribArray(0); glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 8, 0);
    glUseProgram(p);
    glUniform4f(glGetUniformLocation(p, "tint"), 0.0f, 1.0f, 0.0f, 1.0f);
    unsigned char mid[4] = { 0 }, corner[4] = { 0 };
    for (int f = 0; f < 3; f++) {
        RECT r; GetClientRect(w, &r);
        glViewport(0, 0, r.right, r.bottom);
        glClearColor(0.0f, 0.0f, 1.0f, 1.0f); glClear(GL_COLOR_BUFFER_BIT);
        glDrawArrays(GL_TRIANGLES, 0, 3);
        glReadPixels(r.right / 2, r.bottom / 2, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, mid);
        glReadPixels(2, r.bottom - 3, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, corner);
        SwapBuffers(dc);
    }
    printf("middle %d,%d,%d corner %d,%d,%d error %u\n", mid[0], mid[1], mid[2], corner[0], corner[1], corner[2], glGetError());
    return 0;
}
