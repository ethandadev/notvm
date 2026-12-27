# Integers in shaders, drawn in a guest and compared with what Python makes of the same words (patches 0040 to 0042): shifts by
# a computed count, results for some components only, bit fields with an offset for each component, findLSB of 0, and a value for
# each vertex out of a buffer texture, as games keep their terrain. The last case draws by gl_InstanceID into a target of
# integers (patches 0043 and 0044). Needs python3, libEGL and libGL; ends with 1 if one is wrong.
#
#   python3 integers.py                              on the virtual GPU
#   LIBGL_ALWAYS_SOFTWARE=1 python3 integers.py      on Mesa's llvmpipe, where all are right
import random, struct, sys
from ctypes import CDLL, byref, c_char_p, c_int, c_ssize_t, c_uint, c_void_p, create_string_buffer
egl, gl = CDLL("libEGL.so.1"), CDLL("libGL.so.1")
egl.eglGetPlatformDisplay.restype = egl.eglCreateContext.restype = c_void_p
egl.eglGetPlatformDisplay.argtypes = [c_uint, c_void_p, c_void_p]
egl.eglCreateContext.argtypes = egl.eglMakeCurrent.argtypes = [c_void_p] * 4
display = egl.eglGetPlatformDisplay(0x31DD, None, None)  # EGL_PLATFORM_SURFACELESS_MESA
assert egl.eglInitialize(c_void_p(display), None, None) and egl.eglBindAPI(0x30A2)
context = egl.eglCreateContext(display, None, None, (c_int * 7)(0x3098, 3, 0x30FB, 3, 0x30FD, 1, 0x3038))
assert context and egl.eglMakeCurrent(display, None, None, context)
gl.glGetString.restype = c_char_p
gl.glBufferData.argtypes = [c_uint, c_ssize_t, c_void_p, c_uint]
print(gl.glGetString(0x1F01).decode(), gl.glGetString(0x1F02).decode())

SIDE = 64  # one pixel for each case of 8 words: a, b, and one point for each
M = 0xFFFFFFFF
rnd = random.Random(1)
SPECIAL = [0, 1, 31, 32, 33, 255, 0x7FFFFFFF, 0x80000000, M]
words = [rnd.choice(SPECIAL) if rnd.random() < .2 else rnd.randrange(1 << rnd.randint(1, 32)) for _ in range(SIDE * SIDE * 8)]

def made(make):
    name = c_uint()
    make(1, byref(name))
    return name.value

def shader(program, kind, text):
    s, p = gl.glCreateShader(kind), c_char_p(text.encode())
    gl.glShaderSource(s, 1, byref(p), None)
    gl.glCompileShader(s)
    ok = c_int()
    gl.glGetShaderiv(s, 0x8B81, byref(ok))
    if not ok.value:
        log = create_string_buffer(4000)
        gl.glGetShaderInfoLog(s, 4000, None, log)
        sys.exit(log.value.decode())
    gl.glAttachShader(program, s)

gl.glBindVertexArray(made(gl.glGenVertexArrays))
target, buffer = made(gl.glGenTextures), made(gl.glGenBuffers)
gl.glBindTexture(0x0DE1, target)
gl.glTexImage2D(0x0DE1, 0, 0x8058, SIDE, SIDE, 0, 0x1908, 0x1401, None)
gl.glBindFramebuffer(0x8D40, made(gl.glGenFramebuffers))
gl.glFramebufferTexture2D(0x8D40, 0x8CE0, 0x0DE1, target, 0)
gl.glViewport(0, 0, SIDE, SIDE)
data = struct.pack("<%dI" % len(words), *words)
gl.glBindBuffer(0x8C2A, buffer)
gl.glBufferData(0x8C2A, len(data), data, 0x88E4)
gl.glBindTexture(0x8C2A, made(gl.glGenTextures))
gl.glTexBuffer(0x8C2A, 0x8D70, buffer)  # GL_RGBA32UI

def draw(code):
    """The bytes of r, a uvec4 that `code` makes of a and b, for each point: all four of them."""
    program = gl.glCreateProgram()
    shader(program, 0x8B31, "#version 330 core\n#extension GL_ARB_gpu_shader5 : require\nuniform usamplerBuffer words;\n"
           "uniform int part;\nflat out vec4 colour;\nvoid main() {\n"
           " gl_Position = vec4((vec2(gl_VertexID %% %d, gl_VertexID / %d) + 0.5) / %d.0 * 2.0 - 1.0, 0.0, 1.0);\n"
           " uvec4 a = texelFetch(words, gl_VertexID * 2), b = texelFetch(words, gl_VertexID * 2 + 1), r;\n %s\n"
           " colour = vec4((r >> uint(part * 8)) & 255u) / 255.0;\n}\n" % (SIDE, SIDE, SIDE, code))
    shader(program, 0x8B30, "#version 330 core\nflat in vec4 colour;\nout vec4 c;\nvoid main() { c = colour; }\n")
    gl.glLinkProgram(program)
    gl.glUseProgram(program)
    got = [[0] * 4 for _ in range(SIDE * SIDE)]
    for part in range(4):
        gl.glUniform1i(gl.glGetUniformLocation(program, b"part"), part)
        gl.glClear(0x4000)
        gl.glDrawArrays(0, 0, SIDE * SIDE)
        pixels = create_string_buffer(SIDE * SIDE * 4)
        gl.glReadPixels(0, 0, SIDE, SIDE, 0x1908, 0x1401, pixels)
        for i, value in enumerate(pixels.raw):
            got[i // 4][i % 4] |= value << part * 8
    return got

def signed(x): return x - (1 << 32) if x >> 31 else x
def lsb(x): return (x & -x).bit_length() - 1
def reverse(x): return int("{:032b}".format(x)[::-1], 2)
def each(f): return lambda a, b, i: [f(x, y) for x, y in zip(a, b)]
def insert(x, y, at): return x & ~(255 << at) | (y & 255) << at

CASES = [
    ("shift right", "r = a >> (b & 31u);", each(lambda x, y: x >> (y & 31))),
    ("shift left", "r = a << (b & 31u);", each(lambda x, y: x << (y & 31))),
    ("shift right, signed", "r = uvec4(ivec4(a) >> (b & 31u));", each(lambda x, y: signed(x) >> (y & 31))),
    ("16 bits a vertex", "r = uvec4((a.x >> ((uint(gl_VertexID) * 16u) & 31u)) & 0xffffu);",
     lambda a, b, i: [a[0] >> (i * 16 & 31) & 0xFFFF] * 4),
    ("~ of x and z", "r = a; r.xz = ~b.zx;", lambda a, b, i: [~b[2], a[1], ~b[0], a[3]]),
    ("- of y and w", "ivec4 s = ivec4(a); s.yw = -ivec2(b.wy); r = uvec4(s);", lambda a, b, i: [a[0], -b[3], a[2], -b[1]]),
    ("bitCount of y and w", "r = a; r.yw = uvec2(bitCount(b.wy));",
     lambda a, b, i: [a[0], bin(b[3]).count("1"), a[2], bin(b[1]).count("1")]),
    ("findMSB of y and w", "r = a; r.yw = uvec2(findMSB(b.wy));",
     lambda a, b, i: [a[0], b[3].bit_length() - 1, a[2], b[1].bit_length() - 1]),
    ("bitfieldReverse of x and z", "r = a; r.xz = bitfieldReverse(b.zx);", lambda a, b, i: [reverse(b[2]), a[1], reverse(b[0]), a[3]]),
    ("findLSB", "r = uvec4(findLSB(a));", lambda a, b, i: [lsb(x) for x in a]),
    ("bitfieldExtract", "r = uvec4(bitfieldExtract(a.x, 0, 8), bitfieldExtract(a.x, 8, 8), bitfieldExtract(a.x, 16, 8), "
     "bitfieldExtract(a.x, 24, 8));", lambda a, b, i: [a[0] >> 8 * n & 255 for n in range(4)]),
    ("bitfieldInsert", "r = uvec4(bitfieldInsert(a.x, b.x, 0, 8), bitfieldInsert(a.x, b.x, 8, 8), "
     "bitfieldInsert(a.x, b.x, 16, 8), bitfieldInsert(a.x, b.x, 24, 8));",
     lambda a, b, i: [insert(a[0], b[0], 8 * n) for n in range(4)]),
]
failed = 0
for name, code, want in CASES:
    wrong, first = 0, None
    for i, got in enumerate(draw(code)):
        a, b = words[i * 8:i * 8 + 4], words[i * 8 + 4:i * 8 + 8]
        right = [x & M for x in want(a, b, i)]
        if got != right:
            wrong += 1
            first = first or "point %d: %s, not %s" % (i, " ".join("%08x" % x for x in got), " ".join("%08x" % x for x in right))
    failed += wrong > 0
    print("%-28s %s" % (name, "right" if not wrong else "WRONG for %d of %d, %s" % (wrong, SIDE * SIDE, first)))

# An instance for each pixel, and a fragment shader that only passes its integers on.
gl.glBindTexture(0x0DE1, target)
gl.glTexImage2D(0x0DE1, 0, 0x8D70, SIDE, SIDE, 0, 0x8D99, 0x1405, None)  # GL_RGBA32UI
program = gl.glCreateProgram()
shader(program, 0x8B31, "#version 330 core\nuniform usamplerBuffer words;\nflat out uvec4 value;\nvoid main() {\n"
       " gl_Position = vec4((vec2(gl_InstanceID %% %d, gl_InstanceID / %d) + 0.5) / %d.0 * 2.0 - 1.0, 0.0, 1.0);\n"
       " value = texelFetch(words, gl_InstanceID);\n}\n" % (SIDE, SIDE, SIDE))
shader(program, 0x8B30, "#version 330 core\nflat in uvec4 value;\nout uvec4 c;\nvoid main() { c = value; }\n")
gl.glLinkProgram(program)
gl.glUseProgram(program)
gl.glDrawArraysInstanced(0, 0, 1, SIDE * SIDE)
pixels = create_string_buffer(SIDE * SIDE * 16)
gl.glReadPixels(0, 0, SIDE, SIDE, 0x8D99, 0x1405, pixels)
right = pixels.raw == data[:SIDE * SIDE * 16]
failed += not right
print("%-28s %s" % ("instances, integers out", "right" if right else "WRONG"))
error = gl.glGetError()
print("%d of %d wrong, GL error 0x%x" % (failed, len(CASES) + 1, error))
sys.exit(1 if failed or error else 0)
