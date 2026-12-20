/* Draws adjacency primitives without a geometry shader and checks they come out as the base primitive. */
#define GL_GLEXT_PROTOTYPES
#include <GL/gl.h>
#include <GL/glx.h>
#include <GL/glext.h>
#include <X11/Xlib.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define W 128
#define H 128
static const char *vs = "#version 330\nlayout(location=0) in vec2 p; layout(location=1) in vec3 c; out vec3 vc;\nvoid main(){ gl_Position=vec4(p,0,1); vc=c; }\n";
static const char *fs = "#version 330\nin vec3 vc; out vec4 o; void main(){ o=vec4(vc,1); }\n";
typedef GLXContext (*cca)(Display*, GLXFBConfig, GLXContext, Bool, const int*);

static void pix(unsigned char *out) { glFinish(); glReadPixels(0, 0, W, H, GL_RGBA, GL_UNSIGNED_BYTE, out); }
static void clear(void) { glClearColor(0,0,0,1); glClear(GL_COLOR_BUFFER_BIT); }
static int nonblack(unsigned char *a) { int n = 0; for (int i = 0; i < W*H; i++) if (a[i*4]|a[i*4+1]|a[i*4+2]) n++; return n; }

static GLuint vbo, ebo, ibo;
static unsigned n_idx;

/* positions: a pseudo random walk, so no two primitives look alike */
static float vtx[64][5];
static void upload(int n) {
   for (int i = 0; i < n; i++) {
      vtx[i][0] = ((i * 37) % 19) / 9.5f - 0.95f; vtx[i][1] = ((i * 53) % 23) / 11.5f - 0.95f;
      vtx[i][2] = ((i * 7) % 5) / 4.f; vtx[i][3] = ((i * 3) % 7) / 6.f; vtx[i][4] = ((i * 5) % 3) / 2.f + .3f;
   }
   glBindBuffer(GL_ARRAY_BUFFER, vbo);
   glBufferData(GL_ARRAY_BUFFER, sizeof(vtx), vtx, GL_STATIC_DRAW);
}

static int check(const char *name, GLenum adj, int nadj, GLenum base, int nref, const unsigned *ref_idx, int mode) {
   unsigned char a[W*H*4], b[W*H*4];
   /* the adjacency draw: identity indices 0..nadj-1 (mode 0: arrays, 1: elements, 2: indirect elements) */
   unsigned idx[64]; for (int i = 0; i < nadj; i++) idx[i] = i;
   glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, ebo);
   glBufferData(GL_ELEMENT_ARRAY_BUFFER, sizeof(idx), idx, GL_STATIC_DRAW);
   clear();
   if (mode == 0) glDrawArrays(adj, 0, nadj);
   else if (mode == 1) glDrawElements(adj, nadj, GL_UNSIGNED_INT, 0);
   else {
      unsigned cmd[5] = { nadj, 1, 0, 0, 0 };
      glBindBuffer(GL_DRAW_INDIRECT_BUFFER, ibo);
      glBufferData(GL_DRAW_INDIRECT_BUFFER, sizeof(cmd), cmd, GL_STATIC_DRAW);
      glDrawElementsIndirect(adj, GL_UNSIGNED_INT, 0);
   }
   pix(a);
   /* the reference: the base primitive over the indices it is supposed to use */
   glBufferData(GL_ELEMENT_ARRAY_BUFFER, nref * 4, ref_idx, GL_STATIC_DRAW);
   clear();
   glDrawElements(base, nref, GL_UNSIGNED_INT, 0);
   pix(b);
   int same = !memcmp(a, b, sizeof(a));
   printf("%-34s %-8s %s (%d pixels)\n", name, mode == 0 ? "arrays" : mode == 1 ? "elements" : "indirect", same ? "ok" : "DIFFERENT", nonblack(b));
   return same ? 0 : 1;
}

int main(void) {
   Display *d = XOpenDisplay(NULL);
   int attr[] = { GLX_RGBA, GLX_DOUBLEBUFFER, 0 };
   XVisualInfo *vi = glXChooseVisual(d, 0, attr);
   XSetWindowAttributes swa = { .colormap = XCreateColormap(d, RootWindow(d, 0), vi->visual, AllocNone) };
   Window w = XCreateWindow(d, RootWindow(d, 0), 0, 0, W, H, 0, vi->depth, InputOutput, vi->visual, CWColormap, &swa);
   XMapWindow(d, w);
   GLXContext cx = glXCreateContext(d, vi, 0, True);
   glXMakeCurrent(d, w, cx);
   printf("%s | %s\n", glGetString(GL_RENDERER), glGetString(GL_VERSION));
   GLuint vao; glGenVertexArrays(1, &vao); glBindVertexArray(vao);
   glGenBuffers(1, &vbo); glGenBuffers(1, &ebo); glGenBuffers(1, &ibo);
   upload(64);
   glBindBuffer(GL_ARRAY_BUFFER, vbo);
   glVertexAttribPointer(0, 2, GL_FLOAT, 0, 20, (void*)0); glEnableVertexAttribArray(0);
   glVertexAttribPointer(1, 3, GL_FLOAT, 0, 20, (void*)8); glEnableVertexAttribArray(1);
   GLuint p = glCreateProgram();
   GLuint s1 = glCreateShader(GL_VERTEX_SHADER), s2 = glCreateShader(GL_FRAGMENT_SHADER);
   glShaderSource(s1, 1, &vs, 0); glCompileShader(s1); glShaderSource(s2, 1, &fs, 0); glCompileShader(s2);
   glAttachShader(p, s1); glAttachShader(p, s2); glLinkProgram(p); glUseProgram(p);
   glViewport(0, 0, W, H);
   int bad = 0;
   for (int mode = 0; mode < 3; mode++) {
      { unsigned r[] = { 1,2, 5,6, 9,10 }; bad += check("LINES_ADJACENCY x3", GL_LINES_ADJACENCY, 12, GL_LINES, 6, r, mode); }
      { unsigned r[] = { 1,2, 2,3, 3,4, 4,5, 5,6 }; bad += check("LINE_STRIP_ADJACENCY n=8", GL_LINE_STRIP_ADJACENCY, 8, GL_LINES, 10, r, mode); }
      { unsigned r[] = { 0,2,4, 6,8,10, 12,14,16 }; bad += check("TRIANGLES_ADJACENCY x3", GL_TRIANGLES_ADJACENCY, 18, GL_TRIANGLES, 9, r, mode); }
      /* strip: tri i is (2i,2i+2,2i+4) for even i and (2i+2,2i,2i+4) for odd i */
      { unsigned r[] = { 0,2,4, 4,2,6, 4,6,8, 8,6,10 }; bad += check("TRIANGLE_STRIP_ADJACENCY n=14", GL_TRIANGLE_STRIP_ADJACENCY, 14, GL_TRIANGLES, 12, r, mode); }
   }
   printf("GL error: 0x%x\n", glGetError());
   printf(bad ? "FAIL: %d\n" : "all ok\n", bad);
   return bad;
}
