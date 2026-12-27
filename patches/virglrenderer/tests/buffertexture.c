// A buffer that two contexts read as a texture goes, and new ones are made (patches 0036 and 0037). Without either one
// Apple's OpenGL ends the process with a segmentation fault in glBufferData; without 0038 it keeps the memory of the
// buffers. It also looks whether each context draws what is in the buffer of the round, and what a draw with 80 textures
// shows (0037 and 0039), and how long vertex buffers take (0038). It runs on the Mac, against the library
// that `scripts/build-virgl.sh` makes:
//
//   V=build/virgl; cc -O1 -I$V/include/virgl -I$V-work/virglrenderer-1.3.0/src $(pkg-config --cflags epoxy) \
//       patches/virglrenderer/tests/buffertexture.c $V/lib/libvirglrenderer.dylib $(pkg-config --libs epoxy) \
//       -framework OpenGL -o build/buffertexture && build/buffertexture
#define GL_SILENCE_DEPRECATION
#include <OpenGL/OpenGL.h>
#include <epoxy/gl.h>
#include <dlfcn.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <mach/mach.h>
#include <sys/uio.h>

#include "virgl_hw.h"
#include "virgl_protocol.h"
#include "virglrenderer.h"

#define ROUNDS 400
#define SIDE 16
#define BUFFER_SIZE (1 << 20)
enum { VERTEX = 1, FRAGMENT, GEOMETRY, CONTROL, EVALUATION, SURFACE, BLEND, DEPTH, RASTERIZER, ELEMENTS, VIEW }; // the objects of a context

static CGLPixelFormatObj format;
static CGLContextObj root;

static void on_fence(void *c, uint32_t f) { (void)c, (void)f; }
static virgl_renderer_gl_context make(void *c, int s, struct virgl_renderer_gl_ctx_param *p)
{
   (void)c, (void)s, (void)p;
   CGLContextObj x = NULL;
   return CGLCreateContext(format, root, &x) ? NULL : x;
}
static void unmake(void *c, virgl_renderer_gl_context x) { (void)c; CGLDestroyContext(x); }
static int current(void *c, int s, virgl_renderer_gl_context x) { (void)c, (void)s; return -CGLSetCurrentContext(x); }
static struct virgl_renderer_callbacks callbacks = {
   .version = 1, .write_fence = on_fence, .create_gl_context = make, .destroy_gl_context = unmake,
   .make_current = current,
};
static void say(enum virgl_log_level_flags l, const char *m, void *u) { (void)l, (void)u; fputs(m, stderr); }

// Apple's core profile knows two extensions only as part of the language: notvm takes their lines out as well
static PFNGLSHADERSOURCEPROC real_source;
static void shader_source(GLuint shader, GLsizei n, const GLchar *const *s, const GLint *len)
{
   static const char *const drop[] = { "#extension GL_ARB_fragment_coord_conventions",
      "#extension GL_ARB_uniform_buffer_object" };
   size_t all = 1;
   for (int i = 0; i < n; i++) all += len && len[i] >= 0 ? (size_t)len[i] : strlen(s[i]);
   char *text = calloc(1, all);
   for (int i = 0; i < n; i++) strncat(text, s[i], len && len[i] >= 0 ? (size_t)len[i] : strlen(s[i]));
   for (int i = 0; i < 2; i++)
      for (char *at; (at = strstr(text, drop[i]));) memcpy(at, "//", 2);
   char *old = strstr(text, "#version 130");
   if (old) old[10] = '4';
   const GLchar *one = text;
   real_source(shader, 1, &one, NULL);
   free(text);
}

static uint32_t stream[16384], words;
static void command(uint32_t what, uint32_t object, uint32_t n, const uint32_t *v)
{
   stream[words++] = VIRGL_CMD0(what, object, n);
   memcpy(stream + words, v, n * 4);
   words += n;
}
#define COMMAND(what, object, ...) \
   command(what, object, sizeof((uint32_t[]){__VA_ARGS__}) / 4, (uint32_t[]){__VA_ARGS__})

static void check(int error, const char *what)
{
   if (!error) return;
   printf("%s failed: %d\n", what, error);
   exit(2);
}
static void submit(uint32_t context)
{
   check(virgl_renderer_submit_cmd(stream, context, words), "a command stream");
   words = 0;
}

static void shader(uint32_t handle, uint32_t type, const char *text)
{
   uint32_t v[2048] = { handle, type, strlen(text) + 1, 2000, 0 };
   strcpy((char *)(v + 5), text);
   command(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SHADER, 5 + (strlen(text) + 4) / 4, v);
   COMMAND(VIRGL_CCMD_BIND_SHADER, 0, handle, type);
}

static uint32_t bits(float f) { uint32_t u; memcpy(&u, &f, 4); return u; }

static uint32_t picture(uint32_t context) { return context; } // the resource a context draws on

static void prepare(uint32_t context)
{
   struct virgl_renderer_resource_create_args a = { .handle = picture(context), .target = 2,
      .format = VIRGL_FORMAT_R8G8B8A8_UNORM, .bind = VIRGL_BIND_RENDER_TARGET | VIRGL_BIND_SAMPLER_VIEW, .width = SIDE,
      .height = SIDE, .depth = 1, .array_size = 1 };
   check(virgl_renderer_context_create(context, 4, "test"), "a context");
   check(virgl_renderer_resource_create(&a, NULL, 0), "a picture");
   virgl_renderer_ctx_attach_resource(context, picture(context));
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SURFACE, SURFACE, picture(context), VIRGL_FORMAT_R8G8B8A8_UNORM, 0, 0);
   COMMAND(VIRGL_CCMD_SET_FRAMEBUFFER_STATE, 0, 1, 0, SURFACE);
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_BLEND, BLEND, 0, 0, 0xfu << 27, 0xfu << 27, 0xfu << 27, 0xfu << 27,
      0xfu << 27, 0xfu << 27, 0xfu << 27, 0xfu << 27);
   COMMAND(VIRGL_CCMD_BIND_OBJECT, VIRGL_OBJECT_BLEND, BLEND);
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_DSA, DEPTH, 0, 0, 0, 0);
   COMMAND(VIRGL_CCMD_BIND_OBJECT, VIRGL_OBJECT_DSA, DEPTH);
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_RASTERIZER, RASTERIZER, 1u << 1 | 1u << 29, bits(1), 0, 0, bits(1), 0, 0, 0);
   COMMAND(VIRGL_CCMD_BIND_OBJECT, VIRGL_OBJECT_RASTERIZER, RASTERIZER);
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_VERTEX_ELEMENTS, ELEMENTS);
   COMMAND(VIRGL_CCMD_BIND_OBJECT, VIRGL_OBJECT_VERTEX_ELEMENTS, ELEMENTS);
   COMMAND(VIRGL_CCMD_SET_VIEWPORT_STATE, 0, 0, bits(SIDE / 2), bits(SIDE / 2), bits(.5f), bits(SIDE / 2),
      bits(SIDE / 2), bits(.5f));
   submit(context);
}

static void prepare_buffer_reader(uint32_t context)
{
   prepare(context);
   // a triangle over the whole picture, in the colour that the buffer begins with
   shader(VERTEX, 0, "VERT\nDCL SV[0], VERTEXID\nDCL OUT[0], POSITION\nDCL TEMP[0..1]\n"
      "IMM[0] FLT32 {4.0, -1.0, 0.0, 1.0}\nIMM[1] INT32 {1, 2, 0, 0}\n"
      "0: USEQ TEMP[0].xy, SV[0].xxxx, IMM[1].xyyy\n1: AND TEMP[0].xy, TEMP[0].xyyy, IMM[0].wwww\n"
      "2: MAD TEMP[1].xy, TEMP[0].xyyy, IMM[0].xxxx, IMM[0].yyyy\n3: MOV TEMP[1].zw, IMM[0].zzzw\n"
      "4: MOV OUT[0], TEMP[1]\n5: END\n");
   shader(FRAGMENT, 1, "FRAG\nDCL OUT[0], COLOR\nDCL SAMP[0]\nDCL SVIEW[0], BUFFER, FLOAT\nDCL TEMP[0]\n"
      "IMM[0] INT32 {0, 0, 0, 0}\n0: TXF TEMP[0], IMM[0].xxxx, SAMP[0], BUFFER\n1: MOV OUT[0], TEMP[0]\n2: END\n");
   submit(context);
}

static void new_buffer_for(uint32_t id, uint32_t bind, uint32_t size)
{
   struct virgl_renderer_resource_create_args a = { .handle = id, .format = VIRGL_FORMAT_R8_UNORM,
      .bind = bind, .width = size, .height = 1, .depth = 1, .array_size = 1 };
   check(virgl_renderer_resource_create(&a, NULL, 0), "a buffer");
}

static void new_buffer(uint32_t id)
{
   new_buffer_for(id, VIRGL_BIND_SAMPLER_VIEW, BUFFER_SIZE);
   for (uint32_t context = 1; context <= 2; context++) virgl_renderer_ctx_attach_resource(context, id);
}

static void draw(uint32_t context, uint32_t buffer)
{
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SAMPLER_VIEW, VIEW, buffer, VIRGL_FORMAT_R32G32B32A32_FLOAT, 0,
      BUFFER_SIZE / 16 - 1, 0 | 1 << 3 | 2 << 6 | 3 << 9);
   COMMAND(VIRGL_CCMD_SET_SAMPLER_VIEWS, 0, 1, 0, VIEW);
   COMMAND(VIRGL_CCMD_DRAW_VBO, 0, 0, 3, 4, 0, 1, 0, 0, 0, 0, 0, 2, 0);
   submit(context);
}

// the context lets go of the buffer; in OpenGL its texture stays bound
static void let_go(uint32_t context)
{
   COMMAND(VIRGL_CCMD_SET_SAMPLER_VIEWS, 0, 1, 0);
   COMMAND(VIRGL_CCMD_DESTROY_OBJECT, VIRGL_OBJECT_SAMPLER_VIEW, VIEW);
   submit(context);
}

// what the process has of the Mac's memory, in MB
static int memory(void)
{
   task_vm_info_data_t info;
   mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
   task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&info, &count);
   return info.phys_footprint >> 20;
}

static int wrong;
static void look(uint32_t context, int round, uint32_t wanted)
{
   uint32_t got[SIDE * SIDE] = {0};
   struct iovec iov = { got, sizeof got };
   struct virgl_box box = { 0, 0, 0, SIDE, SIDE, 1 };
   check(virgl_renderer_transfer_read_iov(picture(context), context, 0, SIDE * 4, 0, &box, 0, &iov, 1), "reading a picture");
   for (int i = 0; i < SIDE * SIDE; i++) {
      if (got[i] != wanted) {
         printf("round %d, context %u: pixel %d is %08x, not %08x\n", round, context, i, got[i], wanted);
         wrong++;
         return;
      }
   }
}

static void play(void)
{
   uint32_t next = 10;
   prepare_buffer_reader(1);
   prepare_buffer_reader(2);
   int before = 0;
   for (int round = 0; round < ROUNDS; round++) {
      if (round == ROUNDS / 4) before = memory();
      uint32_t buffer = next++;
      bool red = round & 1, green = round & 2, blue = round & 4;
      new_buffer(buffer);
      COMMAND(VIRGL_CCMD_RESOURCE_INLINE_WRITE, 0, buffer, 0, 0, 0, 0, 0, 0, 0, 16, 1, 1, bits(red), bits(green), bits(blue),
         bits(1));
      submit(1);
      draw(1, buffer);
      draw(2, buffer);
      uint32_t wanted = 0xff000000u | (blue ? 0xff0000 : 0) | (green ? 0xff00 : 0) | (red ? 0xff : 0);
      // every second round the buffer is gone before anyone looks at what was drawn from it
      bool late = round & 8;
      if (!late) look(1, round, wanted), look(2, round, wanted);
      // the last to let go has its context current when the buffer is deleted; the new ones are made in the other's
      uint32_t last = 1 + (round >> 4) % 2;
      let_go(3 - last);
      let_go(last);
      virgl_renderer_ctx_detach_resource(1, buffer);
      virgl_renderer_ctx_detach_resource(2, buffer);
      COMMAND(VIRGL_CCMD_SET_STENCIL_REF, 0, 0);
      submit(last);
      virgl_renderer_resource_unref(buffer);
      COMMAND(VIRGL_CCMD_SET_STENCIL_REF, 0, 0);
      submit(3 - last);
      for (int i = 0; i < 3; i++) new_buffer(next + i);
      for (int i = 0; i < 3; i++) virgl_renderer_resource_unref(next + i);
      next += 3;
      if (late) look(1, round, wanted), look(2, round, wanted);
   }
   int more = memory() - before;
   printf("%d rounds took %d MB more\n", ROUNDS * 3 / 4, more);
   if (more > 30) wrong++;
}

// 80 textures in one draw, 16 for each kind of shader. OpenGL's units go by vertex, fragment, geometry, control and
// evaluation shader: unit 63, the scratch unit, is the last of the control shader, 64 the first of the evaluation shader
#define TEXTURE(unit) (100 + (unit))
static void sampling_shader(uint32_t handle, uint32_t type, bool buffer, const char *head, const char *body)
{
   static char text[8000];
   int n = snprintf(text, sizeof text, "%sDCL TEMP[0..2]\n", head), line = 0;
   for (int i = 0; i < 16; i++)
      n += snprintf(text + n, sizeof text - n, "DCL SAMP[%d]\nDCL SVIEW[%d], %s, FLOAT\n", i, i, buffer && !i ? "BUFFER" : "2D");
   n += snprintf(text + n, sizeof text - n, "IMM[0] FLT32 {4.0, -1.0, 0.0, 1.0}\nIMM[1] INT32 {1, 2, 0, 0}\n"
      "%d: MOV TEMP[0], IMM[0].zzzz\n", line++);
   for (int i = 0; i < 16; i++, line += 2)
      n += snprintf(text + n, sizeof text - n, "%d: TXF TEMP[1], IMM[1].zzzz, SAMP[%d], %s\n%d: ADD TEMP[0], TEMP[0], TEMP[1]\n",
         line, i, buffer && !i ? "BUFFER" : "2D", line + 1);
   for (char at[200]; *body; body += strlen(at) + 1) {
      snprintf(at, sizeof at, "%.*s", (int)strcspn(body, "\n"), body);
      n += snprintf(text + n, sizeof text - n, "%d: %s\n", line++, at);
   }
   snprintf(text + n, sizeof text - n, "%d: END\n", line);
   shader(handle, type, text);
}

static void evaluation_shader(uint32_t handle, bool buffer)
{
   sampling_shader(handle, 4, buffer, "TESS_EVAL\nPROPERTY TES_PRIM_MODE 4\nPROPERTY TES_SPACING 2\n"
      "PROPERTY TES_VERTEX_ORDER_CW 0\nPROPERTY TES_POINT_MODE 0\nDCL IN[][0], POSITION\nDCL IN[][1], GENERIC[0]\n"
      "DCL SV[0], TESSCOORD\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\n",
      "MUL TEMP[2], SV[0].xxxx, IN[0][0]\nMAD TEMP[2], SV[0].yyyy, IN[1][0], TEMP[2]\n"
      "MAD TEMP[2], SV[0].zzzz, IN[2][0], TEMP[2]\nMOV OUT[0], TEMP[2]\nADD OUT[1], TEMP[0], IN[0][1]\n");
}

static void draw_patch(uint32_t context, const char *what)
{
   COMMAND(VIRGL_CCMD_CLEAR, 0, 4, 0, 0, 0, 0, 0, 0, 0);
   COMMAND(VIRGL_CCMD_DRAW_VBO, 0, 0, 3, 14, 0, 1, 0, 0, 0, 0, 0, 2, 0, 3, 0);
   submit(context);
   int before = wrong;
   look(context, 0, 0xff0000ff);
   printf("80 textures, %s: %s\n", what, wrong == before ? "right" : "WRONG");
}

static void many_textures(uint32_t context)
{
   prepare(context);
   sampling_shader(VERTEX, 0, false, "VERT\nDCL SV[0], VERTEXID\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\n",
      "MOV OUT[1], TEMP[0]\nUSEQ TEMP[0].xy, SV[0].xxxx, IMM[1].xyyy\nAND TEMP[0].xy, TEMP[0].xyyy, IMM[0].wwww\n"
      "MAD TEMP[1].xy, TEMP[0].xyyy, IMM[0].xxxx, IMM[0].yyyy\nMOV TEMP[1].zw, IMM[0].zzzw\nMOV OUT[0], TEMP[1]\n");
   sampling_shader(FRAGMENT, 1, false, "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR\n",
      "ADD OUT[0], TEMP[0], IN[0]\n");
   submit(context);
   sampling_shader(GEOMETRY, 2, false, "GEOM\nPROPERTY GS_INPUT_PRIMITIVE TRIANGLES\n"
      "PROPERTY GS_OUTPUT_PRIMITIVE TRIANGLE_STRIP\nPROPERTY GS_MAX_OUTPUT_VERTICES 3\nPROPERTY GS_INVOCATIONS 1\n"
      "DCL IN[][0], POSITION\nDCL IN[][1], GENERIC[0]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\n",
      "MOV OUT[0], IN[0][0]\nADD OUT[1], TEMP[0], IN[0][1]\nEMIT IMM[1].zzzz\n"
      "MOV OUT[0], IN[1][0]\nADD OUT[1], TEMP[0], IN[1][1]\nEMIT IMM[1].zzzz\n"
      "MOV OUT[0], IN[2][0]\nADD OUT[1], TEMP[0], IN[2][1]\nEMIT IMM[1].zzzz\n");
   sampling_shader(CONTROL, 3, false, "TESS_CTRL\nPROPERTY TCS_VERTICES_OUT 3\nDCL IN[][0], POSITION\n"
      "DCL IN[][1], GENERIC[0]\nDCL SV[0], INVOCATIONID\nDCL OUT[][0], POSITION\nDCL OUT[][1], GENERIC[0]\n"
      "DCL OUT[2], TESSOUTER\nDCL OUT[3], TESSINNER\nDCL ADDR[0]\n",
      "UARL ADDR[0].x, SV[0].xxxx\nMOV OUT[ADDR[0].x][0], IN[ADDR[0].x][0]\n"
      "ADD OUT[ADDR[0].x][1], TEMP[0], IN[ADDR[0].x][1]\n"
      "MOV OUT[2].x, IMM[0].wwww\nMOV OUT[2].y, IMM[0].wwww\nMOV OUT[2].z, IMM[0].wwww\n"
      "MOV OUT[3].x, IMM[0].wwww\n");
   evaluation_shader(EVALUATION, false);
   submit(context);
   // all are black and clear but the one on unit 63, which is red
   for (uint32_t unit = 0; unit < 80; unit++) {
      struct virgl_renderer_resource_create_args a = { .handle = TEXTURE(unit), .target = 2,
         .format = VIRGL_FORMAT_R8G8B8A8_UNORM, .bind = VIRGL_BIND_SAMPLER_VIEW, .width = 1, .height = 1, .depth = 1,
         .array_size = 1 };
      check(virgl_renderer_resource_create(&a, NULL, 0), "a texture");
      virgl_renderer_ctx_attach_resource(context, TEXTURE(unit));
      COMMAND(VIRGL_CCMD_RESOURCE_INLINE_WRITE, 0, TEXTURE(unit), 0, 0, 0, 0, 0, 0, 0, 1, 1, 1,
         unit == 63 ? 0xff0000ff : 0);
      COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SAMPLER_VIEW, TEXTURE(unit), TEXTURE(unit),
         VIRGL_FORMAT_R8G8B8A8_UNORM | 2 << 24, 0, 0, 0 | 1 << 3 | 2 << 6 | 3 << 9);
      COMMAND(VIRGL_CCMD_SET_SAMPLER_VIEWS, 0, unit / 16, unit % 16, TEXTURE(unit));
   }
   submit(context);
   // what this program draws before the first flush does not show, with and without the patches: not looked into
   COMMAND(VIRGL_CCMD_DRAW_VBO, 0, 0, 3, 14, 0, 1, 0, 0, 0, 0, 0, 2, 0, 3, 0);
   submit(context);
   glFinish();
   draw_patch(context, "to begin with");
   // a new texture is made on the scratch unit
   struct virgl_renderer_resource_create_args a = { .handle = 200, .target = 2, .format = VIRGL_FORMAT_R8G8B8A8_UNORM,
      .bind = VIRGL_BIND_SAMPLER_VIEW, .width = 1, .height = 1, .depth = 1, .array_size = 1 };
   check(virgl_renderer_resource_create(&a, NULL, 0), "a texture");
   draw_patch(context, "after one more was made (patch 0037)");
   // a buffer texture on unit 64, then new memory for a buffer in the same context
   evaluation_shader(EVALUATION + 100, true);
   new_buffer(201);
   virgl_renderer_ctx_attach_resource(context, 201);
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SAMPLER_VIEW, 201, 201, VIRGL_FORMAT_R32G32B32A32_FLOAT, 0,
      BUFFER_SIZE / 16 - 1, 0 | 1 << 3 | 2 << 6 | 3 << 9);
   COMMAND(VIRGL_CCMD_SET_SAMPLER_VIEWS, 0, 4, 0, 201);
   submit(context);
   draw_patch(context, "one of them a buffer on unit 64 (patch 0039)");
   for (uint32_t i = 0; i < 100; i++) new_buffer_for(202 + i, VIRGL_BIND_VERTEX_BUFFER, 4096);
   draw_patch(context, "after new buffers (patch 0039)");
}

// how long a buffer lasts, in microseconds: made, filled, drawn from as vertices, let go while still bound in OpenGL
static double short_lived(uint32_t context, uint32_t first, uint32_t bind)
{
   enum { BUFFERS = 3000 };
   uint64_t start = 0;
   for (uint32_t i = 0; i < BUFFERS; i++) {
      if (i == BUFFERS / 10) start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
      uint32_t id = first + i, white = bits(1);
      new_buffer_for(id, bind, 65536);
      virgl_renderer_ctx_attach_resource(context, id);
      COMMAND(VIRGL_CCMD_RESOURCE_INLINE_WRITE, 0, id, 0, 0, 0, 0, 0, 0, 0, 48, 1, 1, white, white, white, white,
         white, white, white, white, white, white, white, white);
      COMMAND(VIRGL_CCMD_SET_VERTEX_BUFFERS, 0, 16, 0, id);
      COMMAND(VIRGL_CCMD_DRAW_VBO, 0, 0, 3, 4, 0, 1, 0, 0, 0, 0, 0, 2, 0);
      submit(context);
      virgl_renderer_ctx_detach_resource(context, id);
      virgl_renderer_resource_unref(id);
   }
   double each = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start) / 1e3 / (BUFFERS - BUFFERS / 10);
   look(context, 0, 0xffffffff);
   return each;
}

static void vertex_buffers(uint32_t context)
{
   prepare(context);
   shader(VERTEX, 0, "VERT\nDCL IN[0]\nDCL SV[0], VERTEXID\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\nDCL TEMP[0..1]\n"
      "IMM[0] FLT32 {4.0, -1.0, 0.0, 1.0}\nIMM[1] INT32 {1, 2, 0, 0}\n"
      "0: USEQ TEMP[0].xy, SV[0].xxxx, IMM[1].xyyy\n1: AND TEMP[0].xy, TEMP[0].xyyy, IMM[0].wwww\n"
      "2: MAD TEMP[1].xy, TEMP[0].xyyy, IMM[0].xxxx, IMM[0].yyyy\n3: MOV TEMP[1].zw, IMM[0].zzzw\n"
      "4: MOV OUT[0], TEMP[1]\n5: MOV OUT[1], IN[0]\n6: END\n");
   shader(FRAGMENT, 1, "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR\n0: MOV OUT[0], IN[0]\n1: END\n");
   COMMAND(VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_VERTEX_ELEMENTS, ELEMENTS + 100, 0, 0, 0, VIRGL_FORMAT_R32G32B32A32_FLOAT);
   COMMAND(VIRGL_CCMD_BIND_OBJECT, VIRGL_OBJECT_VERTEX_ELEMENTS, ELEMENTS + 100);
   submit(context);
   double plain = short_lived(context, 100000, VIRGL_BIND_VERTEX_BUFFER);
   double texture = short_lived(context, 200000, VIRGL_BIND_VERTEX_BUFFER | VIRGL_BIND_SAMPLER_VIEW);
   printf("a short-lived vertex buffer takes %.1f us, one that may be a texture too %.1f us\n", plain, texture);
   if (plain * 2 > texture) wrong++, printf("WRONG: vertex buffers take the way of buffer textures (patch 0038)\n");
}

int main(void)
{
   static const CGLPixelFormatAttribute attributes[] = { kCGLPFAOpenGLProfile,
      (CGLPixelFormatAttribute)kCGLOGLPVersion_GL4_Core, kCGLPFAAccelerated, kCGLPFAAllowOfflineRenderers, 0 };
   GLint n;
   setvbuf(stdout, NULL, _IOLBF, 0);
   if (CGLChoosePixelFormat(attributes, &format, &n) || CGLCreateContext(format, NULL, &root) || CGLSetCurrentContext(root)) {
      printf("no OpenGL 4 here\n");
      return 2;
   }
   virgl_set_log_callback(say, NULL, NULL);
   real_source = (PFNGLSHADERSOURCEPROC)dlsym(RTLD_DEFAULT, "glShaderSource");
   epoxy_glShaderSource = shader_source;
   check(virgl_renderer_init(format, 0, &callbacks), "the library's start");
   play();
   // a guest that starts again: its contexts and resources go, then what the library kept
   virgl_renderer_reset();
   play();
   many_textures(3);
   vertex_buffers(4);
   printf("%d rounds, %d wrong\n", 2 * ROUNDS, wrong);
   return wrong != 0;
}
