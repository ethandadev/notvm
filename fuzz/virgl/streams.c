/* Random OpenGL command streams, shaders and resources against virglrenderer on Apple's OpenGL, for libFuzzer.
 *
 * What the fuzzer mutates is not the stream itself, of which nearly all would be refused at its first word, but the
 * choices of a writer of streams: which command, which of a few objects, which number. Most are such as a guest's
 * driver sends, some are not. The gate notvm has before the library (sizes and kinds of resources, `may_host` in
 * virtio_gpu/accel.rs) is here too, so that what is found can be reached by a guest. Loops in shaders and draws of
 * millions are left out: they hang the GPU of the Mac this runs on, which is no fault of the library's memory.
 *
 * scripts/fuzz-virgl.sh builds and runs it. */
#define GL_SILENCE_DEPRECATION
#include <OpenGL/OpenGL.h>
#include <epoxy/gl.h>
#include <stdbool.h>
#include <stdint.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/uio.h>

#include "virgl_hw.h"
#include "virgl_protocol.h"
#include "virglrenderer.h"

#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

/* ---- what the fuzzer chose ---- */
static const uint8_t *in;
static size_t left;

static uint32_t byte(void) { return left ? (left--, *in++) : 0; }
static uint32_t below(uint32_t n) { return n > 256 ? (byte() << 8 | byte()) % n : byte() % n; }
static bool one_in(uint32_t n) { return left && below(n) == n - 1; }

static uint32_t wild(void) {
   static const uint32_t edges[] = { 0, 1, 2, 3, 4, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 255, 256, 1023,
      4095, 4096, 65535, 65536, 0x7ffffff0, 0x7fffffff, 0x80000000, 0xfffffff0, 0xffffffff };
   uint32_t b = byte();
   if (b < COUNT(edges) * 8) return edges[b % COUNT(edges)];
   return b << 24 | byte() << 16 | byte() << 8 | byte();
}
static uint32_t mostly(uint32_t n) { return one_in(40) ? wild() : below(n); }
static uint32_t number(void) {
   static const float f[] = { 0, 1, -1, .5f, 16, 32, 64, 1e9f, -1e9f, 1e-9f };
   if (one_in(24)) return wild();
   uint32_t u;
   memcpy(&u, &f[below(COUNT(f))], 4);
   return u;
}

/* ---- Apple's OpenGL, as crates/notvm-devices/src/virgl.rs gives it to the library ---- */
static CGLPixelFormatObj format;
static CGLContextObj root;

static void on_fence(void *c, uint32_t f) { (void)c, (void)f; }
static virgl_renderer_gl_context make(void *c, int s, struct virgl_renderer_gl_ctx_param *p) {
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
static void quiet(enum virgl_log_level_flags l, const char *m, void *u) {
   (void)l, (void)u;
   if (getenv("SAY")) fputs(m, stderr);
}

static PFNGLSHADERSOURCEPROC real_source;
static void shader_source(GLuint shader, GLsizei n, const GLchar *const *s, const GLint *len) {
   size_t all = 1;
   for (int i = 0; i < n; i++) all += len && len[i] >= 0 ? (size_t)len[i] : strlen(s[i]);
   char *text = calloc(1, all);
   for (int i = 0; i < n; i++) strncat(text, s[i], len && len[i] >= 0 ? (size_t)len[i] : strlen(s[i]));
   static const char *const drop[] = { "#extension GL_ARB_fragment_coord_conventions",
      "#extension GL_ARB_uniform_buffer_object" };
   for (size_t i = 0; i < COUNT(drop); i++)
      for (char *at; (at = strstr(text, drop[i]));) memcpy(at, "//", 2);
   char *old = strstr(text, "#version 130");
   if (old) old[10] = '4';
   const GLchar *one = text;
   real_source(shader, 1, &one, NULL);
   if (getenv("SAY")) fputs(text, stderr);
   free(text);
}

/* ---- the guest's resources ---- */
#define RESOURCES 20
struct resource {
   bool made;
   struct iovec *iov;
   int pieces;
} resources[RESOURCES + 1];

static uint32_t a_format(void) {
   static const uint16_t common[] = { VIRGL_FORMAT_B8G8R8A8_UNORM, VIRGL_FORMAT_B8G8R8X8_UNORM,
      VIRGL_FORMAT_R8G8B8A8_UNORM, VIRGL_FORMAT_R8_UNORM, VIRGL_FORMAT_R32G32B32A32_FLOAT, VIRGL_FORMAT_R16G16_FLOAT,
      VIRGL_FORMAT_R32_UINT, VIRGL_FORMAT_R8G8B8A8_SINT, VIRGL_FORMAT_Z24_UNORM_S8_UINT, VIRGL_FORMAT_Z32_FLOAT,
      VIRGL_FORMAT_Z16_UNORM, VIRGL_FORMAT_S8_UINT, VIRGL_FORMAT_DXT1_RGB, VIRGL_FORMAT_DXT5_RGBA,
      VIRGL_FORMAT_R32G32B32_FLOAT, VIRGL_FORMAT_R10G10B10A2_UNORM, VIRGL_FORMAT_B5G6R5_UNORM,
      VIRGL_FORMAT_R8G8B8A8_SRGB, VIRGL_FORMAT_Z32_FLOAT_S8X24_UINT, VIRGL_FORMAT_L8_UNORM, VIRGL_FORMAT_A8_UNORM,
      VIRGL_FORMAT_R11G11B10_FLOAT, VIRGL_FORMAT_R16G16B16A16_UNORM,
      VIRGL_FORMAT_R8G8B8_UNORM, VIRGL_FORMAT_BPTC_RGBA_UNORM, VIRGL_FORMAT_ETC2_RGB8 };
   if (one_in(4)) return below(VIRGL_FORMAT_MAX);
   return one_in(60) ? wild() : common[below(COUNT(common))];
}

static uint32_t a_size(uint32_t most) {
   static const uint16_t s[] = { 1, 2, 3, 4, 5, 8, 16, 17, 32, 64, 100, 128, 256, 1024 };
   uint32_t v = s[below(COUNT(s))];
   return v > most ? most : v;
}

static void no_backing(uint32_t id) {
   struct iovec *iov = NULL;
   int n = 0;
   virgl_renderer_resource_detach_iov(id, &iov, &n);
   for (int i = 0; i < resources[id].pieces; i++) free(resources[id].iov[i].iov_base);
   free(resources[id].iov);
   resources[id].iov = NULL;
   resources[id].pieces = 0;
}

/* Memory of the guest's, each piece an allocation of its own so that a step over its end is seen. */
static void backing(uint32_t id, size_t size) {
   struct resource *r = &resources[id];
   if (!r->made) return;
   no_backing(id);
   int n = 1 + (one_in(4) ? below(5) : 0);
   if (one_in(16)) size = below(300);
   r->iov = calloc(n, sizeof(*r->iov));
   for (int i = 0; i < n; i++) {
      size_t part = i == n - 1 ? size - size / n * (n - 1) : size / n;
      r->iov[i] = (struct iovec){ malloc(part), part };
      memset(r->iov[i].iov_base, one_in(2) ? 0 : 0x3f, part);
   }
   r->pieces = n;
   if (virgl_renderer_resource_attach_iov(id, r->iov, n)) {
      for (int i = 0; i < n; i++) free(r->iov[i].iov_base);
      free(r->iov);
      r->iov = NULL;
      r->pieces = 0;
   }
}

static bool too_large(const struct virgl_renderer_resource_create_args *a) {
   /* may_host: a stricter total, as this process keeps many and AddressSanitizer keeps what is freed */
   if (a->last_level > 31 || a->array_size > 1 << 16 || a->depth > 1 << 16) return true;
   double bytes = 16.0 * a->width * (a->target ? (a->height ? a->height : 1.0) * (a->depth ? a->depth : 1) : 1) *
      (a->array_size ? a->array_size : 1) * (a->nr_samples ? a->nr_samples : 1);
   return bytes > (64 << 20);
}

static void unref(uint32_t id) {
   if (!resources[id].made) return;
   no_backing(id);
   virgl_renderer_resource_unref(id);
   resources[id].made = false;
}

static void resource(uint32_t id) {
   if (resources[id].made) unref(id);
   /* the first ones are buffers, the next pictures to draw on, then depth, then anything */
   uint32_t kind = id <= 6 ? 0 : id <= 12 ? 1 : id <= 14 ? 2 : 3;
   struct virgl_renderer_resource_create_args a = { .handle = id, .depth = 1, .array_size = 1, .height = 1 };
   if (kind == 0) {
      static const uint32_t binds[] = { VIRGL_BIND_VERTEX_BUFFER, VIRGL_BIND_INDEX_BUFFER, VIRGL_BIND_CONSTANT_BUFFER,
         VIRGL_BIND_STREAM_OUTPUT, VIRGL_BIND_SHADER_BUFFER, VIRGL_BIND_SAMPLER_VIEW, VIRGL_BIND_STAGING,
         VIRGL_BIND_CUSTOM, VIRGL_BIND_COMMAND_ARGS, VIRGL_BIND_QUERY_BUFFER };
      a.bind = one_in(12) ? binds[below(COUNT(binds))] : binds[(id - 1) % 6];
      a.format = VIRGL_FORMAT_R8_UNORM;
      a.width = a_size(1024) * a_size(64);
   } else {
      a.target = kind < 3 ? 2 : below(9);
      a.format = kind == 1 && !one_in(3) ? VIRGL_FORMAT_B8G8R8A8_UNORM
         : kind == 2 && !one_in(3) ? VIRGL_FORMAT_Z24_UNORM_S8_UINT : a_format();
      a.bind = kind == 2 ? VIRGL_BIND_DEPTH_STENCIL | VIRGL_BIND_SAMPLER_VIEW
         : VIRGL_BIND_SAMPLER_VIEW | (one_in(3) ? 0 : VIRGL_BIND_RENDER_TARGET);
      if (one_in(12)) a.bind = 1u << below(32) | 1u << below(32);
      a.width = a_size(256);
      a.height = a.target == 1 || a.target == 6 ? 1 : a.target == 4 || a.target == 8 ? a.width : a_size(256);
      a.depth = a.target == 3 ? a_size(16) : 1;
      a.array_size = a.target == 4 ? 6 : a.target == 8 ? 6 * (1 + below(3)) : a.target >= 6 ? 1 + below(6) : 1;
      a.last_level = one_in(3) ? below(8) : 0;
      a.nr_samples = one_in(6) ? below(9) : 0;
      a.flags = below(4) & 1;
   }
   if (one_in(50)) ((uint32_t *)&a)[1 + below(10)] = wild();
   if (too_large(&a)) return;
   resources[id].made = !virgl_renderer_resource_create(&a, NULL, 0);
   if (!resources[id].made) return;
   if (!one_in(8)) backing(id, (size_t)a.width * (a.target ? a.height : 1) * (a.target ? 4 : 1) * a.depth);
   virgl_renderer_ctx_attach_resource(1, id);
   if (one_in(2)) virgl_renderer_ctx_attach_resource(2, id);
}

/* ---- commands ---- */
static uint32_t *stream;
static uint32_t words;
#define MOST 70000

static void w(uint32_t v) { if (words < MOST) stream[words++] = v; }
static uint32_t start(void) { w(0); return words; }
static void end(uint32_t from, uint32_t command, uint32_t object) {
   uint32_t length = words - from;
   if (one_in(80)) length = wild() & 0xffff;
   stream[from - 1] = VIRGL_CMD0(command, object, length);
}

/* Eight objects of each kind, whose numbers say their kind. */
static uint32_t object(uint32_t kind) { return one_in(60) ? mostly(110) : kind * 8 + 1 + below(8); }
static uint32_t res(uint32_t from, uint32_t to) { return one_in(20) ? mostly(RESOURCES + 2) : from + below(to - from + 1); }
static uint32_t stage(void) { return one_in(60) ? wild() : one_in(4) ? below(6) : below(2); }

static char text[16384];
static size_t said;
static void say(const char *f, ...) {
   va_list a;
   va_start(a, f);
   if (said < sizeof(text)) said += vsnprintf(text + said, sizeof(text) - said, f, a);
   va_end(a);
   if (said >= sizeof(text)) said = sizeof(text) - 1;
}

static const char *const semantics[] = { "GENERIC", "GENERIC", "GENERIC", "GENERIC", "COLOR", "BCOLOR", "FOG", "PSIZE",
   "TEXCOORD", "PCOORD", "CLIPDIST", "CULLDIST", "CLIPVERTEX", "FACE", "EDGEFLAG", "PRIM_ID", "LAYER", "VIEWPORT_INDEX",
   "PATCH", "TESSOUTER", "TESSINNER", "STENCIL", "SAMPLEMASK", "NORMAL", "POSITION" };
static const char *const values[] = { "INSTANCEID", "VERTEXID", "VERTEXID_NOBASE", "BASEVERTEX", "PRIM_ID",
   "INVOCATIONID", "TESSCOORD", "SAMPLEID", "SAMPLEPOS", "SAMPLEMASK", "FACE", "VERTICESIN", "HELPER_INVOCATION",
   "GRID_SIZE", "BLOCK_ID", "THREAD_ID", "BASEINSTANCE", "DRAWID", "POSITION", "TESSOUTER", "TESSINNER" };
static const char *const targets[] = { "2D", "1D", "3D", "CUBE", "RECT", "BUFFER", "SHADOW1D", "SHADOW2D", "SHADOWRECT",
   "1D_ARRAY", "2D_ARRAY", "SHADOW1D_ARRAY", "SHADOW2D_ARRAY", "SHADOWCUBE", "2D_MSAA", "2D_ARRAY_MSAA", "CUBEARRAY",
   "SHADOWCUBEARRAY", "UNKNOWN" };
static const char *const kinds[] = { "FLOAT", "SINT", "UINT", "UNORM", "SNORM" };
static const char *const one[] = { "MOV", "ARL", "LIT", "RCP", "RSQ", "EXP", "LOG", "SQRT", "FRC", "FLR", "ROUND", "EX2",
   "LG2", "COS", "SIN", "DDX", "DDY", "CEIL", "TRUNC", "SSG", "I2F", "U2F", "F2I", "F2U", "INEG", "NOT", "IABS", "ISSG",
   "UARL", "BREV", "POPC", "LSB", "IMSB", "UMSB", "F2D", "D2F", "INTERP_CENTROID", "PK2H", "UP2H", "DDX_FINE", "DNEG",
   "DRCP", "DSQRT", "DFRAC", "D2I", "I2D" };
static const char *const two[] = { "MUL", "ADD", "DP3", "DP4", "DP2", "DST", "MIN", "MAX", "SLT", "SGE", "SEQ", "SNE",
   "SGT", "SLE", "POW", "SUB", "AND", "OR", "XOR", "SHL", "ISHR", "USHR", "UADD", "UMUL", "UDIV", "UMOD", "IDIV", "MOD",
   "IMAX", "IMIN", "UMAX", "UMIN", "ISGE", "ISLT", "USEQ", "USNE", "USGE", "USLT", "FSEQ", "FSNE", "FSLT", "FSGE",
   "IMUL_HI", "UMUL_HI", "INTERP_SAMPLE", "INTERP_OFFSET", "DADD", "DMUL", "DSLT", "DIV" };
static const char *const three[] = { "MAD", "LRP", "CMP", "UCMP", "UMAD", "FMA", "IBFE", "UBFE", "DMAD" };
static const char *const textures[] = { "TEX", "TXP", "TXB", "TXL", "TXF", "TXQ", "TXQS", "LODQ", "TEX_LZ", "TXF_LZ" };
static const char *const memories[] = { "LOAD", "STORE", "RESQ", "ATOMUADD", "ATOMXCHG", "ATOMAND", "ATOMUMAX" };

struct declared { uint32_t ins, outs, temps, constants, samplers, immediates, values, images, buffers; bool address; };

static void mask(void) {
   static const char *const m[] = { "", ".x", ".xy", ".xyz", ".w", ".yz", ".y", ".zw" };
   say("%s", m[below(COUNT(m))]);
}
static uint32_t index_of(uint32_t n) { return one_in(100) ? wild() : n ? below(n) : 0; }
static void swizzle(void) {
   if (one_in(3)) say(".%c%c%c%c", "xyzw"[below(4)], "xyzw"[below(4)], "xyzw"[below(4)], "xyzw"[below(4)]);
}
static void source(const struct declared *d, uint32_t type) {
   if (one_in(6)) say("-");
   bool both = one_in(12);
   if (both) say("|");
   uint32_t pick = below(8);
   if (pick < 3 && d->ins) say(type == 2 || type == 3 || type == 4 ? "IN[%u][%u]" : "IN[%u]",
                               type >= 2 && type <= 4 ? below(3) : index_of(d->ins), index_of(d->ins));
   else if (pick == 3 && d->constants)
      say(d->address && one_in(3) ? "CONST[ADDR[0].x+%u]" : one_in(4) ? "CONST[1][%u]" : "CONST[%u]", index_of(d->constants));
   else if (pick == 4 && d->values) say("SV[%u]", index_of(d->values));
   else if (pick == 5 && d->immediates) say("IMM[%u]", index_of(d->immediates));
   else if (d->address && one_in(8)) say("TEMP[ADDR[0].x+%u]", index_of(d->temps));
   else say("TEMP[%u]", index_of(d->temps));
   swizzle();
   if (both) say("|");
}
static void sink(const struct declared *d, uint32_t type) {
   if (one_in(4) && d->outs) say(type == 3 && one_in(2) ? "OUT[SV[0].x][%u]" : "OUT[%u]", index_of(d->outs));
   else if (d->address && one_in(8)) say("ADDR[0]");
   else say("TEMP[%u]", index_of(d->temps));
   mask();
}

static void shader_text(uint32_t type) {
   static const char *const names[] = { "VERT", "FRAG", "GEOM", "TESS_CTRL", "TESS_EVAL", "COMP" };
   static const char *const files[] = { "TEMP", "IN", "OUT", "SAMP", "SVIEW", "CONST", "IMAGE", "BUFFER" };
   struct declared d = { .temps = 1 + below(6) };
   said = 0;
   uint32_t kind = type < 6 ? type : 0;
   say("%s\n", names[kind]);
   if (kind == 2)
      say("PROPERTY GS_INPUT_PRIMITIVE %s\nPROPERTY GS_OUTPUT_PRIMITIVE %s\nPROPERTY GS_MAX_OUTPUT_VERTICES %u\n",
          one_in(3) ? "POINTS" : "TRIANGLES", one_in(3) ? "POINTS" : "TRIANGLE_STRIP", 1 + below(8));
   if (kind == 2 && one_in(3)) say("PROPERTY GS_INVOCATIONS %u\n", 1 + mostly(4));
   if (kind == 3) say("PROPERTY TCS_VERTICES_OUT %u\n", 1 + mostly(4));
   if (kind == 4) say("PROPERTY TES_PRIM_MODE %s\n", one_in(3) ? "QUADS" : "TRIANGLES");
   if (kind == 5) say("PROPERTY CS_FIXED_BLOCK_WIDTH 4\nPROPERTY CS_FIXED_BLOCK_HEIGHT 1\nPROPERTY CS_FIXED_BLOCK_DEPTH 1\n");
   if (kind == 1 && one_in(3)) say("PROPERTY FS_COLOR0_WRITES_ALL_CBUFS 1\n");
   if (kind == 1 && one_in(6)) say("PROPERTY FS_COORD_ORIGIN %s\n", one_in(2) ? "LOWER_LEFT" : "UPPER_LEFT");
   if (kind == 1 && one_in(12)) say("PROPERTY FS_COORD_PIXEL_CENTER INTEGER\n");
   if (one_in(12)) say("PROPERTY NUM_CLIPDIST_ENABLED %u\n", mostly(9));
   if (one_in(12)) say("PROPERTY NUM_CULLDIST_ENABLED %u\n", mostly(9));
   uint32_t n = kind == 5 ? 0 : one_in(20) ? below(40) : below(5);
   for (d.ins = 0; d.ins < n; d.ins++) {
      const char *dims = kind >= 2 && kind <= 4 ? "[]" : "";
      if (kind == 0) say("DCL IN[%u]\n", d.ins);
      else if (kind >= 2 && !d.ins) say("DCL IN%s[0], POSITION\n", dims);
      else {
         static const char *const how[] = { ", PERSPECTIVE", ", LINEAR", ", CONSTANT", ", COLOR", ", PERSPECTIVE, CENTROID",
            ", PERSPECTIVE, SAMPLE" };
         say("DCL IN%s[%u], %s[%u]%s\n", dims, d.ins, semantics[below(one_in(3) ? COUNT(semantics) : 5)],
             one_in(30) ? wild() : one_in(4) ? below(40) : d.ins, kind == 1 ? how[below(COUNT(how))] : "");
      }
   }
   n = kind == 5 ? 0 : 1 + (one_in(20) ? below(40) : below(4));
   for (d.outs = 0; d.outs < n; d.outs++) {
      const char *dims = kind == 3 ? "[]" : "";
      if (kind == 1) {
         if (one_in(8)) say("DCL OUT[%u], %s\n", d.outs, one_in(2) ? "POSITION" : one_in(2) ? "STENCIL" : "SAMPLEMASK");
         else say("DCL OUT[%u], COLOR[%u]\n", d.outs, one_in(30) ? wild() : d.outs);
      } else if (!d.outs) say("DCL OUT%s[0], POSITION\n", dims);
      else say("DCL OUT%s[%u], %s[%u]\n", dims, d.outs, semantics[below(one_in(3) ? COUNT(semantics) : 5)],
               one_in(30) ? wild() : one_in(4) ? below(40) : d.outs);
   }
   if (one_in(3)) { d.address = true; say("DCL ADDR[0]\n"); }
   if (one_in(2)) { d.constants = 1 + below(one_in(8) ? 300 : 16); say("DCL CONST[0..%u]\n", d.constants - 1); }
   if (d.constants && one_in(3)) say("DCL CONST[1][0..%u]\n", mostly(16));
   say("DCL TEMP[0..%u]%s\n", d.temps - 1, one_in(8) ? ", LOCAL" : "");
   if (kind == 3 || one_in(4)) {
      n = 1 + below(3);
      if (kind == 3) { say("DCL SV[0], INVOCATIONID\n"); d.values = 1; }
      for (; d.values < n; d.values++) say("DCL SV[%u], %s\n", d.values, values[below(COUNT(values))]);
   }
   if (one_in(2)) {
      n = 1 + (one_in(20) ? below(40) : below(3));
      for (; d.samplers < n; d.samplers++) {
         say("DCL SAMP[%u]\n", d.samplers);
         if (!one_in(8)) say("DCL SVIEW[%u], %s, %s\n", d.samplers, targets[below(one_in(3) ? COUNT(targets) : 3)],
                             kinds[below(COUNT(kinds))]);
      }
   }
   if (one_in(10)) for (n = 1 + below(3); d.images < n; d.images++)
      say("DCL IMAGE[%u], %s, %s, WR\n", one_in(20) ? wild() : d.images, targets[below(COUNT(targets))],
          one_in(2) ? "PIPE_FORMAT_R32_UINT" : "PIPE_FORMAT_R8G8B8A8_UNORM");
   if (one_in(10)) for (n = 1 + below(3); d.buffers < n; d.buffers++) say("DCL BUFFER[%u]\n", one_in(20) ? wild() : d.buffers);
   if (one_in(30)) say("DCL HWATOMIC[0][0..%u]\n", mostly(4));
   if (one_in(20)) say("DCL %s[%u..%u]\n", files[below(COUNT(files))], wild(), wild());
   n = below(4);
   for (; d.immediates < n; d.immediates++) {
      if (one_in(4)) say("IMM[%u] INT32 {%d, 1, 2, 3}\n", d.immediates, (int)wild());
      else if (one_in(4)) say("IMM[%u] UINT32 {%u, 1, 2, 3}\n", d.immediates, wild());
      else say("IMM[%u] FLT32 {0.5, 1.0, %u.0, 0.0}\n", d.immediates, below(100));
   }
   uint32_t line = 0, deep = 0;
   if (kind != 5 && kind != 1) {
      if (kind == 3) say("  %u: MOV OUT[SV[0].x][0], IN[SV[0].x][0]\n", line++);
      else if (kind == 0) say(d.ins ? "  %u: MOV OUT[0], IN[0]\n" : "  %u: MOV OUT[0], TEMP[0]\n", line++);
   }
   for (n = 1 + (one_in(12) ? below(120) : below(10)); n--;) {
      say("  %u: ", line++);
      uint32_t pick = below(16);
      if (pick < 5) { say("%s%s ", one[below(COUNT(one))], one_in(8) ? "_SAT" : ""); sink(&d, kind); say(", "); source(&d, kind); }
      else if (pick < 9) { say("%s ", two[below(COUNT(two))]); sink(&d, kind); say(", "); source(&d, kind); say(", "); source(&d, kind); }
      else if (pick < 10) { say("%s ", three[below(COUNT(three))]); sink(&d, kind); for (int i = 0; i < 3; i++) { say(", "); source(&d, kind); } }
      else if (pick < 12 && d.samplers) {
         say("%s ", textures[below(COUNT(textures))]);
         sink(&d, kind); say(", "); source(&d, kind);
         say(", SAMP[%u], %s\n", index_of(d.samplers), targets[below(one_in(3) ? COUNT(targets) : 3)]);
         continue;
      } else if (pick == 12 && one_in(3)) {
         say("%s ", one_in(2) ? "TXD" : one_in(2) ? "TG4" : one_in(2) ? "TEX2" : "TXL2");
         sink(&d, kind);
         for (int i = 0; i < 3; i++) { say(", "); source(&d, kind); }
         say(", SAMP[%u], %s, <%d,%d,0>\n", index_of(d.samplers), targets[below(COUNT(targets))], (int)below(9) - 4, (int)below(9) - 4);
         continue;
      } else if (pick == 13 && (d.images || d.buffers)) {
         say("%s ", memories[below(COUNT(memories))]);
         sink(&d, kind);
         say(d.images ? ", IMAGE[%u], " : ", BUFFER[%u], ", index_of(d.images ? d.images : d.buffers));
         source(&d, kind); say(", "); source(&d, kind);
         say(d.images ? ", %s, PIPE_FORMAT_R32_UINT" : "", targets[below(COUNT(targets))]);
      } else if (pick == 14) {
         if (deep && one_in(2)) { say("ENDIF"); deep--; }
         else if (deep && one_in(3)) say("ELSE");
         else { say("%s ", one_in(2) ? "IF" : "UIF"); source(&d, kind); say(".xxxx :0"); deep++; }
      } else if (kind == 2) say(one_in(3) ? "ENDPRIM IMM[0].xxxx" : "EMIT IMM[0].xxxx");
      else if (kind == 1 && one_in(2)) say("KILL");
      else if (kind == 1) { say("KILL_IF "); source(&d, kind); }
      else if (one_in(8)) say("BARRIER");
      else { say("MOV "); sink(&d, kind); say(", "); source(&d, kind); }
      say("\n");
   }
   while (deep-- && !one_in(40)) say("  %u: ENDIF\n", line++);
   if (kind == 1) say("  %u: MOV OUT[0], TEMP[0]\n", line++);
   if (kind == 2) say("  %u: MOV OUT[0], IN[0][0]\n  %u: EMIT IMM[0].xxxx\n", line, line + 1), line += 2;
   say("  %u: END\n", line);
   if (one_in(8)) for (n = 1 + below(4); n--;) text[below(said)] = one_in(2) ? "0123456789[]{}.,-:\n x"[below(21)] : byte();
}

static void write_text(const char *t, size_t bytes) {
   uint32_t v;
   for (size_t i = 0; i < (bytes + 3) / 4; i++) {
      v = 0;
      memcpy(&v, t + i * 4, bytes - i * 4 < 4 ? bytes - i * 4 : 4);
      w(v);
   }
}

static void shader(uint32_t handle, uint32_t type) {
   uint32_t at = start(), bytes;
   shader_text(type);
   text[said] = 0;
   bytes = said + 1;
   w(handle);
   w(one_in(80) ? wild() : type);
   w(one_in(80) ? wild() : bytes);
   w(one_in(40) ? wild() : 300 + below(500));
   uint32_t outputs = (type == 0 || type == 2) && one_in(4) ? 1 + (one_in(10) ? mostly(70) : below(4)) : 0;
   w(outputs);
   if (outputs) {
      for (int i = 0; i < 4; i++) w(one_in(20) ? wild() : 4 * below(5));
      for (uint32_t i = 0; i < outputs && i < 80; i++) {
         w(below(5) | below(4) << 8 | (1 + below(4)) << 10 | below(4) << 13 | i * 4 << 16);
         w(below(4) == 3 ? below(4) : 0);
      }
   }
   if (one_in(20) && bytes > 40) {
      /* in two pieces, of which the second may be of anything */
      uint32_t first = 4 * (1 + below(bytes / 4 - 1));
      write_text(text, first);
      end(at, VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SHADER);
      at = start();
      w(handle);
      w(type);
      w((one_in(6) ? wild() : first) | VIRGL_OBJ_SHADER_OFFSET_CONT);
      w(300);
      w(0);
      write_text(text + first, bytes - first);
   } else write_text(text, bytes);
   end(at, VIRGL_CCMD_CREATE_OBJECT, VIRGL_OBJECT_SHADER);
}

static void create(uint32_t kind, uint32_t handle) {
   if (kind == VIRGL_OBJECT_SHADER) { shader(handle, handle > 32 && handle <= 40 ? (handle - 33) % 6 : below(6)); return; }
   uint32_t at = start();
   w(handle);
   switch (kind) {
   case VIRGL_OBJECT_BLEND:
      w(below(32)); w(below(16));
      for (int i = 0; i < 8; i++) w(one_in(4) ? wild() : 0xfu << 27);
      break;
   case VIRGL_OBJECT_RASTERIZER:
      w(one_in(2) ? 1u << 1 | 1u << 29 : wild()); w(number()); w(mostly(256)); w(wild());
      for (int i = 0; i < 4; i++) w(number());
      break;
   case VIRGL_OBJECT_DSA:
      w(one_in(2) ? 0 : byte() | byte() << 8); w(wild()); w(wild()); w(number());
      break;
   case VIRGL_OBJECT_VERTEX_ELEMENTS:
      for (uint32_t n = one_in(20) ? below(40) : below(5); n--;) {
         w(mostly(64)); w(mostly(3)); w(mostly(4)); w(one_in(3) ? a_format() : VIRGL_FORMAT_R32G32B32A32_FLOAT);
      }
      break;
   case VIRGL_OBJECT_SAMPLER_VIEW: {
      uint32_t buffer = one_in(6);
      w(buffer ? 6 : res(7, RESOURCES));
      w((one_in(2) ? VIRGL_FORMAT_B8G8R8A8_UNORM : a_format()) | (one_in(3) ? below(9) << 24 : 2 << 24));
      w(one_in(3) ? mostly(64) | mostly(8) << 16 : 0); w(one_in(3) ? mostly(8) | mostly(8) << 8 : 0);
      w(one_in(3) ? wild() : 0 | 1 << 3 | 2 << 6 | 3 << 9);
      break;
   }
   case VIRGL_OBJECT_SAMPLER_STATE:
      w(wild());
      for (int i = 0; i < 7; i++) w(number());
      break;
   case VIRGL_OBJECT_SURFACE:
   case VIRGL_OBJECT_MSAA_SURFACE: {
      bool deep = (handle - 1) % 8 >= 6;
      w(deep ? res(13, 14) : one_in(4) ? res(7, RESOURCES) : res(7, 12));
      w(one_in(4) ? a_format() : deep ? VIRGL_FORMAT_Z24_UNORM_S8_UINT : VIRGL_FORMAT_B8G8R8A8_UNORM);
      w(one_in(4) ? mostly(8) : 0); w(one_in(4) ? mostly(8) | mostly(8) << 16 : 0);
      if (kind == VIRGL_OBJECT_MSAA_SURFACE) w(mostly(9));
      break;
   }
   case VIRGL_OBJECT_QUERY:
      w(mostly(12) | mostly(4) << 16); w(mostly(64)); w(res(1, 6));
      break;
   case VIRGL_OBJECT_STREAMOUT_TARGET:
      w(one_in(4) ? res(1, 6) : 4); w(one_in(3) ? mostly(256) : 0); w(one_in(3) ? wild() : 4 * below(64));
      break;
   default: w(wild());
   }
   end(at, VIRGL_CCMD_CREATE_OBJECT, kind);
}

static void bind(uint32_t kind) {
   uint32_t at = start();
   w(object(kind));
   end(at, VIRGL_CCMD_BIND_OBJECT, kind);
}

static void box(void) {
   w(one_in(3) ? mostly(64) : 0); w(one_in(3) ? mostly(64) : 0); w(one_in(6) ? mostly(6) : 0);
   w(one_in(40) ? wild() : a_size(256)); w(one_in(40) ? wild() : a_size(256)); w(one_in(6) ? mostly(6) : 1);
}
static uint32_t level(void) { return one_in(6) ? mostly(8) : 0; }

static void draw(void) {
   uint32_t at = start(), indexed = below(2);
   w(one_in(4) ? below(300) : 0);
   w(one_in(12) ? below(65536) : below(64));
   w(one_in(30) ? wild() : below(15));
   w(indexed);
   w(one_in(4) ? below(20) : 1);
   w(one_in(20) ? wild() : 0);
   w(one_in(20) ? mostly(20) : 0);
   w(below(2)); w(wild()); w(0); w(one_in(3) ? wild() : 0xffff);
   w(one_in(20) ? object(VIRGL_OBJECT_STREAMOUT_TARGET) : 0);
   if (one_in(4)) {
      w(one_in(10) ? wild() : 1 + below(4)); w(below(4));
      if (one_in(3)) { w(res(1, 6)); w(mostly(64)); w(mostly(64)); w(1 + below(3)); w(mostly(64)); w(one_in(4) ? res(1, 6) : 0); }
   }
   end(at, VIRGL_CCMD_DRAW_VBO, 0);
}

static void framebuffer(void) {
   uint32_t at = start(), n = one_in(20) ? mostly(9) : 1 + below(2);
   w(n);
   w(one_in(2) ? 0 : VIRGL_OBJECT_SURFACE * 8 + 7 + below(2));
   for (uint32_t i = 0; i < n && i < 12; i++) w(one_in(12) ? 0 : VIRGL_OBJECT_SURFACE * 8 + 1 + below(6));
   end(at, VIRGL_CCMD_SET_FRAMEBUFFER_STATE, 0);
}

static void bind_shaders(void) {
   uint32_t extra = one_in(5) ? below(5) : 0;
   for (uint32_t s = 0; s < 5; s++) {
      if (s > 1 && !(extra & 1 << (s - 2))) continue;
      uint32_t at = start();
      w(one_in(30) ? object(VIRGL_OBJECT_SHADER) : VIRGL_OBJECT_SHADER * 8 + 1 + (s < 2 && one_in(2) ? 6 + s : s));
      w(s);
      end(at, VIRGL_CCMD_BIND_SHADER, 0);
   }
}

static void command(void) {
   uint32_t pick = below(64), at;
   switch (pick) {
   case 0: case 1: case 2: case 3: case 4: case 5: case 6: case 7: case 8: draw(); return;
   case 9: case 10: case 11: {
      uint32_t kind = 1 + below(11);
      uint32_t h = object(kind);
      /* there is one already: the library puts the new one in its place */
      if (kind == VIRGL_OBJECT_SHADER || one_in(2)) {
         at = start(); w(h); end(at, VIRGL_CCMD_DESTROY_OBJECT, kind);
      }
      create(kind, h);
      return;
   }
   case 12: at = start(); w(object(1 + below(11))); end(at, VIRGL_CCMD_DESTROY_OBJECT, 1 + below(11)); return;
   case 13: bind(VIRGL_OBJECT_BLEND); return;
   case 14: bind(VIRGL_OBJECT_RASTERIZER); return;
   case 15: bind(VIRGL_OBJECT_DSA); return;
   case 16: case 17: bind(VIRGL_OBJECT_VERTEX_ELEMENTS); return;
   case 18: case 19: framebuffer(); return;
   case 20: case 21: bind_shaders(); return;
   case 22: case 23:
      at = start();
      for (uint32_t n = one_in(20) ? below(40) : 1 + below(4); n--;) { w(one_in(12) ? mostly(256) : 16); w(one_in(6) ? mostly(256) : 0); w(res(1, 6)); }
      end(at, VIRGL_CCMD_SET_VERTEX_BUFFERS, 0);
      return;
   case 24: case 25:
      at = start();
      w(one_in(8) ? 0 : one_in(4) ? res(1, 6) : 2);
      if (!one_in(16)) { w(one_in(10) ? mostly(6) : 1u << below(3)); w(one_in(6) ? mostly(256) : 0); }
      end(at, VIRGL_CCMD_SET_INDEX_BUFFER, 0);
      return;
   case 26: case 27: case 28:
      at = start();
      w(stage()); w(one_in(6) ? mostly(33) : 0);
      for (uint32_t n = one_in(3) ? 0 : 1 + below(20); n--;) w(object(VIRGL_OBJECT_SAMPLER_VIEW));
      end(at, VIRGL_CCMD_SET_SAMPLER_VIEWS, 0);
      return;
   case 29: case 30:
      at = start();
      w(stage()); w(one_in(6) ? mostly(33) : 0);
      for (uint32_t n = 1 + below(one_in(10) ? 40 : 4); n--;) w(object(VIRGL_OBJECT_SAMPLER_STATE));
      end(at, VIRGL_CCMD_BIND_SAMPLER_STATES, 0);
      return;
   case 31: case 32:
      at = start();
      w(stage()); w(mostly(2));
      for (uint32_t n = 4 * below(one_in(10) ? 300 : 16); n--;) w(n % 7 ? 0x3f800000 : wild());
      end(at, VIRGL_CCMD_SET_CONSTANT_BUFFER, 0);
      return;
   case 33:
      at = start();
      w(stage()); w(mostly(33)); w(one_in(3) ? mostly(256) : 0); w(one_in(6) ? wild() : 16 * below(16)); w(one_in(4) ? res(0, 6) : 3);
      end(at, VIRGL_CCMD_SET_UNIFORM_BUFFER, 0);
      return;
   case 34:
      at = start();
      w(stage()); w(mostly(12));
      for (uint32_t n = 1 + below(one_in(8) ? 40 : 3); n--;) { w(mostly(64)); w(mostly(256)); w(res(0, 6)); }
      end(at, VIRGL_CCMD_SET_SHADER_BUFFERS, 0);
      return;
   case 35:
      at = start();
      w(stage()); w(mostly(12));
      for (uint32_t n = 1 + below(one_in(8) ? 40 : 3); n--;) { w(a_format()); w(mostly(4)); w(mostly(8) | mostly(8) << 16); w(mostly(4)); w(res(0, RESOURCES)); }
      end(at, VIRGL_CCMD_SET_SHADER_IMAGES, 0);
      return;
   case 36:
      at = start();
      w(mostly(12));
      for (uint32_t n = 1 + below(one_in(8) ? 40 : 3); n--;) { w(mostly(64)); w(mostly(256)); w(res(0, 6)); }
      end(at, VIRGL_CCMD_SET_ATOMIC_BUFFERS, 0);
      return;
   case 37: case 38:
      at = start();
      w(one_in(2) ? 4 : below(1024)); for (int i = 0; i < 4; i++) w(number());
      w(0); w(0x3ff00000); w(below(256));
      end(at, VIRGL_CCMD_CLEAR, 0);
      return;
   case 39:
      at = start();
      w(res(7, RESOURCES)); w(level()); box(); for (int i = 0; i < 4; i++) w(wild());
      end(at, VIRGL_CCMD_CLEAR_TEXTURE, 0);
      return;
   case 40:
      at = start();
      w(below(16)); w(one_in(4) ? object(VIRGL_OBJECT_MSAA_SURFACE) : object(VIRGL_OBJECT_SURFACE)); for (int i = 0; i < 4; i++) w(number());
      w(mostly(64)); w(mostly(64)); w(a_size(256)); w(a_size(256));
      end(at, VIRGL_CCMD_CLEAR_SURFACE, 0);
      return;
   case 41: case 42: case 43: {
      uint32_t id = one_in(3) ? res(1, 6) : res(7, RESOURCES);
      at = start();
      w(id); w(level()); w(0); w(one_in(6) ? mostly(256) : 0); w(one_in(10) ? mostly(256) : 0); box();
      if (id <= 6) { stream[words - 2] = 1; }
      for (uint32_t n = one_in(10) ? below(4000) : below(100); n--;) w(0x3f000000 + n);
      end(at, VIRGL_CCMD_RESOURCE_INLINE_WRITE, 0);
      return;
   }
   case 44: case 45: case 46:
      at = start();
      if (one_in(4)) w(wild()); else w((one_in(4) ? 0x30 : 0xf) | below(2) << 8 | below(2) << 10);
      w(0); w(64 | 64 << 16);
      for (int i = 0; i < 2; i++) { w(res(7, RESOURCES)); w(level()); w(one_in(3) ? a_format() : VIRGL_FORMAT_B8G8R8A8_UNORM); box(); }
      end(at, VIRGL_CCMD_BLIT, 0);
      return;
   case 47: case 48: {
      bool buffers = one_in(4);
      at = start();
      w(buffers ? res(1, 6) : res(7, RESOURCES)); w(level()); w(mostly(32)); w(buffers ? 0 : mostly(32)); w(one_in(5) ? mostly(4) : 0);
      w(buffers ? res(1, 6) : res(7, RESOURCES)); w(level()); box();
      if (buffers) stream[words - 2] = 1;
      end(at, VIRGL_CCMD_RESOURCE_COPY_REGION, 0);
      return;
   }
   case 49: case 50: {
      static const uint8_t c[] = { VIRGL_CCMD_BEGIN_QUERY, VIRGL_CCMD_END_QUERY, VIRGL_CCMD_GET_QUERY_RESULT };
      uint32_t which = c[below(3)];
      at = start(); w(object(VIRGL_OBJECT_QUERY)); if (which == VIRGL_CCMD_GET_QUERY_RESULT) w(below(2));
      end(at, which, 0);
      return;
   }
   case 51:
      at = start();
      if (one_in(2)) { w(one_in(2) ? 0 : object(VIRGL_OBJECT_QUERY)); w(below(2)); w(mostly(4)); end(at, VIRGL_CCMD_SET_RENDER_CONDITION, 0); }
      else { w(object(VIRGL_OBJECT_QUERY)); w(res(1, 6)); w(below(2)); w(mostly(4)); w(mostly(64)); w(wild()); end(at, VIRGL_CCMD_GET_QUERY_RESULT_QBO, 0); }
      return;
   case 52: case 53:
      at = start();
      w(one_in(3) ? mostly(16) : 0);
      for (uint32_t n = one_in(20) ? below(20) : below(5); n--;) w(one_in(6) ? 0 : object(VIRGL_OBJECT_STREAMOUT_TARGET));
      end(at, VIRGL_CCMD_SET_STREAMOUT_TARGETS, 0);
      return;
   case 54: {
      static const uint8_t c[] = { VIRGL_CCMD_SET_SUB_CTX, VIRGL_CCMD_CREATE_SUB_CTX, VIRGL_CCMD_DESTROY_SUB_CTX };
      at = start(); w(mostly(4)); end(at, c[below(3)], 0);
      return;
   }
   case 55:
      at = start();
      for (int i = 0; i < 5; i++) w(i < 2 || one_in(5) ? VIRGL_OBJECT_SHADER * 8 + 1 + i : 0);
      w(0);
      end(at, VIRGL_CCMD_LINK_SHADER, 0);
      return;
   case 56: case 57:
      at = start();
      if (one_in(2)) {
         w(res(1, RESOURCES)); w(level()); w(0); w(one_in(4) ? mostly(256) : 0); w(one_in(4) ? mostly(256) : 0); box();
         w(one_in(4) ? mostly(1024) : 0); w(one_in(10) ? wild() : 1 + below(2));
         end(at, VIRGL_CCMD_TRANSFER3D, 0);
      } else {
         w(res(1, RESOURCES)); w(level()); w(0); w(one_in(4) ? mostly(256) : 0); w(one_in(4) ? mostly(256) : 0); box();
         w(res(1, 6)); w(mostly(256)); w(mostly(4));
         end(at, VIRGL_CCMD_COPY_TRANSFER3D, 0);
      }
      return;
   case 58: {
      uint32_t n = one_in(10) ? mostly(20) : 1;
      at = start();
      if (one_in(2)) { w(one_in(10) ? mostly(20) : 0); for (uint32_t i = 0; i < n && i < 20; i++) for (int j = 0; j < 6; j++) w(j % 3 == 2 ? 0x3f000000 : 0x42000000); end(at, VIRGL_CCMD_SET_VIEWPORT_STATE, 0); }
      else { w(one_in(10) ? mostly(20) : 0); for (uint32_t i = 0; i < n && i < 20; i++) { w(wild()); w(wild()); } end(at, VIRGL_CCMD_SET_SCISSOR_STATE, 0); }
      return;
   }
   case 59: {
      static const struct { uint8_t c, n; } plain[] = { { VIRGL_CCMD_SET_STENCIL_REF, 1 }, { VIRGL_CCMD_SET_BLEND_COLOR, 4 },
         { VIRGL_CCMD_SET_POLYGON_STIPPLE, 32 }, { VIRGL_CCMD_SET_CLIP_STATE, 32 }, { VIRGL_CCMD_SET_SAMPLE_MASK, 1 },
         { VIRGL_CCMD_SET_MIN_SAMPLES, 1 }, { VIRGL_CCMD_SET_TESS_STATE, 6 }, { VIRGL_CCMD_MEMORY_BARRIER, 1 },
         { VIRGL_CCMD_TEXTURE_BARRIER, 1 }, { VIRGL_CCMD_SET_FRAMEBUFFER_STATE_NO_ATTACH, 2 }, { VIRGL_CCMD_SET_TWEAKS, 2 },
         { VIRGL_CCMD_END_TRANSFERS, 0 } };
      uint32_t i = below(COUNT(plain));
      at = start(); for (int n = 0; n < plain[i].n; n++) w(one_in(2) ? number() : wild()); end(at, plain[i].c, 0);
      return;
   }
   case 60:
      at = start();
      switch (below(5)) {
      case 0: w(res(1, 6)); end(at, VIRGL_CCMD_GET_MEMORY_INFO, 0); return;
      case 1: w(mostly(16)); for (uint32_t n = below(6); n--;) w(wild()); end(at, VIRGL_CCMD_SEND_STRING_MARKER, 0); return;
      case 2: w(res(1, RESOURCES)); w(res(1, 6)); end(at, VIRGL_CCMD_GET_PIPE_RESOURCE_LAYOUT, 0); return;
      case 3: for (uint32_t n = 1 + below(6); n--;) w(wild()); end(at, VIRGL_CCMD_SET_DEBUG_FLAGS, 0); return;
      default:
         w(mostly(9)); w(a_format()); w(one_in(2) ? 1u << below(24) : 10); w(a_size(256)); w(a_size(256)); w(1); w(1 + (one_in(6) ? below(6) : 0));
         w(one_in(6) ? mostly(8) : 0); w(one_in(10) ? mostly(9) : 0); w(below(4)); w(mostly(8));
         end(at, VIRGL_CCMD_PIPE_RESOURCE_CREATE, 0);
         return;
      }
   case 61:
      at = start();
      for (int i = 0; i < 3; i++) w(mostly(5)); for (int i = 0; i < 3; i++) w(below(5)); w(one_in(4) ? res(1, 6) : 0); w(mostly(64));
      end(at, VIRGL_CCMD_LAUNCH_GRID, 0);
      return;
   case 62: {
      uint32_t planes = mostly(5);
      at = start();
      w(res(1, RESOURCES)); w(a_format()); w(1u << below(24)); w(a_size(256)); w(a_size(256)); w(0); w(wild()); w(0);
      for (uint32_t i = 0; i < planes && i < 8; i++) { w(mostly(1024)); w(mostly(1024)); }
      end(at, VIRGL_CCMD_PIPE_RESOURCE_SET_TYPE, 0);
      return;
   }
   default:
      /* any command, with anything in it */
      at = start(); for (uint32_t n = below(24); n--;) w(one_in(2) ? res(0, RESOURCES) : wild()); end(at, below(VIRGL_MAX_COMMANDS + 1), below(12));
   }
}

static void send(uint32_t context) {
   /* a copy of the length sent, so that a read past the end of the stream is seen */
   uint32_t *exact = malloc(words * 4 + !words);
   memcpy(exact, stream, words * 4);
   virgl_renderer_submit_cmd(exact, context, words);
   free(exact);
   words = 0;
}

static void transfer(void) {
   uint32_t id = 1 + below(RESOURCES);
   if (!resources[id].made || !resources[id].pieces) return;
   struct virgl_box b = { one_in(3) ? mostly(64) : 0, one_in(3) ? mostly(64) : 0, one_in(6) ? mostly(6) : 0,
      one_in(30) ? wild() : a_size(256), id <= 6 ? 1 : one_in(30) ? wild() : a_size(256), one_in(6) ? mostly(6) : 1 };
   uint32_t stride = one_in(3) ? mostly(1024) : 0, layer = one_in(6) ? mostly(65536) : 0, lod = level(), context = one_in(3) ? 1 : 0;
   uint64_t offset = one_in(6) ? mostly(4096) : 0;
   if (one_in(100)) offset = (uint64_t)wild() << 32 | wild();
   virgl_renderer_force_ctx_0();
   if (one_in(2)) virgl_renderer_transfer_write_iov(id, context, lod, stride, layer, &b, offset, NULL, 0);
   else virgl_renderer_transfer_read_iov(id, context, lod, stride, layer, &b, offset, NULL, 0);
}

static void usual(void) {
   for (uint32_t kind = 1; kind <= 11; kind++) {
      if (kind == VIRGL_OBJECT_SHADER) for (uint32_t i = 0; i < 8; i++) shader(33 + i, i < 6 ? i : i - 6);
      else for (uint32_t i = 0; i < (kind == VIRGL_OBJECT_SURFACE ? 8 : 3); i++) create(kind, kind * 8 + 1 + i);
   }
   uint32_t at = start();
   w(0); for (int j = 0; j < 6; j++) w(j % 3 == 2 ? 0x3f000000 : 0x42000000);
   end(at, VIRGL_CCMD_SET_VIEWPORT_STATE, 0);
   framebuffer();
   bind_shaders();
}

int LLVMFuzzerInitialize(int *argc, char ***argv) {
   (void)argc, (void)argv;
   static const CGLPixelFormatAttribute wanted[] = { kCGLPFAOpenGLProfile, (CGLPixelFormatAttribute)kCGLOGLPVersion_GL4_Core,
      kCGLPFAAccelerated, kCGLPFAAllowOfflineRenderers, 0 };
   GLint n;
   stream = malloc((MOST + 1) * 4);
   if (CGLChoosePixelFormat(wanted, &format, &n) || CGLCreateContext(format, NULL, &root) || CGLSetCurrentContext(root)) abort();
   virgl_set_log_callback(quiet, NULL, NULL);
   // Not epoxy's own pointer, which finds the function at its first call and then puts it in the hook's place.
   real_source = (PFNGLSHADERSOURCEPROC)dlsym(RTLD_DEFAULT, "glShaderSource");
   if (!real_source) abort();
   epoxy_glShaderSource = shader_source;
   if (virgl_renderer_init(format, 0, &callbacks)) abort();
   for (int i = 1; i <= 2; i++) {
      uint32_t version, size;
      virgl_renderer_get_cap_set(i, &version, &size);
      void *caps = malloc(size);
      virgl_renderer_fill_caps(i, version, caps);
      free(caps);
   }
   return 0;
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
   static uint32_t runs;
   in = data;
   left = size;
   words = 0;
   for (int i = 0; i < 16 && glGetError(); i++) {}
   if (virgl_renderer_context_create(1, 4, "fuzz")) return -1;
   virgl_renderer_context_create(2, 4, "else");
   while (glGetError()) {}
   virgl_renderer_force_ctx_0();
   for (uint32_t id = 1; id <= RESOURCES; id++) resource(id);
   usual();
   send(1);
   for (int i = 0; left && i < 300; i++) {
      uint32_t pick = below(40);
      if (pick < 34) {
         for (uint32_t n = 1 + below(3); n--;) command();
         send(one_in(12) ? 2 : 1);
      } else if (pick < 37) transfer();
      else if (pick == 37) resource(1 + below(RESOURCES));
      else if (pick == 38) { uint32_t id = 1 + below(RESOURCES); if (one_in(2)) backing(id, a_size(1024) * 16); else no_backing(id); }
      else { uint32_t id = 1 + below(RESOURCES); if (one_in(2)) virgl_renderer_ctx_detach_resource(1, id); else unref(id); }
   }
   if (runs % 2) virgl_renderer_context_destroy(1);
   for (uint32_t id = 1; id <= RESOURCES; id++) unref(id);
   if (!(runs % 2)) virgl_renderer_context_destroy(1);
   virgl_renderer_context_destroy(2);
   if (++runs % 64 == 0) virgl_renderer_reset();
   /* what the GPU was given, before more: the Mac is used by others */
   glFinish();
   return 0;
}
