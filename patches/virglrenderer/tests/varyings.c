// What passes into and between the stages of a shader, drawn in a guest: clip distances in every stage, the sample
// mask, arrays of varyings and constant attributes. Each case fills one tile of a sheet. Run it on the virtual GPU and on Mesa's llvmpipe
// (LIBGL_ALWAYS_SOFTWARE=1) and compare the two sheets with compare.py.
//
//   cc -O1 -o varyings varyings.c -lEGL -lepoxy
//   ./varyings sheet.ppm
#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SIDE 64
#define COLUMNS 6
#define ROWS 5

static unsigned char sheet[ROWS * SIDE][COLUMNS * SIDE][3];
static int tile;

struct program {
   const char *name, *vs, *tcs, *tes, *gs, *fs;
   int planes;  // how many clip distances to enable
   int samples; // of the target, 0 for none
};

#define V330 "#version 330 core\n"
#define V410 "#version 410 core\n"
#define AOA "#extension GL_ARB_arrays_of_arrays : require\n"
// a triangle that covers the whole target
#define CORNER "vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2) * 2.0 - 1.0; gl_Position = vec4(p, 0.0, 1.0);\n"
#define GREEN V330 "out vec4 c; void main() { c = vec4(0.0, 1.0, 0.0, 1.0); }\n"
#define PLAIN_VS V330 "void main() { " CORNER "}\n"

static const struct program programs[] = {
   {"clip-one", V330 "out float gl_ClipDistance[1];\nvoid main() { " CORNER " gl_ClipDistance[0] = p.x; }\n",
    0, 0, 0, GREEN, 1, 0},
   {"clip-six",
    V330 "out float gl_ClipDistance[6];\nvoid main() { " CORNER
    " gl_ClipDistance[0] = p.x + 0.8; gl_ClipDistance[1] = 0.8 - p.x; gl_ClipDistance[2] = p.y + 0.8;\n"
    " gl_ClipDistance[3] = 0.8 - p.y; gl_ClipDistance[4] = p.x + p.y + 1.0; gl_ClipDistance[5] = 1.0 - p.x - p.y; }\n",
    0, 0, 0, GREEN, 6, 0},
   {"clip-index",
    V330 "uniform int planes;\nout float gl_ClipDistance[4];\nvoid main() { " CORNER
    " for (int i = 0; i < planes; i++) gl_ClipDistance[i] = ((i & 1) == 0 ? p.x : p.y) * ((i & 2) == 0 ? 1.0 : -1.0)"
    " + 0.5; }\n",
    0, 0, 0, GREEN, 4, 0},
   {"clip-geometry", PLAIN_VS, 0, 0,
    V330 "layout(triangles) in; layout(triangle_strip, max_vertices = 3) out;\nout float gl_ClipDistance[2];\n"
    "void main() { for (int i = 0; i < 3; i++) { gl_Position = gl_in[i].gl_Position;\n"
    " gl_ClipDistance[0] = gl_Position.x; gl_ClipDistance[1] = gl_Position.y; EmitVertex(); } }\n",
    GREEN, 2, 0},
   {"clip-through-geometry",
    V330 "out float gl_ClipDistance[2];\nvoid main() { " CORNER
    " gl_ClipDistance[0] = p.x; gl_ClipDistance[1] = -p.y; }\n",
    0, 0,
    V330 "layout(triangles) in; layout(triangle_strip, max_vertices = 3) out;\nout float gl_ClipDistance[2];\n"
    "void main() { for (int i = 0; i < 3; i++) { gl_Position = gl_in[i].gl_Position;\n"
    " gl_ClipDistance[0] = gl_in[i].gl_ClipDistance[0]; gl_ClipDistance[1] = gl_in[i].gl_ClipDistance[1];\n"
    " EmitVertex(); } }\n",
    GREEN, 2, 0},
   {"clip-tess", PLAIN_VS,
    V410 "layout(vertices = 3) out;\nvoid main() { gl_out[gl_InvocationID].gl_Position = gl_in[gl_InvocationID].gl_Position;\n"
    " gl_TessLevelOuter[0] = 2.0; gl_TessLevelOuter[1] = 2.0; gl_TessLevelOuter[2] = 2.0; gl_TessLevelInner[0] = 2.0; }\n",
    V410 "layout(triangles) in;\nout float gl_ClipDistance[2];\n"
    "void main() { gl_Position = gl_TessCoord.x * gl_in[0].gl_Position + gl_TessCoord.y * gl_in[1].gl_Position\n"
    " + gl_TessCoord.z * gl_in[2].gl_Position; gl_ClipDistance[0] = -gl_Position.x; gl_ClipDistance[1] = gl_Position.y; }\n",
    0, GREEN, 2, 0},
   {"clip-through-tess",
    V410 "out float gl_ClipDistance[1];\nvoid main() { " CORNER " gl_ClipDistance[0] = p.x - p.y; }\n",
    V410 "layout(vertices = 3) out;\n"
    "void main() { gl_out[gl_InvocationID].gl_Position = gl_in[gl_InvocationID].gl_Position;\n"
    " gl_out[gl_InvocationID].gl_ClipDistance[0] = gl_in[gl_InvocationID].gl_ClipDistance[0];\n"
    " gl_TessLevelOuter[0] = 2.0; gl_TessLevelOuter[1] = 2.0; gl_TessLevelOuter[2] = 2.0; gl_TessLevelInner[0] = 2.0; }\n",
    V410 "layout(triangles) in;\nout float gl_ClipDistance[1];\n"
    "void main() { gl_Position = gl_TessCoord.x * gl_in[0].gl_Position + gl_TessCoord.y * gl_in[1].gl_Position\n"
    " + gl_TessCoord.z * gl_in[2].gl_Position; gl_ClipDistance[0] = gl_TessCoord.x * gl_in[0].gl_ClipDistance[0]\n"
    " + gl_TessCoord.y * gl_in[1].gl_ClipDistance[0] + gl_TessCoord.z * gl_in[2].gl_ClipDistance[0]; }\n",
    0, GREEN, 1, 0},
   {"clip-read-in-fragment",
    V330 "out float gl_ClipDistance[2];\nvoid main() { " CORNER
    " gl_ClipDistance[0] = p.x * 0.5 + 0.5; gl_ClipDistance[1] = p.y * 0.5 + 0.5; }\n",
    0, 0, 0,
    V330 "in float gl_ClipDistance[2];\nout vec4 c;\nvoid main() { c = vec4(gl_ClipDistance[0], gl_ClipDistance[1], 0.0, 1.0); }\n",
    2, 0},
   {"mask-out", PLAIN_VS, 0, 0, 0,
    V410 "out vec4 c; void main() { gl_SampleMask[0] = 0x5; c = vec4(0.0, 1.0, 0.0, 1.0); }\n", 0, 4},
   {"mask-by-pixel", PLAIN_VS, 0, 0, 0,
    V410 "out vec4 c; void main() { gl_SampleMask[0] = gl_FragCoord.x < 32.0 ? 0x1 : 0x7; c = vec4(0.0, 1.0, 0.0, 1.0); }\n",
    0, 4},
   {"mask-without-samples", PLAIN_VS, 0, 0, 0,
    V410 "out vec4 c; void main() { gl_SampleMask[0] = gl_FragCoord.x < 32.0 ? 0 : -1; c = vec4(0.0, 1.0, 0.0, 1.0); }\n",
    0, 0},
   {"mask-in", PLAIN_VS, 0, 0, 0,
    "#version 410 core\n#extension GL_ARB_gpu_shader5 : require\nout vec4 c;\n"
    "void main() { c = vec4(0.0, float(bitCount(gl_SampleMaskIn[0])) / 4.0, 0.0, 1.0); }\n",
    0, 4},
   {"array",
    V330 "out vec4 v[4];\nvoid main() { " CORNER
    " for (int i = 0; i < 4; i++) v[i] = vec4(float(i) / 3.0, p.x * 0.5 + 0.5, p.y * 0.5 + 0.5, 1.0); }\n",
    0, 0, 0,
    V330 "in vec4 v[4];\nout vec4 c;\nvoid main() { c = v[int(gl_FragCoord.x) / 16]; }\n", 0, 0},
   {"array-flat-int",
    V330 "flat out ivec2 v[3];\nout float t;\nvoid main() { " CORNER
    " t = p.x * 0.5 + 0.5; for (int i = 0; i < 3; i++) v[i] = ivec2(i * 100, 255 - i * 100); }\n",
    0, 0, 0,
    V330 "flat in ivec2 v[3];\nin float t;\nout vec4 c;\nvoid main() { int i = min(int(t * 3.0), 2);\n"
    " c = vec4(vec2(v[i]) / 255.0, t, 1.0); }\n",
    0, 0},
   {"array-matrix",
    V330 "out mat3 m;\nnoperspective out vec3 n[2];\nvoid main() { " CORNER
    " m = mat3(p.x, p.y, 0.25, 0.5, p.x, p.y, p.y, 0.75, p.x); n[0] = vec3(p, 0.0); n[1] = vec3(0.0, p); }\n",
    0, 0, 0,
    V330 "in mat3 m;\nnoperspective in vec3 n[2];\nout vec4 c;\n"
    "void main() { int i = int(gl_FragCoord.y) / 22; c = vec4(abs(m[i]) * 0.5 + abs(n[i & 1]) * 0.5, 1.0); }\n",
    0, 0},
   {"array-geometry",
    V330 "out vec4 v[3];\nvoid main() { " CORNER
    " for (int i = 0; i < 3; i++) v[i] = vec4(float(i == 0), float(i == 1), float(i == 2), 1.0) * (p.x * 0.25 + 0.75); }\n",
    0, 0,
    V330 AOA "layout(triangles) in; layout(triangle_strip, max_vertices = 3) out;\nin vec4 v[][3];\nout vec4 w[3];\n"
    "void main() { for (int i = 0; i < 3; i++) { gl_Position = gl_in[i].gl_Position;\n"
    " for (int j = 0; j < 3; j++) w[j] = v[i][(j + 1) % 3]; EmitVertex(); } }\n",
    V330 "in vec4 w[3];\nout vec4 c;\nvoid main() { c = w[int(gl_FragCoord.x) / 22]; }\n", 0, 0},
   {"array-tess",
    V410 "out vec4 v[2];\nvoid main() { " CORNER " v[0] = vec4(p * 0.5 + 0.5, 0.0, 1.0); v[1] = vec4(0.0, p * 0.5 + 0.5, 1.0); }\n",
    V410 AOA "layout(vertices = 3) out;\nin vec4 v[][2];\nout vec4 w[][2];\npatch out vec4 tint[2];\n"
    "void main() { gl_out[gl_InvocationID].gl_Position = gl_in[gl_InvocationID].gl_Position;\n"
    " for (int i = 0; i < 2; i++) w[gl_InvocationID][i] = v[gl_InvocationID][i];\n"
    " tint[0] = vec4(1.0); tint[1] = vec4(0.5);\n"
    " gl_TessLevelOuter[0] = 2.0; gl_TessLevelOuter[1] = 2.0; gl_TessLevelOuter[2] = 2.0; gl_TessLevelInner[0] = 2.0; }\n",
    V410 AOA "layout(triangles) in;\nin vec4 w[][2];\npatch in vec4 tint[2];\nout vec4 u[2];\n"
    "void main() { gl_Position = gl_TessCoord.x * gl_in[0].gl_Position + gl_TessCoord.y * gl_in[1].gl_Position\n"
    " + gl_TessCoord.z * gl_in[2].gl_Position; for (int i = 0; i < 2; i++) u[i] = (gl_TessCoord.x * w[0][i]\n"
    " + gl_TessCoord.y * w[1][i] + gl_TessCoord.z * w[2][i]) * tint[i]; }\n",
    0, V410 "in vec4 u[2];\nout vec4 c;\nvoid main() { c = u[int(gl_FragCoord.x) / 32]; }\n", 0, 0},
   {"block-array",
    V330 "out B { vec4 colour[2]; float f; } o;\nvoid main() { " CORNER
    " o.colour[0] = vec4(p * 0.5 + 0.5, 0.0, 1.0); o.colour[1] = o.colour[0].zxyw; o.f = p.x * 0.5 + 0.5; }\n",
    0, 0, 0,
    V330 "in B { vec4 colour[2]; float f; } i;\nout vec4 c;\nvoid main() { c = i.colour[i.f < 0.5 ? 0 : 1]; }\n", 0, 0},
   {"clip-and-array",
    V330 "out float gl_ClipDistance[1];\nout vec4 v[3];\nvoid main() { " CORNER
    " gl_ClipDistance[0] = 0.5 - p.x; for (int i = 0; i < 3; i++) v[i] = vec4(p * 0.5 + 0.5, float(i) * 0.5, 1.0); }\n",
    0, 0, 0,
    V330 "in vec4 v[3];\nout vec4 c;\nvoid main() { c = v[int(gl_FragCoord.y) / 22]; }\n", 1, 0},
   {"constant-attributes",
    V330 "layout(location = 3) in vec3 r;\nlayout(location = 4) in vec3 g;\nlayout(location = 5) in vec3 b;\n"
    "out vec3 v;\nvoid main() { " CORNER " v = vec3(r.x, g.y, b.z); }\n",
    0, 0, 0, V330 "in vec3 v;\nout vec4 c;\nvoid main() { c = vec4(v, 1.0); }\n", 0, 0},
};

static GLuint shader(GLenum kind, const char *source, const char *name) {
   GLuint s = glCreateShader(kind);
   glShaderSource(s, 1, &source, NULL);
   glCompileShader(s);
   GLint ok = 0;
   glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
   if (!ok) {
      char log[2000];
      glGetShaderInfoLog(s, sizeof log, NULL, log);
      printf("%s: the guest does not compile it: %s\n", name, log);
   }
   return s;
}

static GLuint link_program(const struct program *p, const char *capture) {
   GLuint program = glCreateProgram();
   const char *sources[] = {p->vs, p->tcs, p->tes, p->gs, p->fs};
   const GLenum kinds[] = {GL_VERTEX_SHADER, GL_TESS_CONTROL_SHADER, GL_TESS_EVALUATION_SHADER, GL_GEOMETRY_SHADER,
                           GL_FRAGMENT_SHADER};
   for (int i = 0; i < 5; i++)
      if (sources[i])
         glAttachShader(program, shader(kinds[i], sources[i], p->name));
   if (capture)
      glTransformFeedbackVaryings(program, 1, &capture, GL_INTERLEAVED_ATTRIBS);
   glLinkProgram(program);
   GLint ok = 0;
   glGetProgramiv(program, GL_LINK_STATUS, &ok);
   if (!ok) {
      char log[2000];
      glGetProgramInfoLog(program, sizeof log, NULL, log);
      printf("%s: the guest does not link it: %s\n", p->name, log);
   }
   return program;
}

// A target of its own for every tile, and its picture put into the sheet.
static GLuint target(int samples, GLuint *resolved) {
   GLuint fbo, color;
   glGenFramebuffers(1, &fbo);
   glBindFramebuffer(GL_FRAMEBUFFER, fbo);
   glGenRenderbuffers(1, &color);
   glBindRenderbuffer(GL_RENDERBUFFER, color);
   if (samples)
      glRenderbufferStorageMultisample(GL_RENDERBUFFER, samples, GL_RGBA8, SIDE, SIDE);
   else
      glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8, SIDE, SIDE);
   glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, color);
   *resolved = 0;
   if (samples) {
      GLuint other = target(0, resolved);
      *resolved = other;
      glBindFramebuffer(GL_FRAMEBUFFER, fbo);
   }
   glViewport(0, 0, SIDE, SIDE);
   glClearColor(0.25f, 0.0f, 0.25f, 1.0f);
   glClear(GL_COLOR_BUFFER_BIT);
   return fbo;
}

static void keep(const char *name, GLuint fbo, GLuint resolved) {
   if (resolved) {
      glBindFramebuffer(GL_READ_FRAMEBUFFER, fbo);
      glBindFramebuffer(GL_DRAW_FRAMEBUFFER, resolved);
      glBlitFramebuffer(0, 0, SIDE, SIDE, 0, 0, SIDE, SIDE, GL_COLOR_BUFFER_BIT, GL_NEAREST);
      glBindFramebuffer(GL_FRAMEBUFFER, resolved);
   }
   unsigned char pixels[SIDE][SIDE][4];
   glReadPixels(0, 0, SIDE, SIDE, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
   int x0 = tile % COLUMNS * SIDE, y0 = tile / COLUMNS * SIDE;
   for (int y = 0; y < SIDE; y++)
      for (int x = 0; x < SIDE; x++)
         memcpy(sheet[y0 + y][x0 + x], pixels[SIDE - 1 - y][x], 3);
   unsigned error = glGetError();
   printf("tile %2d %s%s", tile, name, error ? ":" : "\n");
   if (error)
      printf(" GL error 0x%x\n", error);
   tile++;
}

static void draw(const struct program *p) {
   GLuint program = link_program(p, NULL), resolved, fbo = target(p->samples, &resolved);
   glUseProgram(program);
   glUniform1i(glGetUniformLocation(program, "planes"), p->planes);
   for (int i = 0; i < 8; i++)
      (i < p->planes ? glEnable : glDisable)(GL_CLIP_DISTANCE0 + i);
   // no array bound: a driver keeps these together in one buffer, each at its own offset
   glVertexAttrib3f(3, 1.0f, 0.0f, 0.0f);
   glVertexAttrib3f(4, 0.0f, 0.5f, 0.0f);
   glVertexAttrib3f(5, 0.0f, 0.0f, 0.25f);
   if (p->tcs) {
      glPatchParameteri(GL_PATCH_VERTICES, 3);
      glDrawArrays(GL_PATCHES, 0, 3);
   } else {
      glDrawArrays(GL_TRIANGLES, 0, 3);
   }
   keep(p->name, fbo, resolved);
   for (int i = 0; i < 8; i++)
      glDisable(GL_CLIP_DISTANCE0 + i);
}

// The clip distances themselves, written back by transform feedback.
static void captured(void) {
   struct program p = {"clip-captured",
                       V330 "out float gl_ClipDistance[2];\nvoid main() { " CORNER
                       " gl_ClipDistance[0] = float(gl_VertexID) + 0.5; gl_ClipDistance[1] = p.x; }\n",
                       0, 0, 0, GREEN, 0, 0};
   GLuint program = link_program(&p, "gl_ClipDistance"), buffer;
   float values[6] = {0};
   glGenBuffers(1, &buffer);
   glBindBuffer(GL_TRANSFORM_FEEDBACK_BUFFER, buffer);
   glBufferData(GL_TRANSFORM_FEEDBACK_BUFFER, sizeof values, values, GL_STATIC_READ);
   glBindBufferBase(GL_TRANSFORM_FEEDBACK_BUFFER, 0, buffer);
   glUseProgram(program);
   glEnable(GL_RASTERIZER_DISCARD);
   glBeginTransformFeedback(GL_TRIANGLES);
   glDrawArrays(GL_TRIANGLES, 0, 3);
   glEndTransformFeedback();
   glDisable(GL_RASTERIZER_DISCARD);
   glGetBufferSubData(GL_TRANSFORM_FEEDBACK_BUFFER, 0, sizeof values, values);
   printf("clip-captured: %g %g %g %g %g %g, GL error 0x%x\n", values[0], values[1], values[2], values[3], values[4],
          values[5], glGetError());
}

static EGLContext context(EGLDisplay display, int major, int minor, int profile) {
   const EGLint attributes[] = {EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor,
                                EGL_CONTEXT_OPENGL_PROFILE_MASK, profile, EGL_NONE};
   return eglCreateContext(display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, attributes);
}

// The clip planes of the OpenGL that had a fixed pipeline, which a driver turns into clip distances.
static void old_clip_planes(EGLDisplay display) {
   EGLContext old = context(display, 2, 1, EGL_CONTEXT_OPENGL_COMPATIBILITY_PROFILE_BIT);
   if (old == EGL_NO_CONTEXT || !eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, old)) {
      printf("old-clip-plane: no compatibility context\n");
      return;
   }
   for (int shaded = 0; shaded < 2; shaded++) {
      GLuint resolved, fbo = target(0, &resolved);
      const GLdouble plane[] = {1.0, 1.0, 0.0, 0.0};
      glMatrixMode(GL_MODELVIEW);
      glLoadIdentity();
      glClipPlane(GL_CLIP_PLANE0, plane);
      glEnable(GL_CLIP_PLANE0);
      if (shaded) {
         const char *vs = "#version 120\nvoid main() { gl_Position = gl_Vertex; gl_ClipVertex = gl_Vertex.yxzw * vec4(1.0, -1.0, 1.0, 1.0); }\n";
         const char *fs = "#version 120\nvoid main() { gl_FragColor = vec4(0.0, 1.0, 1.0, 1.0); }\n";
         GLuint program = glCreateProgram();
         glAttachShader(program, shader(GL_VERTEX_SHADER, vs, "old-clip-vertex"));
         glAttachShader(program, shader(GL_FRAGMENT_SHADER, fs, "old-clip-vertex"));
         glLinkProgram(program);
         glUseProgram(program);
      }
      glColor3f(1.0f, 1.0f, 0.0f);
      glBegin(GL_TRIANGLES);
      glVertex2f(-1, -1);
      glVertex2f(3, -1);
      glVertex2f(-1, 3);
      glEnd();
      keep(shaded ? "old-clip-vertex" : "old-clip-plane", fbo, resolved);
   }
}

int main(int argc, char **argv) {
   EGLDisplay display = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
   if (!eglInitialize(display, NULL, NULL) || !eglBindAPI(EGL_OPENGL_API)) {
      fprintf(stderr, "no EGL\n");
      return 2;
   }
   EGLContext core = context(display, 4, 1, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT);
   if (core == EGL_NO_CONTEXT || !eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, core)) {
      fprintf(stderr, "no OpenGL 4.1\n");
      return 2;
   }
   printf("renderer: %s, %s\n", glGetString(GL_RENDERER), glGetString(GL_VERSION));
   printf("cull distance offered: %d\n", epoxy_has_gl_extension("GL_ARB_cull_distance"));
   GLuint vao;
   glGenVertexArrays(1, &vao);
   glBindVertexArray(vao);
   int only = argc > 2 ? atoi(argv[2]) : -1;
   for (unsigned i = 0; i < sizeof programs / sizeof programs[0]; i++) {
      if (only >= 0 && (int)i != only) {
         tile++;
         continue;
      }
      draw(&programs[i]);
      fflush(stdout);
   }
   captured();
   old_clip_planes(display);
   FILE *out = fopen(argc > 1 ? argv[1] : "sheet.ppm", "wb");
   fprintf(out, "P6\n%d %d\n255\n", COLUMNS * SIDE, ROWS * SIDE);
   fwrite(sheet, 1, sizeof sheet, out);
   fclose(out);
   return 0;
}
