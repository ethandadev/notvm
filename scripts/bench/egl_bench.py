#!/usr/bin/env python3
"""OpenGL ES frame-loop benchmark for a Linux guest, with nothing to install: Python's ctypes, Mesa's EGL and GLES.

    egl_bench.py [seconds-per-scene] [width] [height]

Draws off screen (EGL without a window, into a framebuffer object) and prints one line per scene,
`name|unit|value|1`, as scripts/bench/host.py reads them. Each scene runs in two ways: "synced" waits for the GPU
after every frame (glFinish), as glmark2 and vkmark do, so it measures the round trip between the guest and the Mac's
GPU; "free" lets the guest queue up to eight frames before it waits, which is how a game that is not
waiting for each frame behaves, so it measures throughput.
"""
import ctypes as C
import sys
import time

SECONDS = float(sys.argv[1]) if len(sys.argv) > 1 else 3.0
WIDTH = int(sys.argv[2]) if len(sys.argv) > 2 else 1280
HEIGHT = int(sys.argv[3]) if len(sys.argv) > 3 else 720

egl = C.CDLL("libEGL.so.1")
gl = C.CDLL("libGLESv2.so.2")

EGL_PLATFORM_SURFACELESS_MESA = 0x31DD
EGL_OPENGL_ES_API = 0x30A0
EGL_CONTEXT_CLIENT_VERSION = 0x3098
EGL_NONE = 0x3038
EGL_SURFACE_TYPE, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT = 0x3033, 0x3040, 0x40

GL_COLOR_BUFFER_BIT = 0x4000
GL_TRIANGLES, GL_FLOAT, GL_FALSE = 4, 0x1406, 0
GL_ARRAY_BUFFER, GL_STATIC_DRAW = 0x8892, 0x88E4
GL_FRAMEBUFFER, GL_RENDERBUFFER, GL_COLOR_ATTACHMENT0, GL_RGBA8 = 0x8D40, 0x8D41, 0x8CE0, 0x8058
GL_VERTEX_SHADER, GL_FRAGMENT_SHADER, GL_COMPILE_STATUS = 0x8B31, 0x8B30, 0x8B81
GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE = 0x0DE1, 0x1908, 0x1401
GL_TEXTURE_MIN_FILTER, GL_TEXTURE_MAG_FILTER, GL_LINEAR = 0x2801, 0x2800, 0x2601

egl.eglGetPlatformDisplay.restype = C.c_void_p
egl.eglGetPlatformDisplay.argtypes = [C.c_uint, C.c_void_p, C.c_void_p]
egl.eglCreateContext.restype = C.c_void_p
egl.eglCreateContext.argtypes = [C.c_void_p, C.c_void_p, C.c_void_p, C.POINTER(C.c_int)]
egl.eglMakeCurrent.argtypes = [C.c_void_p, C.c_void_p, C.c_void_p, C.c_void_p]
egl.eglInitialize.argtypes = [C.c_void_p, C.POINTER(C.c_int), C.POINTER(C.c_int)]
egl.eglChooseConfig.argtypes = [C.c_void_p, C.POINTER(C.c_int), C.POINTER(C.c_void_p), C.c_int, C.POINTER(C.c_int)]
gl.glGetString.restype = C.c_char_p
gl.glCreateShader.restype = C.c_uint
gl.glCreateProgram.restype = C.c_uint
gl.glGetAttribLocation.argtypes = [C.c_uint, C.c_char_p]
gl.glGetUniformLocation.argtypes = [C.c_uint, C.c_char_p]
gl.glUniform1f.argtypes = [C.c_int, C.c_float]
gl.glClearColor.argtypes = [C.c_float] * 4


def start():
    display = egl.eglGetPlatformDisplay(EGL_PLATFORM_SURFACELESS_MESA, None, None)
    if not display or not egl.eglInitialize(display, None, None):
        sys.exit("no EGL display")
    egl.eglBindAPI(EGL_OPENGL_ES_API)
    wanted = (C.c_int * 5)(EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_NONE)
    config, count = C.c_void_p(), C.c_int()
    if not egl.eglChooseConfig(display, wanted, C.byref(config), 1, C.byref(count)) or count.value == 0:
        sys.exit("no EGL config")
    attributes = (C.c_int * 3)(EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE)
    context = egl.eglCreateContext(display, config, None, attributes)
    if not context or not egl.eglMakeCurrent(display, None, None, context):
        sys.exit("no EGL context")


def program(vertex, fragment):
    def shader(kind, source):
        name = gl.glCreateShader(kind)
        text = C.c_char_p(source.encode())
        gl.glShaderSource(name, 1, C.byref(text), None)
        gl.glCompileShader(name)
        status = C.c_int()
        gl.glGetShaderiv(name, GL_COMPILE_STATUS, C.byref(status))
        if not status.value:
            log = C.create_string_buffer(2048)
            gl.glGetShaderInfoLog(name, 2048, None, log)
            sys.exit("shader: " + log.value.decode())
        return name

    name = gl.glCreateProgram()
    gl.glAttachShader(name, shader(GL_VERTEX_SHADER, vertex))
    gl.glAttachShader(name, shader(GL_FRAGMENT_SHADER, fragment))
    gl.glLinkProgram(name)
    gl.glUseProgram(name)
    return name


VERTEX = "attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }"
FLAT = "precision mediump float; void main() { gl_FragColor = vec4(0.2, 0.6, 0.9, 1.0); }"
# A loop the compiler cannot remove: one screen's worth of pixels, each doing real arithmetic.
HEAVY = """precision highp float; uniform float t;
void main() { vec2 c = gl_FragCoord.xy / 700.0; float v = 0.0;
  for (int i = 0; i < 64; i++) { v += sin(c.x * float(i) + t) * cos(c.y * float(i) - t); }
  gl_FragColor = vec4(v * 0.02 + 0.5, 0.4, 0.6, 1.0); }"""


def triangles(count):
    """`count` small triangles spread over the screen, as flat floats."""
    out = []
    for i in range(count):
        x, y = (i % 100) / 50.0 - 1.0, (i // 100 % 100) / 50.0 - 1.0
        out += [x, y, x + 0.015, y, x, y + 0.015]
    return (C.c_float * len(out))(*out)


def measure(name, frame, synced):
    """Run `frame()` for SECONDS; print frames a second and the slowest tenth's frame time."""
    for _ in range(20):
        frame()
    gl.glFinish()
    times, behind = [], 0
    end = time.perf_counter() + SECONDS
    while time.perf_counter() < end:
        started = time.perf_counter()
        frame()
        if synced:
            gl.glFinish()
        else:
            behind += 1
            if behind == 8:
                gl.glFinish()
                behind = 0
        times.append(time.perf_counter() - started)
    gl.glFinish()
    total = sum(times)
    times.sort()
    worst = times[int(len(times) * 0.9)] * 1000
    label = f"{name}, {'synced' if synced else 'free'}"
    print(f"{label}|frames/s|{len(times) / total:.1f}|1")
    print(f"{label}, slowest tenth|ms|{worst:.3f}|0")


def main():
    start()
    print("renderer: " + gl.glGetString(0x1F01).decode(), file=sys.stderr)
    target = (C.c_uint * 2)()
    gl.glGenFramebuffers(1, target)
    gl.glGenRenderbuffers(1, C.byref(target, 4))
    gl.glBindRenderbuffer(GL_RENDERBUFFER, target[1])
    gl.glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8, WIDTH, HEIGHT)
    gl.glBindFramebuffer(GL_FRAMEBUFFER, target[0])
    gl.glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, target[1])
    gl.glViewport(0, 0, WIDTH, HEIGHT)

    buffer = C.c_uint()
    gl.glGenBuffers(1, C.byref(buffer))
    gl.glBindBuffer(GL_ARRAY_BUFFER, buffer)

    def clear():
        gl.glClear(GL_COLOR_BUFFER_BIT)

    gl.glClearColor(0.1, 0.1, 0.1, 1.0)
    scenes = [("clear", clear)]

    flat = program(VERTEX, FLAT)
    many = triangles(5000)
    gl.glBufferData(GL_ARRAY_BUFFER, C.sizeof(many), many, GL_STATIC_DRAW)
    spot = gl.glGetAttribLocation(flat, b"p")
    gl.glEnableVertexAttribArray(spot)
    gl.glVertexAttribPointer(spot, 2, GL_FLOAT, GL_FALSE, 0, None)

    def draw_5000():
        gl.glClear(GL_COLOR_BUFFER_BIT)
        gl.glDrawArrays(GL_TRIANGLES, 0, 15000)

    scenes.append(("5000 triangles", draw_5000))

    # One screen-sized fragment-bound draw, so the GPU is the slow part.
    heavy = program(VERTEX, HEAVY)
    quad = (C.c_float * 12)(-1, -1, 1, -1, -1, 1, 1, -1, 1, 1, -1, 1)
    gl.glBufferData(GL_ARRAY_BUFFER, C.sizeof(quad), quad, GL_STATIC_DRAW)
    spot = gl.glGetAttribLocation(heavy, b"p")
    gl.glEnableVertexAttribArray(spot)
    gl.glVertexAttribPointer(spot, 2, GL_FLOAT, GL_FALSE, 0, None)
    clock = gl.glGetUniformLocation(heavy, b"t")
    ticks = [0.0]

    def draw_heavy():
        ticks[0] += 0.01
        gl.glUniform1f(clock, ticks[0])
        gl.glDrawArrays(GL_TRIANGLES, 0, 6)

    scenes.append(("fragment shader, 64 loops a pixel", draw_heavy))

    # Pictures sent to the GPU every frame, as a video player or a software-drawn window does.
    texture = C.c_uint()
    gl.glGenTextures(1, C.byref(texture))
    gl.glBindTexture(GL_TEXTURE_2D, texture)
    gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR)
    gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
    pixels = (C.c_ubyte * (512 * 512 * 4))(*([90] * 16))
    gl.glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, 512, 512, 0, GL_RGBA, GL_UNSIGNED_BYTE, pixels)

    def upload():
        gl.glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, 512, 512, GL_RGBA, GL_UNSIGNED_BYTE, pixels)
        gl.glClear(GL_COLOR_BUFFER_BIT)

    scenes.append(("1 MiB texture upload", upload))

    for name, frame in scenes:
        for synced in (True, False):
            measure(name, frame, synced)


if __name__ == "__main__":
    main()
