// Alpha textures in a guest, which the host keeps in the red channel: filled, drawn from, copied into from a picture
// with colours, and copied out of. Qt's older painter grows its cache of letters that way. Run it on the virtual GPU
// and on Mesa's llvmpipe (LIBGL_ALWAYS_SOFTWARE=1): each says how many cases are wrong.
//
//   cc -O1 -o alpha alpha.c -lEGL -lepoxy
//   ./alpha
#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define W 64
#define H 16

static int wrong;
static GLuint frame, program;

static GLuint texture(GLenum format, int width, const void *pixels)
{
   GLuint t;
   glGenTextures(1, &t);
   glBindTexture(GL_TEXTURE_2D, t);
   glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
   glTexImage2D(GL_TEXTURE_2D, 0, format, width, H, 0, format, GL_UNSIGNED_BYTE, pixels);
   glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
   glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
   glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
   glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
   return t;
}

static unsigned char value(int x, int y)
{
   return 1 + (x * 3 + y * 5) % 255;
}

// draws a texture over the picture that is bound, one texel to a pixel
static void draw(GLuint from, int width)
{
   static const float corners[] = {0, 0, 1, 0, 1, 1, 0, 1};
   glViewport(0, 0, width, H);
   glUseProgram(program);
   glBindTexture(GL_TEXTURE_2D, from);
   glEnableVertexAttribArray(0);
   glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, corners);
   glDrawArrays(GL_TRIANGLE_FAN, 0, 4);
}

static void target(GLuint t)
{
   glBindFramebuffer(GL_FRAMEBUFFER, frame);
   glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, t, 0);
}

// the alpha of the first W columns must be the pattern, and its colour what an alpha texture gives: black
static void check(const char *name, int width, int black)
{
   static unsigned char p[H][2 * W][4];
   int bad = 0, got = 0;
   memset(p, 0, sizeof p);
   glPixelStorei(GL_PACK_ROW_LENGTH, 2 * W);
   glReadPixels(0, 0, width, H, GL_RGBA, GL_UNSIGNED_BYTE, p);
   for (int y = 0; y < H; y++) {
      for (int x = 0; x < W; x++) {
         if (p[y][x][3] != value(x, y) || (black && (p[y][x][0] || p[y][x][1] || p[y][x][2]))) {
            if (!bad++)
               got = p[y][x][0] << 24 | p[y][x][1] << 16 | p[y][x][2] << 8 | p[y][x][3];
         }
      }
   }
   GLenum error = glGetError();
   if (bad || error) {
      printf("%s: %d pixels wrong, the first is %08x, GL error 0x%x\n", name, bad, got, error);
      wrong++;
   } else {
      printf("%s: right\n", name);
   }
}

int main(void)
{
   EGLDisplay display = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
   eglInitialize(display, 0, 0);
   eglBindAPI(EGL_OPENGL_API);
   EGLContext context = eglCreateContext(display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, 0);
   if (!eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context)) {
      printf("no OpenGL context\n");
      return 2;
   }
   printf("%s\n", glGetString(GL_RENDERER));

   const char *vs = "attribute vec2 at; varying vec2 uv; void main() { uv = at; gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0); }";
   const char *fs = "varying vec2 uv; uniform sampler2D from; void main() { gl_FragColor = texture2D(from, uv); }";
   GLuint v = glCreateShader(GL_VERTEX_SHADER), f = glCreateShader(GL_FRAGMENT_SHADER);
   glShaderSource(v, 1, &vs, 0);
   glShaderSource(f, 1, &fs, 0);
   glCompileShader(v);
   glCompileShader(f);
   program = glCreateProgram();
   glAttachShader(program, v);
   glAttachShader(program, f);
   glBindAttribLocation(program, 0, "at");
   glLinkProgram(program);
   glGenFramebuffers(1, &frame);

   static unsigned char alpha[H][W], colour[H][W][4], empty[H][2 * W];
   for (int y = 0; y < H; y++) {
      for (int x = 0; x < W; x++) {
         alpha[y][x] = colour[y][x][3] = value(x, y);
         colour[y][x][0] = 200;
         colour[y][x][1] = 100;
         colour[y][x][2] = 50;
      }
   }

   GLuint letters = texture(GL_ALPHA, W, alpha);
   GLuint screen = texture(GL_RGBA, 2 * W, 0), middle = texture(GL_RGBA, W, 0), picture = texture(GL_RGBA, W, colour);

   target(screen);
   draw(letters, W);
   check("filled and drawn", W, 1);

   // into a larger one from a picture with colours of its own
   GLuint copy = texture(GL_ALPHA, 2 * W, empty);
   target(picture);
   glCopyTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, 0, 0, W, H);
   target(screen);
   draw(copy, 2 * W);
   check("copied from a picture", W, 1);

   // as Qt does: drawn into a picture, copied into a larger alpha texture, then added to
   GLuint larger = texture(GL_ALPHA, 2 * W, empty);
   target(middle);
   draw(letters, W);
   check("drawn into a picture", W, 1);
   glBindTexture(GL_TEXTURE_2D, larger);
   glCopyTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, 0, 0, W, H);
   glTexSubImage2D(GL_TEXTURE_2D, 0, W, 0, W, H, GL_ALPHA, GL_UNSIGNED_BYTE, alpha);
   target(screen);
   draw(larger, 2 * W);
   check("copied and added to", W, 1);

   static unsigned char back[H][2 * W];
   glBindTexture(GL_TEXTURE_2D, larger);
   glPixelStorei(GL_PACK_ALIGNMENT, 1);
   glPixelStorei(GL_PACK_ROW_LENGTH, 0);
   glGetTexImage(GL_TEXTURE_2D, 0, GL_ALPHA, GL_UNSIGNED_BYTE, back);
   int bad = 0;
   for (int y = 0; y < H; y++)
      for (int x = 0; x < 2 * W; x++)
         bad += back[y][x] != value(x % W, y);
   printf("read back: %s\n", bad ? "WRONG" : "right");
   wrong += !!bad;

   printf("%d wrong\n", wrong);
   return wrong != 0;
}
