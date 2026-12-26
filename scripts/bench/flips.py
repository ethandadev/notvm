#!/usr/bin/env python3
"""flips.py dumb|blob [seconds] [rate]: page-flip between two buffers, `rate` times a second or as fast as the kernel
lets it, so that a window of the machine (NOTVM_FRAME_TIMES=1) has a known source to time. Run it as root in a Linux
guest whose display server is stopped. Raw DRM ioctls, so there is nothing to install."""
import ctypes, fcntl, mmap, os, select, struct, sys, time

def iowr(nr, size, d=3): return (d << 30) | (size << 16) | (ord('d') << 8) | nr
def call(fd, nr, fmt, *v, d=3):
    buf = bytearray(struct.pack(fmt, *v))
    fcntl.ioctl(fd, iowr(nr, len(buf), d), buf, True)
    return list(struct.unpack(fmt, buf))

kind, secs = sys.argv[1], float(sys.argv[2]) if len(sys.argv) > 2 else 8
rate_wanted = float(sys.argv[3]) if len(sys.argv) > 3 else 0
fd = os.open('/dev/dri/card0', os.O_RDWR)
def resources():
    res = bytearray(struct.pack('4Q8I', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
    fcntl.ioctl(fd, iowr(0xA0, len(res)), res, True)
    v = list(struct.unpack('4Q8I', res))
    crtcs = (ctypes.c_uint32 * v[5])(); conns = (ctypes.c_uint32 * v[6])()
    fbs = (ctypes.c_uint32 * max(v[4], 1))(); encs = (ctypes.c_uint32 * max(v[7], 1))()
    r = struct.pack('4Q8I', ctypes.addressof(fbs), ctypes.addressof(crtcs), ctypes.addressof(conns), ctypes.addressof(encs),
                    *v[4:])
    fcntl.ioctl(fd, iowr(0xA0, len(r)), bytearray(r), True)
    return list(crtcs), list(conns)
crtcs, conns = resources()
# The connector's first mode.
mf = '4Q12I'
g = bytearray(struct.pack(mf, 0, 0, 0, 0, 0, 0, 0, 0, conns[0], 0, 0, 0, 0, 0, 0, 0))
fcntl.ioctl(fd, iowr(0xA7, len(g)), g, True)
v = list(struct.unpack(mf, g))
nmodes = v[4]
modes = (ctypes.c_uint8 * (68 * nmodes))()
g = bytearray(struct.pack(mf, 0, ctypes.addressof(modes), 0, 0, nmodes, 0, 0, 0, conns[0], 0, 0, 0, 0, 0, 0, 0))
fcntl.ioctl(fd, iowr(0xA7, len(g)), g, True)
mode = bytes(modes[:68])
w, h = struct.unpack_from('H', mode, 4)[0], struct.unpack_from('H', mode, 14)[0]
rate = struct.unpack_from('I', mode, 24)[0]
print('mode', w, h, rate)
pitch = w * 4
size = (pitch * h + 4095) & ~4095
fbids = []
for i in range(2):
    if kind == 'dumb':
        hh, ww, bpp, flags, handle, pitch, sz = call(fd, 0xB2, '6IQ', h, w, 32, 0, 0, 0, 0)
        off = call(fd, 0xB3, '2IQ', handle, 0, 0)[2]
        mem = mmap.mmap(fd, sz, offset=off)
    else:
        # DRM_VIRTGPU_RESOURCE_CREATE_BLOB: blob memory of the guest's own, mappable and for scanout.
        v = call(fd, 0x40 + 0x0a, '4IQ2IQQ', 1, 1, 0, 0, size, 0, 0, 0, 0)
        handle = v[2]
        off = call(fd, 0x40 + 0x01, 'QII', 0, handle, 0)[0]
        mem = mmap.mmap(fd, size, offset=off)
    mem[:size if kind != 'dumb' else sz] = bytes([60 + 120 * i]) * (size if kind != 'dumb' else sz)
    # ADDFB2, XRGB8888.
    a = call(fd, 0xB8, '5I4I4I4I4x4Q', 0, w, h, 0x34325258, 0, handle, 0, 0, 0, pitch, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    fbids.append(a[0])
cp = (ctypes.c_uint32 * 1)(conns[0])
s = bytearray(struct.pack('Q7I68s', ctypes.addressof(cp), 1, crtcs[0], fbids[0], 0, 0, 0, 1, mode))
fcntl.ioctl(fd, iowr(0xA2, len(s)), s, True)
start = time.monotonic(); n = 0; worst = 0
last = start
while time.monotonic() - start < secs:
    n += 1
    if rate_wanted:
        # To the time of this flip, not a while after the last, so that lateness does not add up.
        time.sleep(max(0, start + n / rate_wanted - time.monotonic()))
    call(fd, 0xB0, '4IQ', crtcs[0], fbids[n & 1], 1, 0, 0)
    if not select.select([fd], [], [], 1)[0]:
        sys.exit('no flip event')
    os.read(fd, 1024)
    now = time.monotonic(); worst = max(worst, now - last); last = now
print(f'{kind}: {n} flips in {last - start:.2f} s = {n / (last - start):.1f}/s, longest {worst * 1000:.1f} ms')
