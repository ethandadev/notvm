#!/usr/bin/env python3
"""sync-guest.py seconds: a click a second through ALSA, and a white square in the top left of the X screen when the
card says the click is being played, to check a recording's sound against its picture (sync-film.py). Run it in a Linux
guest with a desktop, as a user who may use the X server and the sound card. It turns the card's mixer all the way up."""
import ctypes as c, struct, sys, time
secs = float(sys.argv[1])
a = c.CDLL('libasound.so.2'); x = c.CDLL('libX11.so.6')
# A new install has it muted.
m = c.c_void_p(); assert a.snd_mixer_open(c.byref(m), 0) == 0
assert a.snd_mixer_attach(m, b'hw:0') == 0; a.snd_mixer_selem_register(m, None, None); a.snd_mixer_load(m)
a.snd_mixer_first_elem.restype = a.snd_mixer_elem_next.restype = c.c_void_p
a.snd_mixer_selem_get_name.restype = c.c_char_p
e = a.snd_mixer_first_elem(m)
while e:
    e = c.c_void_p(e)
    name = a.snd_mixer_selem_get_name(e)
    if name in (b'Master', b'PCM', b'Speaker', b'Front', b'Headphone'):
        lo, hi = c.c_long(), c.c_long()
        a.snd_mixer_selem_get_playback_volume_range(e, c.byref(lo), c.byref(hi))
        a.snd_mixer_selem_set_playback_switch_all(e, 1)
        a.snd_mixer_selem_set_playback_volume_all(e, hi)
    e = a.snd_mixer_elem_next(e)
pcm = c.c_void_p()
assert a.snd_pcm_open(c.byref(pcm), b'plughw:0', 0, 0) == 0
# S16_LE, interleaved, 2 channels, 48000 Hz, resample, 60 ms of buffer.
assert a.snd_pcm_set_params(pcm, 2, 3, 2, 48000, 1, 60000) == 0
a.snd_pcm_writei.restype = c.c_long; a.snd_pcm_avail_update.restype = c.c_long
x.XOpenDisplay.restype = c.c_void_p; x.XCreateSimpleWindow.restype = c.c_ulong
for f in (x.XDefaultRootWindow,): f.restype = c.c_ulong
d = c.c_void_p(x.XOpenDisplay(None)); root = x.XDefaultRootWindow(d)
w = x.XCreateSimpleWindow(d, c.c_ulong(root), 0, 0, 640, 480, 0, c.c_ulong(0), c.c_ulong(0))
class Attr(c.Structure):
    _fields_ = [('bp', c.c_ulong), ('bgp', c.c_ulong), ('bdp', c.c_ulong), ('bd', c.c_ulong), ('bg', c.c_int), ('wg', c.c_int),
                ('bs', c.c_int), ('bpl', c.c_ulong), ('bpx', c.c_ulong), ('su', c.c_int), ('em', c.c_long), ('dnp', c.c_long),
                ('or_', c.c_int), ('cm', c.c_ulong), ('cur', c.c_ulong)]
at = Attr(or_=1)
x.XChangeWindowAttributes(d, c.c_ulong(w), c.c_ulong(1 << 9), c.byref(at))
x.XMapRaised(d, c.c_ulong(w)); x.XSync(d, 0)
def paint(white):
    x.XSetWindowBackground(d, c.c_ulong(w), c.c_ulong(0xffffff if white else 0))
    x.XClearWindow(d, c.c_ulong(w)); x.XFlush(d)
rate, click = 48000, 480
tone = b''.join(struct.pack('<hh', v, v) for v in (16000 if (i // 24) % 2 == 0 else -16000 for i in range(click)))
def block(at_frame, frames):
    out = bytearray(frames * 4)
    for k in range(at_frame // rate, (at_frame + frames) // rate + 1):
        p = k * rate + rate // 2
        lo, hi = max(p, at_frame), min(p + click, at_frame + frames)
        if lo < hi: out[(lo - at_frame) * 4:(hi - at_frame) * 4] = tone[(lo - p) * 4:(hi - p) * 4]
    return bytes(out)
written, k, off_at, clicks, xruns = 0, 0, None, 0, 0
start = time.monotonic()
while time.monotonic() - start < secs:
    avail = a.snd_pcm_avail_update(pcm)
    if avail < 0:
        xruns += 1; a.snd_pcm_recover(pcm, int(avail), 1); continue
    if avail >= 240:
        n = a.snd_pcm_writei(pcm, block(written, int(avail)), c.c_ulong(avail))
        if n > 0: written += n
    delay = c.c_long()
    if a.snd_pcm_delay(pcm, c.byref(delay)) == 0:
        played = written - delay.value
        p = k * rate + rate // 2
        if played >= p - 96:
            time.sleep(max(0, (p - played) / rate))
            paint(True); off_at = time.monotonic() + 0.1; k += 1; clicks += 1
    if off_at and time.monotonic() >= off_at:
        paint(False); off_at = None
    time.sleep(0.001)
print('clicks', clicks, 'xruns', xruns, 'written', written)
