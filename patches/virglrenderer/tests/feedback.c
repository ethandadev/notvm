// What transform feedback captures in a guest, when programs, clears and deletions come between its parts. The host
// ends a feedback long after the guest has, with another program or none in use by then. Run it on the virtual GPU and
// on Mesa's llvmpipe (LIBGL_ALWAYS_SOFTWARE=1): each says how many cases are wrong.
//
//   cc -O1 -o feedback feedback.c -lEGL -lepoxy
//   ./feedback
#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <stdio.h>
#include <stdlib.h>

#define POINTS 3
#define ROUNDS 20

static int wrong;

static GLuint shader(GLenum type, const char *source)
{
   GLuint s = glCreateShader(type);
   glShaderSource(s, 1, &source, 0);
   glCompileShader(s);
   GLint ok;
   glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
   if (!ok) {
      printf("a shader does not compile\n");
      exit(2);
   }
   return s;
}

// a program that captures scale * (vertex + 1) for each point
static GLuint capturer(int scale)
{
   char source[256];
   snprintf(source, sizeof source,
            "#version 330 core\nout vec4 v;\nvoid main() { v = vec4(%d * (gl_VertexID + 1)); gl_Position = vec4(0.0); }\n",
            scale);
   const char *name = "v";
   GLuint p = glCreateProgram(), s = shader(GL_VERTEX_SHADER, source);
   glAttachShader(p, s);
   glDeleteShader(s);
   glTransformFeedbackVaryings(p, 1, &name, GL_INTERLEAVED_ATTRIBS);
   glLinkProgram(p);
   return p;
}

static GLuint painter(void)
{
   GLuint p = glCreateProgram();
   GLuint v = shader(GL_VERTEX_SHADER, "#version 330 core\nvoid main() { gl_Position = vec4(vec2((gl_VertexID << 1) & 2, "
                                       "gl_VertexID & 2) * 2.0 - 1.0, 0.0, 1.0); }\n");
   GLuint f = shader(GL_FRAGMENT_SHADER, "#version 330 core\nout vec4 c;\nvoid main() { c = vec4(1.0); }\n");
   glAttachShader(p, v);
   glAttachShader(p, f);
   glLinkProgram(p);
   return p;
}

static GLuint buffer(void)
{
   GLuint b;
   glGenBuffers(1, &b);
   glBindBuffer(GL_TRANSFORM_FEEDBACK_BUFFER, b);
   glBufferData(GL_TRANSFORM_FEEDBACK_BUFFER, 4096, 0, GL_DYNAMIC_COPY);
   return b;
}

static void capture(GLuint program, GLuint into)
{
   glUseProgram(program);
   glBindBufferBase(GL_TRANSFORM_FEEDBACK_BUFFER, 0, into);
   glEnable(GL_RASTERIZER_DISCARD);
   glBeginTransformFeedback(GL_POINTS);
   glDrawArrays(GL_POINTS, 0, POINTS);
   glEndTransformFeedback();
   glDisable(GL_RASTERIZER_DISCARD);
}

static void check(const char *name, GLuint b, const float *wanted, int count)
{
   float got[16 * 4] = {0};
   GLenum error;
   glBindBuffer(GL_ARRAY_BUFFER, b);
   glGetBufferSubData(GL_ARRAY_BUFFER, 0, count * 4 * sizeof(float), got);
   for (int i = 0; i < count; i++) {
      if (got[i * 4] != wanted[i]) {
         printf("%s: point %d is %g, not %g\n", name, i, got[i * 4], wanted[i]);
         wrong++;
         return;
      }
   }
   if ((error = glGetError())) {
      printf("%s: error 0x%x\n", name, error);
      wrong++;
      return;
   }
   printf("%s: right\n", name);
}

int main(void)
{
   EGLDisplay display = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, 0);
   eglInitialize(display, 0, 0);
   eglBindAPI(EGL_OPENGL_API);
   static const EGLint want[] = {EGL_CONTEXT_MAJOR_VERSION, 4, EGL_CONTEXT_MINOR_VERSION, 0,
                                 EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT, EGL_NONE};
   EGLContext context = eglCreateContext(display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, want);
   if (!eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context)) {
      printf("no OpenGL 4.0 context\n");
      return 2;
   }
   printf("%s\n", glGetString(GL_RENDERER));

   GLuint array, picture, frame;
   glGenVertexArrays(1, &array);
   glBindVertexArray(array);
   glGenRenderbuffers(1, &picture);
   glBindRenderbuffer(GL_RENDERBUFFER, picture);
   glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8, 16, 16);
   glGenFramebuffers(1, &frame);
   glBindFramebuffer(GL_FRAMEBUFFER, frame);
   glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, picture);
   glViewport(0, 0, 16, 16);

   GLuint one = capturer(1), ten = capturer(10), paint = painter();
   static const float ones[] = {1, 2, 3}, tens[] = {10, 20, 30}, both[] = {1, 2, 3, 1, 2, 3};

   GLuint b = buffer();
   capture(one, b);
   check("read at once", b, ones, 3);

   // two particle systems of a game take turns with their programs and buffers
   GLuint a = buffer();
   for (int i = 0; i < ROUNDS; i++) {
      capture(one, a);
      capture(ten, b);
   }
   check("programs in turn, first", a, ones, 3);
   check("programs in turn, second", b, tens, 3);

   for (int i = 0; i < ROUNDS; i++) {
      capture(one, a);
      glUseProgram(paint);
      glDrawArrays(GL_TRIANGLES, 0, 3);
   }
   check("another program draws between", a, ones, 3);

   for (int i = 0; i < ROUNDS; i++) {
      GLuint p = capturer(10);
      capture(p, a);
      glUseProgram(0);
      glDeleteProgram(p);
      capture(one, b);
   }
   check("its program is deleted", a, tens, 3);

   // a clear of one channel is drawn by the host, which leaves no program in use
   for (int i = 0; i < ROUNDS; i++) {
      GLuint gone = buffer();
      capture(one, gone);
      glColorMask(GL_TRUE, GL_FALSE, GL_FALSE, GL_FALSE);
      glClear(GL_COLOR_BUFFER_BIT);
      glColorMask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
      glUseProgram(0);
      glDeleteBuffers(1, &gone);
      glBindBufferBase(GL_TRANSFORM_FEEDBACK_BUFFER, 0, 0);
      glFlush();
   }
   capture(ten, a);
   check("a clear, and its buffer is deleted", a, tens, 3);

   GLuint feedback;
   glGenTransformFeedbacks(1, &feedback);
   glBindTransformFeedback(GL_TRANSFORM_FEEDBACK, feedback);
   glBindBufferBase(GL_TRANSFORM_FEEDBACK_BUFFER, 0, a);
   glUseProgram(one);
   glEnable(GL_RASTERIZER_DISCARD);
   glBeginTransformFeedback(GL_POINTS);
   glDrawArrays(GL_POINTS, 0, POINTS);
   glPauseTransformFeedback();
   glDisable(GL_RASTERIZER_DISCARD);
   glBindTransformFeedback(GL_TRANSFORM_FEEDBACK, 0);
   capture(ten, b);
   glUseProgram(paint);
   glDrawArrays(GL_TRIANGLES, 0, 3);
   glUseProgram(one);
   glBindTransformFeedback(GL_TRANSFORM_FEEDBACK, feedback);
   glEnable(GL_RASTERIZER_DISCARD);
   glResumeTransformFeedback();
   glDrawArrays(GL_POINTS, 0, POINTS);
   glEndTransformFeedback();
   glDisable(GL_RASTERIZER_DISCARD);
   glBindTransformFeedback(GL_TRANSFORM_FEEDBACK, 0);
   check("paused, and resumed", a, both, 6);
   check("captured in the pause", b, tens, 3);

   GLuint c = buffer();
   capture(ten, a);
   glBindBuffer(GL_COPY_READ_BUFFER, a);
   glBindBuffer(GL_COPY_WRITE_BUFFER, c);
   glCopyBufferSubData(GL_COPY_READ_BUFFER, GL_COPY_WRITE_BUFFER, 0, 0, 48);
   check("copied", c, tens, 3);

   printf("%d wrong\n", wrong);
   // the context goes with a feedback the host has not ended
   capture(one, a);
   eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
   eglDestroyContext(display, context);
   eglTerminate(display);
   return wrong != 0;
}
