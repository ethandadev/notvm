// A buffer that two contexts read as a texture goes, and new ones are made (patches 0036 and 0037). Without either one
// Apple's OpenGL ends the process with a segmentation fault in glBufferData; without 0038 it keeps the memory of the
// buffers. It runs on the Mac, against the library that `scripts/build-virgl.sh` makes, and also looks whether each
// context draws what is in the buffer of the round:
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
#include <mach/mach.h>
#include <sys/uio.h>

#include "virgl_hw.h"
#include "virgl_protocol.h"
#include "virglrenderer.h"

#define ROUNDS 400
#define SIDE 16
#define BUFFER_SIZE (1 << 20)
enum { VERTEX = 1, FRAGMENT, SURFACE, BLEND, DEPTH, RASTERIZER, ELEMENTS, VIEW }; // the objects of a context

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

static uint32_t stream[4096], words;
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
   uint32_t v[512] = { handle, type, strlen(text) + 1, 300, 0 };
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
   // a triangle over the whole picture, in the colour that the buffer begins with
   shader(VERTEX, 0, "VERT\nDCL SV[0], VERTEXID\nDCL OUT[0], POSITION\nDCL TEMP[0..1]\n"
      "IMM[0] FLT32 {4.0, -1.0, 0.0, 1.0}\nIMM[1] INT32 {1, 2, 0, 0}\n"
      "0: USEQ TEMP[0].xy, SV[0].xxxx, IMM[1].xyyy\n1: AND TEMP[0].xy, TEMP[0].xyyy, IMM[0].wwww\n"
      "2: MAD TEMP[1].xy, TEMP[0].xyyy, IMM[0].xxxx, IMM[0].yyyy\n3: MOV TEMP[1].zw, IMM[0].zzzw\n"
      "4: MOV OUT[0], TEMP[1]\n5: END\n");
   shader(FRAGMENT, 1, "FRAG\nDCL OUT[0], COLOR\nDCL SAMP[0]\nDCL SVIEW[0], BUFFER, FLOAT\nDCL TEMP[0]\n"
      "IMM[0] INT32 {0, 0, 0, 0}\n0: TXF TEMP[0], IMM[0].xxxx, SAMP[0], BUFFER\n1: MOV OUT[0], TEMP[0]\n2: END\n");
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

static void new_buffer(uint32_t id)
{
   struct virgl_renderer_resource_create_args a = { .handle = id, .format = VIRGL_FORMAT_R8_UNORM,
      .bind = VIRGL_BIND_SAMPLER_VIEW, .width = BUFFER_SIZE, .height = 1, .depth = 1, .array_size = 1 };
   check(virgl_renderer_resource_create(&a, NULL, 0), "a buffer");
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
   prepare(1);
   prepare(2);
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
   printf("%d rounds, %d wrong\n", 2 * ROUNDS, wrong);
   return wrong != 0;
}
