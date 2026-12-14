#!/usr/bin/env python3
"""The notvm film's sound: a 120 BPM track and its foley, all synthesised with numpy.

The film exports every cue and section mark from the same timeline the picture is drawn from
(NotvmFilm --cues cues.json), so each hit, click and drop lands on its frame.

usage: make_sound.py cues.json out.wav
"""
import json
import sys
import wave

import numpy as np

SR = 48000
BEAT = 0.5
STEP = BEAT / 4
rng = np.random.default_rng(11)


# ---------------------------------------------------------------- basics

def hz(note):
    """MIDI note number to Hz."""
    return 440.0 * 2 ** ((note - 69) / 12)


def times(dur):
    return np.arange(int(round(dur * SR))) / SR


def fades(x, a=0.002, r=0.004):
    n = x.shape[-1]
    na, nr = min(n, int(a * SR)), min(n, int(r * SR))
    if na:
        x[..., :na] *= np.linspace(0, 1, na)
    if nr:
        x[..., -nr:] *= np.linspace(1, 0, nr)
    return x


def st(x, p=0.0):
    """Mono to stereo, constant power; p may be an array (a moving pan)."""
    a = (np.clip(p, -1, 1) + 1) * np.pi / 4
    return np.stack([x * np.cos(a), x * np.sin(a)]) * 1.414


def noise(n):
    return rng.normal(0, 1, n)


def spectral(x, lo=None, hi=None, order=4):
    """Zero-phase high-pass at lo and/or low-pass at hi."""
    n = len(x)
    X = np.fft.rfft(x, n)
    f = np.fft.rfftfreq(n, 1 / SR)
    if lo:
        X *= 1 / np.sqrt(1 + (lo / np.maximum(f, 1)) ** order)
    if hi:
        X *= 1 / np.sqrt(1 + (f / hi) ** order)
    return np.fft.irfft(X, n)


def norm(x):
    return x / (np.max(np.abs(x)) + 1e-9)


def sweep_noise(dur, f0, f1, bw=0.6, hop=256, nfft=1024):
    """Noise through a band whose centre glides from f0 to f1 (Hz)."""
    n = int(dur * SR)
    frames = n // hop + 4
    fc = f0 * (f1 / f0) ** np.linspace(0, 1, frames)
    lf = np.log2(np.maximum(np.fft.rfftfreq(nfft, 1 / SR), 1))[None, :]
    mag = np.exp(-((lf - np.log2(fc)[:, None]) / bw) ** 2)
    spec = mag * np.exp(1j * rng.uniform(0, 2 * np.pi, mag.shape))
    fr = np.fft.irfft(spec, nfft, axis=1) * np.hanning(nfft)[None, :]
    out = np.zeros(frames * hop + nfft)
    for i in range(frames):
        out[i * hop:i * hop + nfft] += fr[i]
    return norm(out[nfft // 2:nfft // 2 + n])


def saw(f, dur, cutoff, cutoff_end=None, kmax=48, phase=0.0):
    """Band-limited saw by additive synthesis, its harmonics shaped by a moving low-pass."""
    t = times(dur)
    fc = cutoff if cutoff_end is None else cutoff * (cutoff_end / cutoff) ** (t / max(dur, 1e-3))
    out = np.zeros(len(t))
    for k in range(1, kmax + 1):
        fk = f * k
        if fk > 15000:
            break
        out += (1 / k) / np.sqrt(1 + (fk / fc) ** 4) * np.sin(2 * np.pi * fk * t + k * (0.3 + phase))
    return out


def add(buf, x, t0, gain=1.0):
    if x.ndim == 1:
        x = st(x) * 0.707
    s = int(round(t0 * SR))
    if s >= buf.shape[1]:
        return
    if s < 0:
        x, s = x[:, -s:], 0
    e = min(buf.shape[1], s + x.shape[1])
    buf[:, s:e] += x[:, :e - s] * gain


def layer(*parts):
    """Sum stereo (or mono) sounds of different lengths, each as (sound, delay, gain)."""
    n = max(int(d * SR) + p.shape[-1] for p, d, _ in parts)
    out = np.zeros((2, n))
    for p, d, g in parts:
        add(out, p.copy(), d, g)
    return out


# ---------------------------------------------------------------- drums

def kick(decay=0.2, f0=200, f1=54):
    t = times(0.45)
    ph = 2 * np.pi * np.cumsum(f1 + (f0 - f1) * np.exp(-t / 0.028)) / SR
    x = np.sin(ph) * np.exp(-t / decay) + noise(len(t)) * np.exp(-t / 0.0022) * 0.3
    return fades(np.tanh(2.6 * x) / np.tanh(2.6), a=0.0004, r=0.03)


def clap():
    t = times(0.36)
    body = []
    for _ in range(2):  # two independent noises, so the clap is wide
        x = spectral(noise(len(t)), 900, 5200)
        e = sum(np.where(t >= d, np.exp(-(t - d) / 0.0065), 0) for d in (0, 0.0095, 0.019))
        e = e + np.where(t >= 0.027, 0.75 * np.exp(-(t - 0.027) / 0.085), 0)
        body.append(norm(x * e))
    return fades(np.stack(body) * 0.62, r=0.02)


def snare():
    t = times(0.22)
    body = np.sin(2 * np.pi * 188 * t * (1 - 0.2 * t)) * np.exp(-t / 0.055)
    rattle = norm(spectral(noise(len(t)), 1800, 9000)) * np.exp(-t / 0.065)
    return fades(0.6 * body + 0.62 * rattle, r=0.02)


def hat(open_=False):
    d = 0.13 if open_ else 0.022
    t = times(d * 4)
    x = spectral(noise(len(t)), 7800, None, 6)
    metal = sum(np.sign(np.sin(2 * np.pi * f * t)) for f in (4211, 5409, 6757, 8123, 9871))
    x = norm(x) * 0.8 + spectral(metal, 7000, 13000) * 0.09
    return fades(x * np.exp(-t / d) * 0.36, r=0.01)


def shaker():
    t = times(0.1)
    x = norm(spectral(noise(len(t)), 5500, 11000))
    return fades(x * np.sin(np.pi * np.clip(t / 0.09, 0, 1)) ** 2 * 0.2)


# ---------------------------------------------------------------- tuned

def bass_note(note, dur, bright=1.0):
    f = hz(note)
    t = times(dur)
    x = saw(f * 2, dur, 1300 * bright, 260, kmax=24) * 0.7 + np.sin(2 * np.pi * f * t) * 0.52
    x += np.sin(2 * np.pi * f * 2 * t) * 0.24
    return fades(np.tanh(1.7 * x) * 0.6, a=0.004, r=0.025)


def pluck(note, dur=0.45, decay=0.16, bright=1.0):
    f = hz(note)
    t = times(dur)
    idx = 2.1 * bright * np.exp(-t / 0.045)
    x = np.sin(2 * np.pi * f * t + idx * np.sin(2 * np.pi * f * 2.0 * t))
    x += 0.35 * np.sin(2 * np.pi * f * 4.0 * t) * np.exp(-t / 0.03)
    return fades(x * np.exp(-t / decay) * 0.8, a=0.0015, r=0.02)


def stab(notes, dur=0.28, cutoff=3600):
    """A short bright chord, wide."""
    left = sum(saw(hz(n - 0.07), dur, cutoff, 500, kmax=30) for n in notes)
    right = sum(saw(hz(n + 0.07), dur, cutoff, 500, kmax=30, phase=1.1) for n in notes)
    x = np.stack([left, right]) / len(notes)
    return fades(x * np.exp(-times(dur) / (dur * 0.45)), a=0.003, r=0.03)


def pad(notes, dur, cutoff=1500, attack=0.3, release=0.35):
    t = times(dur)
    out = np.zeros((2, len(t)))
    for ch, sign in enumerate((-1, 1)):
        for n in notes:
            for det in (0.02, 0.11):
                out[ch] += saw(hz(n + sign * det), dur, cutoff, kmax=20, phase=ch * 0.7)
    out /= len(notes) * 2
    e = np.minimum(1, t / attack) * np.minimum(1, (dur - t) / release)
    return out * np.clip(e, 0, 1)


def bell(note, dur=1.4, decay=1.0):
    f = hz(note)
    t = times(dur)
    x = sum(a * np.sin(2 * np.pi * f * r * t) * np.exp(-t / (decay * d))
            for r, a, d in ((1, 1, 0.9), (2.0, 0.3, 0.5), (2.76, 0.28, 0.35), (5.4, 0.1, 0.18)))
    return fades(x * 0.45, a=0.001, r=0.05)


# ---------------------------------------------------------------- foley

def whoosh(dur, pan=0.0, up=True, lo=380, hi=5200):
    dur = max(dur, 0.08)
    x = sweep_noise(dur, lo if up else hi, hi if up else lo, bw=0.7)
    t = np.linspace(0, 1, len(x))
    e = np.sin(np.pi * t ** 0.85) ** 2
    return fades(st(x * e * 0.6, np.linspace(-pan, pan, len(x)) if pan else 0.0))


def boom(pitch):
    """A tuned hit for one word: a kick, a low note and a bright tick of the same note."""
    t = times(0.5)
    f = hz(33 + pitch)
    low = np.sin(2 * np.pi * f * t) * np.exp(-t / 0.18) + 0.55 * np.sin(2 * np.pi * f * 2 * t) * np.exp(-t / 0.14)
    low += 0.22 * np.sin(2 * np.pi * f * 4 * t) * np.exp(-t / 0.09)
    return layer((kick(0.2), 0, 0.95), (low, 0, 0.75), (pluck(69 + pitch, 0.35, 0.09), 0, 0.3), (clap(), 0, 0.22))


def hit(chord):
    crash = norm(spectral(noise(int(0.6 * SR)), 2500, 12000)) * np.exp(-times(0.6) / 0.12)
    return layer((kick(), 0, 0.9), (stab([c + 12 for c in chord], 0.3), 0, 0.55), (st(crash), 0, 0.14), (clap(), 0, 0.35))


def impact():
    t = times(1.7)
    sub = np.sin(2 * np.pi * np.cumsum(32 + 58 * np.exp(-t / 0.16)) / SR) * np.exp(-t / 0.55)
    crash = norm(spectral(noise(len(t)), 250, 7000)) * np.exp(-t / 0.3)
    wide = norm(spectral(noise(len(t)), 3000, 14000)) * np.exp(-t / 0.55)
    x = layer((np.tanh(1.6 * sub), 0, 0.68), (kick(0.3), 0, 0.9), (crash, 0, 0.3), (st(wide, 0.6), 0.0, 0.07), (st(wide[::-1][::-1], -0.6), 0.004, 0.07))
    return fades(x, a=0.0004, r=0.3)


def logo():
    """The last hit: an impact and a bright Cmaj9 struck across it."""
    parts = [(impact(), 0, 0.85)]
    for i, n in enumerate((60, 67, 72, 76, 79, 86)):
        parts.append((st(bell(n, 3.6, 1.7), (i - 2.5) / 4), 0.022 * i, 0.4))
    return layer(*parts)


def shimmer(dur):
    parts = []
    for i, n in enumerate((88, 91, 95, 96, 100, 103, 100, 108)):
        parts.append((st(bell(n, 0.7, 0.35), np.sin(i * 2.1) * 0.8), i * dur / 9, 0.22))
    return layer(*parts)


def click(pitch=0.0, base=3600, decay=0.0035):
    t = times(0.03)
    x = np.sin(2 * np.pi * base * 2 ** (pitch / 24) * t) * np.exp(-t / decay) + noise(len(t)) * np.exp(-t / 0.0012) * 0.45
    return fades(x * 0.5, a=0.0002)


def keystroke(pitch, deep=False):
    t = times(0.07)
    x = norm(spectral(noise(len(t)), 1800, 6500)) * np.exp(-t / (0.006 if not deep else 0.012)) * 0.6
    x += np.sin(2 * np.pi * (170 if not deep else 110) * 2 ** (pitch / 36) * t) * np.exp(-t / 0.012) * 0.55
    return st(fades(x * 0.7, a=0.0003), rng.uniform(-0.18, 0.18))


def thock(pitch=0.0):
    t = times(0.22)
    x = np.sin(2 * np.pi * 170 * 2 ** (pitch / 12) * t * (1 - 0.3 * t)) * np.exp(-t / 0.045)
    x += norm(spectral(noise(len(t)), 500, 1800)) * np.exp(-t / 0.01) * 0.55
    return fades(x * 0.8, a=0.0004)


def keycap(pitch, pan):
    return layer((st(thock(-6), pan * 0.6), 0, 1.0), (st(pluck(69 + pitch, 0.5, 0.2), pan), 0, 0.42))


def shut():
    """The lid coming down: a soft wooden thud and a small latch."""
    t = times(0.6)
    low = np.sin(2 * np.pi * 62 * t * (1 - 0.2 * t)) * np.exp(-t / 0.14)
    body = norm(spectral(noise(len(t)), 120, 1100)) * np.exp(-t / 0.035)
    return layer((np.tanh(1.5 * (low + 0.7 * body)) * 0.9, 0, 1.0), (click(0, 2200, 0.006), 0.012, 0.5))


def breath(dur):
    x = sweep_noise(dur, 500, 900, bw=1.0)
    t = np.linspace(0, 1, len(x))
    tone = np.sin(2 * np.pi * hz(45) * times(dur)[:len(x)]) * 0.5
    return st(fades((x * 0.18 + tone * 0.3) * np.sin(np.pi * t) ** 2))


def chirp(dur):
    """Exactly as long as the resume it stands for, rising."""
    t = times(dur)
    f = 440 * 4 ** (t / dur)
    ph = 2 * np.pi * np.cumsum(f) / SR
    x = np.sin(ph) + 0.22 * np.sin(2 * ph)
    e = (0.35 + 0.65 * t / dur) * (1 - np.clip((t - dur + 0.012) / 0.012, 0, 1))
    return st(fades(x * e * 0.24, a=0.004))


def shutter():
    out = layer((click(9, 1900, 0.008), 0, 1.0), (click(2, 1500, 0.01), 0.055, 0.9), (thock(9), 0.0, 0.25))
    add(out, norm(spectral(noise(int(0.09 * SR)), 3000, 9000)) * np.exp(-times(0.09) / 0.018), 0.008, 0.22)
    return out


def glitch(dur):
    t = times(dur)
    sq = np.sign(np.sin(2 * np.pi * 98 * t)) * 0.5 + np.sign(np.sin(2 * np.pi * 1470 * t)) * 0.18
    steps = (rng.uniform(0, 1, len(t) // 600 + 1) > 0.42).astype(float).repeat(600)[:len(t)]
    x = np.round((sq + noise(len(t)) * 0.28) * 4) / 4 * steps
    return st(fades(spectral(x, 150, 7000) * 0.32), 0)


def alert():
    """The bad-news double tone."""
    def beep(n):
        t = times(0.11)
        return fades((np.sin(2 * np.pi * hz(n) * t) + 0.3 * np.sin(2 * np.pi * hz(n) * 3 * t)) * np.exp(-t / 0.07) * 0.4, r=0.02)
    return layer((beep(70), 0, 1.0), (beep(63), 0.1, 1.0))


def rewind(dur):
    t = times(dur)
    f = 500 * 2 ** (2.6 * t / dur) * (1 + 0.25 * np.sin(2 * np.pi * 38 * t))
    x = np.sin(2 * np.pi * np.cumsum(f) / SR) * 0.35
    n = sweep_noise(dur, 1200, 6500, bw=0.6)[:len(t)]
    return st(fades((x[:len(n)] + 0.4 * n) * 0.55))


def clone(pitch):
    parts = [(whoosh(0.2, 0.8, True), 0, 0.45)]
    for i, n in enumerate((76, 79, 83)):
        parts.append((st(pluck(n + pitch, 0.35, 0.1), (i - 1) * 0.6), 0.028 * i, 0.3))
    return layer(*parts)


def count(dur, pitch):
    """Ticks that crowd in as a number counts up, and a small bell when it lands."""
    parts, tt, i = [], 0.0, 0
    while tt < dur - 0.05:
        parts.append((click(i * 1.4, 2900), tt, 0.3 + 0.5 * tt / dur))
        tt += 0.052 - 0.028 * tt / dur
        i += 1
    parts.append((st(bell(84 + int(pitch) * 2, 0.6, 0.35)), dur - 0.04, 0.3))
    return layer(*parts)


PENTA = [0, 2, 4, 7, 9]


def tile(i, pan):
    """Each bento tile lands on the next note up the scale."""
    n = 72 + PENTA[i % 5] + 12 * (i // 5)
    return layer((st(pluck(n, 0.5, 0.17, 0.8), pan), 0, 0.5), (st(click(i, 2400, 0.004), pan), 0, 0.45), (st(thock(-4), pan), 0, 0.3))


def suck(dur):
    x = sweep_noise(dur, 400, 7000, bw=0.8)
    t = np.linspace(0, 1, len(x))
    return st(fades(x * t ** 2.6 * 0.7, r=0.004))


def reverse(dur):
    """A backwards cymbal up to a hit."""
    n = int(dur * SR)
    t = np.linspace(0, 1, n)
    out = np.stack([norm(spectral(noise(n), 2200, 13000)), norm(spectral(noise(n), 2200, 13000))])
    return fades(out * np.exp(5.0 * (t - 1)) * 0.55, r=0.003)


def power_off(dur):
    """A machine going off: a tone and its air falling away, and a small relay."""
    t = times(dur)
    f = 520 * 0.16 ** (t / dur)
    tone = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t / (dur * 0.6)) * 0.5
    return layer((st(fades(tone, a=0.002, r=0.03)), 0, 1.0), (whoosh(dur, 0.0, False, 150, 3200), 0, 0.55),
                 (thock(-9), 0, 0.6))


def riser(dur):
    """Air and a chord's worth of tone climbing for as long as asked, loudest at the very end."""
    t = times(dur)
    u = t / dur
    air = sweep_noise(dur, 300, 9000, bw=0.7)[:len(t)]
    u, t = u[:len(air)], t[:len(air)]
    f = hz(57) * 2 ** (2 * u)
    ph = 2 * np.pi * np.cumsum(f) / SR
    tone = np.sin(ph) + 0.6 * np.sin(1.5 * ph) + 0.35 * np.sin(2 * ph)
    e = 0.2 + 0.8 * u ** 1.6
    x = (air * 0.75 + tone * 0.24) * e
    return st(fades(x, a=0.02, r=0.006))


def foley(c, chord):
    k, d, pan, pitch = c["kind"], c["dur"], c["pan"], c["pitch"]
    if k == "boom":
        return boom(pitch)
    if k == "kick":
        return st(kick(0.3, 190, 48)) * 0.707
    if k == "off":
        return power_off(d)
    if k == "riser":
        return riser(d)
    if k == "slash":
        return layer((whoosh(0.16, 0.9, True, 1200, 9000), 0, 0.9), (st(bell(100, 0.5, 0.25)), 0.02, 0.35))
    if k == "hit":
        return hit(chord)
    if k == "impact":
        return impact()
    if k == "rise":
        return whoosh(d, 0.0, True, 200, 2600) * 0.9
    if k == "lid":
        return layer((whoosh(d, 0.0, True, 300, 1500), 0, 0.6), (click(0, 1500, 0.008), 0.02, 0.4))
    if k == "wake":
        return layer((st(bell(76, 1.2, 0.7)), 0, 0.45), (st(bell(81, 1.4, 0.8)), 0.09, 0.45), (st(bell(88, 1.4, 0.8)), 0.18, 0.3))
    if k == "down":
        return whoosh(d, 0.0, False, 120, 2400) * 0.8
    if k == "shimmer":
        return shimmer(d)
    if k == "wipe":
        return whoosh(d, 1.0, True, 500, 8000)
    if k == "pop":
        return layer((st(pluck(72 + pitch, 0.3, 0.08, 0.6)), 0, 0.6), (click(pitch, 1800), 0, 0.3))
    if k == "flick":
        return layer((st(pluck(76 + pitch, 0.35, 0.1)), 0, 0.5), (click(pitch, 2600), 0, 0.7))
    if k == "key":
        return keystroke(pitch)
    if k == "space":
        return keystroke(-8, deep=True)
    if k == "enter":
        return layer((thock(2), 0, 1.0), (keystroke(0, deep=True), 0, 1.0))
    if k == "reverse":
        return reverse(d)
    if k == "slam":
        return layer((kick(0.34, 150, 44), 0, 1.0), (norm(spectral(noise(int(0.3 * SR)), 80, 900)) * np.exp(-times(0.3) / 0.05), 0, 0.7))
    if k == "tick":
        return layer((click(pitch), 0, 1.0), (st(bell(91 + pitch, 0.5, 0.25)), 0, 0.2))
    if k == "softtick":
        return layer((click(pitch * 1.5, 3000, 0.003), 0, 0.7), (st(pluck(84 + pitch, 0.2, 0.05, 0.3)), 0, 0.18))
    if k == "shut":
        return shut()
    if k == "breath":
        return breath(d)
    if k == "chirp":
        return chirp(d)
    if k == "bell":
        return layer((st(bell(76 + pitch, 1.6, 0.9)), 0, 0.6), (st(bell(83 + pitch, 1.6, 0.9)), 0.012, 0.3))
    if k == "shutter":
        return shutter()
    if k == "swish":
        return whoosh(d, pan, True, 600, 6500) * 0.85
    if k == "glitch":
        return glitch(d)
    if k == "alert":
        return alert()
    if k == "rewind":
        return rewind(d)
    if k == "clack":
        return layer((click(pitch, 1400, 0.012), 0, 1.0), (click(pitch + 7, 2700, 0.008), 0, 0.6), (thock(pitch), 0, 0.5))
    if k == "clone":
        return clone(pitch)
    if k == "keycap":
        return keycap(pitch, pan)
    if k == "press":
        return layer((thock(-10), 0, 1.0), (click(3, 1600, 0.01), 0, 0.8), (kick(0.12), 0, 0.5))
    if k == "zoom":
        return layer((whoosh(d, 0.0, True, 150, 9000), 0, 1.0), (chirp(d), 0, 0.45))
    if k == "land":
        return layer((hit(chord), 0, 0.8), (whoosh(0.4, 0.0, False, 200, 5000), 0, 0.5))
    if k == "count":
        return count(d, pitch)
    if k == "tile":
        return tile(int(pitch), pan)
    if k == "suck":
        return suck(d)
    if k == "logo":
        return logo()
    raise SystemExit(f"make_sound: no sound for cue kind {k!r}")


# ---------------------------------------------------------------- the score

# A minor, one chord per bar, counted from the drop: (bass note, chord)
CHORDS = [(33, [57, 60, 64]), (29, [57, 60, 65]), (36, [55, 60, 64]), (31, [55, 59, 62])]
# the hook over each chord, on these sixteenths of the bar
HOOK_STEPS = [0, 3, 6, 8, 11, 14]
HOOK = [[76, 81, 84, 81, 76, 79], [77, 81, 84, 81, 77, 79], [76, 79, 84, 79, 76, 74], [74, 79, 83, 79, 74, 71]]
BASS_STEPS = {0: 0, 3: 0, 6: 12, 8: 0, 10: 0, 14: 7}


def bar_of(t, drop):
    return int(np.floor((t - drop) / (4 * BEAT) + 1e-6)) % 4


def score(doc):
    m = doc["marks"]
    length = float(doc["length"])
    n = int((length + 2) * SR)
    drums, bass, tune, pads = (np.zeros((2, n)) for _ in range(4))
    duck = np.zeros(n)
    K, C, H, OH, SH, SN = kick(), clap(), hat(), hat(True), shaker(), snare()
    drop = m["drop"]

    def put_kick(t, g=1.0):
        add(drums, K.copy(), t, g)
        s = int(t * SR)
        e = min(n, s + int(0.45 * SR))
        duck[s:e] = np.maximum(duck[s:e], g * np.exp(-np.arange(e - s) / SR / 0.12))

    def steps(t0, t1):
        i = 0
        while t0 + i * STEP < t1 - 1e-6:
            t = t0 + i * STEP
            since = t - drop
            yield t, int(round(since / STEP)) % 16
            i += 1

    def groove(t0, t1, tune_on=False, bass_on=True, stabs=False, full=True, arp=False, gain=1.0):
        for t, s in steps(t0, t1):
            b = bar_of(t, drop)
            root, chord = CHORDS[b]
            if s % 4 == 0:
                put_kick(t, 0.95 * gain)
            if s in (4, 12) and full:
                add(drums, C.copy(), t, 0.72 * gain)
            if s % 4 == 2:
                add(drums, OH.copy(), t, 0.42 * gain)
            else:
                add(drums, H.copy(), t + (0.004 if s % 2 else 0), (0.5 if s % 2 == 0 else 0.3) * gain)
            if full and s % 2 == 1:
                add(drums, st(SH.copy(), 0.45), t, 0.6 * gain)
            if bass_on and s in BASS_STEPS:
                add(bass, bass_note(root + BASS_STEPS[s], STEP * (2.2 if s in (0, 8) else 1.4)), t, 0.85 * gain)
            if stabs and s in (2, 7, 10):
                add(tune, stab([c + 12 for c in chord], 0.2, 3000), t, 0.3 * gain)
            if tune_on and s in HOOK_STEPS:
                i = HOOK_STEPS.index(s)
                add(tune, st(pluck(HOOK[b][i], 0.5, 0.17), 0.3 if i % 2 else -0.3), t, 0.36 * gain)
            if arp:
                note = [chord[0], chord[1], chord[2], chord[0] + 12][(s + (s // 4)) % 4] + 24
                add(tune, st(pluck(note, 0.22, 0.07, 0.6), 0.55 if s % 2 else -0.55), t, 0.13 * gain)

    def roll(t0, t1, g0=0.15, g1=0.7):
        """A snare roll that doubles its speed as it goes."""
        t = t0
        while t < t1 - 0.02:
            u = (t - t0) / (t1 - t0)
            add(drums, SN.copy(), t, g0 + (g1 - g0) * u)
            t += STEP if u < 0.5 else STEP / 2

    # --- the hook: words alone, then the floor starts to move
    add(pads, pad([45, 52, 57, 60], drop - m["aLaptop"], 700, attack=1.0, release=0.1), m["aLaptop"], 0.5)
    for i, t in enumerate((drop - 2.0, drop - 1.5, drop - 1.0)):
        put_kick(t, 0.36 + 0.14 * i)
    for t, s in steps(drop - 1.75, drop - 0.125):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.12 + 0.3 * (t - 2) / 2)
    roll(drop - 1.0, drop - 0.125, 0.12, 0.62)
    add(tune, reverse(1.0), drop - 1.125, 0.45)

    # --- it just thinks it is: the drop
    groove(drop, m["inside"], tune_on=True, stabs=True)
    # --- the names: the hook steps aside
    groove(m["inside"], m["custom"], tune_on=False, stabs=True)
    groove(m["custom"], m["command"], stabs=False, full=False, gain=0.8)
    # --- the command: everything holds its breath
    add(pads, pad([45, 57, 64], m["none"] - m["command"], 650, attack=0.05, release=0.05), m["command"], 0.4)
    # --- none: a half-time answer
    for t, g in ((m["none"], 1.0), (m["none"] + 0.75, 0.6), (m["none"] + 1.25, 0.75)):
        put_kick(t, g)
    add(drums, C.copy(), m["none"] + 1.0, 0.8)
    add(bass, bass_note(33, 0.9, 0.7), m["none"], 0.7)
    add(bass, bass_note(29, 0.7, 0.7), m["none"] + 1.25, 0.7)
    add(pads, pad([57, 60, 64, 71], 2.0, 1500, attack=0.02), m["none"], 0.55)
    for t, s in steps(m["none"] + 0.5, m["close"] - 0.25):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.22)
    roll(m["close"] - 0.375, m["close"], 0.1, 0.4)
    # --- close it: it all goes quiet
    add(pads, pad([53, 57, 60, 64], m["slam"] - m["close"], 800, attack=0.05, release=0.08), m["close"], 0.55)
    add(pads, pad([41, 48, 57], m["resume"] - m["slam"], 500, attack=0.5, release=0.1), m["slam"], 0.35)
    for i, note in enumerate((76, 72, 69)):
        add(tune, st(pluck(note, 0.7, 0.28, 0.5), 0.2), m["close"] + 0.25 * i, 0.3)
    put_kick(m["slam"] + 0.82, 0.28)
    put_kick(m["slam"] + 1.02, 0.18)
    # --- and it is back
    add(pads, pad([57, 60, 65, 69], 2.0, 1900, attack=0.02), m["resume"], 0.5)
    groove(m["resume"] + 0.5, m["goAhead"], tune_on=True, bass_on=True, full=False, gain=0.7)
    # --- go ahead, break it
    add(bass, bass_note(33, 0.45), m["goAhead"], 0.8)
    add(bass, bass_note(31, 0.45), m["goAhead"] + 0.5, 0.8)
    # shut down: only a low chord under it
    add(pads, pad([45, 52, 57], m["snapshot"] - m["powerOff"], 500, attack=0.05, release=0.05), m["powerOff"], 0.4)
    groove(m["snapshot"], m["broke"], tune_on=True)
    # it breaks: the beat lands, then the floor goes
    put_kick(m["broke"], 1.0)
    add(bass, bass_note(28, 0.45, 0.6), m["broke"], 0.8)
    add(pads, pad([46, 52, 58], m["goBack"] - m["powerOff2"], 450, attack=0.04, release=0.04), m["powerOff2"], 0.45)
    # going back: one hit, the disk flies, and it all returns as the machine boots
    put_kick(m["goBack"], 1.0)
    add(bass, bass_note(33, 0.4), m["goBack"], 0.85)
    roll(m["boot"] - 0.25, m["boot"], 0.14, 0.5)
    groove(m["boot"], m["clone"], tune_on=True, stabs=True)
    groove(m["clone"], m["keys"], tune_on=True, stabs=True, arp=True)
    # --- the three keys
    add(pads, pad([57, 64, 69, 71], m["immersive"] - m["keys"], 2200, attack=0.6, release=0.05), m["keys"], 0.5)
    put_kick(m["keys"], 0.6)
    roll(m["immersive"] - 0.5, m["immersive"] - 0.125, 0.12, 0.6)
    # --- immersive
    put_kick(m["immersive"], 1.0)
    add(pads, pad([45, 57, 60, 64, 71], 0.9, 2600, attack=0.01, release=0.2), m["immersive"], 0.6)
    add(bass, bass_note(33, 0.5), m["immersive"], 0.8)
    add(pads, pad([41, 53, 57, 60, 64], m["app"] - m["full"], 2600, attack=0.01, release=0.1), m["full"], 0.55)
    # the screen is the machine's: a held beat before the app
    for k, t in enumerate((m["full"], m["full"] + 0.5)):
        put_kick(t, 1.0 if k == 0 else 0.85)
        add(bass, bass_note(29, 0.42), t, 0.75)
    add(drums, C.copy(), m["full"] + 0.5, 0.7)
    for t, s in steps(m["full"] + 0.25, m["app"]):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.3)
    # --- the app: the hook comes back, open
    add(pads, pad([48, 55, 60, 64, 71], m["reads"] - m["app"], 2000, attack=0.02, release=0.1), m["app"], 0.45)
    groove(m["app"], m["reads"], tune_on=True, gain=0.9)
    # --- the numbers: the drive
    groove(m["reads"], m["writes"], stabs=True, arp=True)
    # (the slow row loses the floor)
    put_kick(m["writes"], 0.85)
    put_kick(m["writes"] + 0.5, 0.45)
    add(pads, pad([53, 57, 60, 64], m["slower"] - m["writes"], 700, attack=0.02, release=0.05), m["writes"], 0.55)
    add(bass, bass_note(29, 0.8, 0.5), m["writes"], 0.6)
    # --- slower, on purpose
    add(bass, bass_note(33, 0.4), m["slower"], 0.8)
    add(bass, bass_note(36, 0.45), m["purpose"], 0.8)
    add(pads, pad([55, 60, 64, 67], 0.5, 2000, attack=0.01), m["purpose"], 0.45)
    add(pads, pad([53, 57, 60, 64, 69], m["scratch"] - m["safe"], 1300, attack=0.12, release=0.1), m["safe"], 0.55)
    for i, note in enumerate((72, 76, 79, 81)):
        add(tune, st(pluck(note, 0.9, 0.35, 0.4), -0.3 + 0.2 * i), m["safe"] + 0.14 * i, 0.3)
    for t, s in steps(m["safe"] + 0.5, m["scratch"]):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.2)
    # --- written from scratch, in rust, free, open source
    for t, s in steps(m["scratch"], m["rust"]):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.3 if s % 4 else 0.45)
    for k, note in enumerate((33, 36, 40)):
        put_kick(m["scratch"] + 0.25 * k, 0.8)
        add(bass, bass_note(note, 0.22), m["scratch"] + 0.25 * k, 0.8)
    for t, note in ((m["rust"], 33), (m["rust"] + 0.5, 36), (m["rust"] + 1.0, 38)):
        put_kick(t, 0.95)
        add(bass, bass_note(note, 0.4), t, 0.85)
        add(drums, C.copy(), t + 0.25, 0.4)
    roll(m["bento"] - 0.375, m["bento"], 0.14, 0.65)
    add(tune, reverse(0.6), m["bento"] - 0.6, 0.45)
    # --- everything at once, and then it builds into the logo
    groove(m["bento"], m["riser"], tune_on=True, stabs=True, arp=True)
    for k, t in enumerate(np.arange(m["riser"], m["end"] - 0.2, BEAT / 2)):
        put_kick(float(t), 0.7 + 0.1 * k)
        add(bass, bass_note(33 + 2 * k, 0.2), float(t), 0.7 + 0.08 * k)
    roll(m["riser"], m["end"] - 0.125, 0.2, 0.95)
    add(pads, pad([55, 59, 62, 67, 71], m["end"] - 0.125 - m["riser"], 3200, attack=0.7, release=0.02), m["riser"], 0.6)
    # --- the end card: the hit rings, then a quiet pulse under the command
    add(pads, pad([48, 55, 60, 64, 67, 71, 74], length - m["end"], 1700, attack=0.05, release=1.4), m["end"], 0.7)
    add(bass, bass_note(36, 1.4, 0.5), m["end"], 0.6)
    for t in np.arange(m["end"] + 1.0, m["url"] + 0.6, BEAT):
        put_kick(float(t), 0.34)
    for t, s in steps(m["end"] + 1.0, m["url"] + 0.75):
        if s % 2 == 0:
            add(drums, H.copy(), t, 0.14)
    for i, note in enumerate((79, 84, 88, 86)):
        add(tune, st(pluck(note, 1.4, 0.55, 0.5), -0.35 + 0.23 * i), m["url"] + 0.25 * i, 0.34)
    add(tune, st(bell(91, 2.2, 1.2)), m["url"] + 1.0, 0.22)

    # sidechain: everything tuned breathes with the kick
    duck = np.clip(duck, 0, 1)
    bass *= 1 - 0.6 * duck
    tune *= 1 - 0.32 * duck
    pads *= 1 - 0.55 * duck
    return drums, bass, tune, pads


# ---------------------------------------------------------------- the mix

def convolve(x, ir):
    size = 1 << (len(x) + len(ir) - 1).bit_length()
    return np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(ir, size), size)[:len(x)]


def reverb(x, seconds, lo=180, hi=7000):
    """The wet signal alone, from a decaying-noise room, different in each ear."""
    t = times(seconds)
    out = np.zeros_like(x)
    for ch in range(2):
        ir = noise(len(t)) * np.exp(-t / (seconds / 6.9))
        ir = spectral(ir, lo, hi, 2)
        ir[:int(0.014 * SR)] = 0
        out[ch] = convolve(x[ch], ir / np.sqrt(np.sum(ir ** 2)))
    return out


def echo(x, delay, feedback, count=4):
    """A ping-pong echo."""
    out = np.zeros_like(x)
    d = int(delay * SR)
    for i in range(1, count + 1):
        src = x if i % 2 == 0 else x[::-1]
        out[:, i * d:] += src[:, :x.shape[1] - i * d] * feedback ** i
    return out


def stutter(x, t0, t1, slice_=0.0625):
    """The music catches on one slice and repeats it, getting quieter."""
    a, b, w = int(t0 * SR), int(t1 * SR), int(slice_ * SR)
    grain = x[:, a - w:a].copy()
    fades(grain, 0.002, 0.004)
    i, k = a, 0
    while i < b:
        m = min(w, b - i)
        x[:, i:i + m] = grain[:, :m] * (0.75 * 0.84 ** k)
        i += w
        k += 1


def lufs(x):
    """Integrated loudness of a stereo signal, after ITU-R BS.1770 (K-weighted, gated)."""
    n = x.shape[1]
    size = 1 << (n + SR).bit_length()
    z = np.exp(-2j * np.pi * np.fft.rfftfreq(size))
    shelf = (1.53512485958697 - 2.69169618940638 * z + 1.19839281085285 * z ** 2) / (1 - 1.69065929318241 * z + 0.73248077421585 * z ** 2)
    high = (1 - 2 * z + z ** 2) / (1 - 1.99004745483398 * z + 0.99007225036621 * z ** 2)
    k = np.fft.irfft(np.fft.rfft(x, size) * shelf * high, size)[:, :n]
    block, hop = int(0.4 * SR), int(0.1 * SR)
    p = np.array([np.mean(k[:, i:i + block] ** 2, axis=1).sum() for i in range(0, n - block + 1, hop)])
    level = lambda v: -0.691 + 10 * np.log10(v + 1e-12)
    p = p[level(p) > -70]
    p = p[level(p) > level(p.mean()) - 10]
    return level(p.mean())


def main():
    cues_path, out_path = sys.argv[1], sys.argv[2]
    doc = json.load(open(cues_path))
    length = float(doc["length"])
    m = doc["marks"]
    drums, bass, tune, pads = score(doc)
    n = drums.shape[1]

    music = 0.82 * drums + 0.6 * bass + 1.0 * tune + 0.66 * pads
    music += 0.16 * reverb(0.5 * drums * 0.4 + tune + pads, 1.3) + 0.35 * echo(tune, 3 * STEP, 0.42)
    # the broken machine: the music catches, but only after the beat it breaks on has landed
    stutter(music, m["broke"] + 0.25, m["powerOff2"])

    fx = np.zeros((2, n))
    for c in doc["cues"]:
        chord = CHORDS[bar_of(c["t"], m["drop"])][1]
        add(fx, foley(c, chord), c["t"], 0.78 * c["gain"])
    fx += 0.14 * reverb(fx, 1.5)

    mix = music + fx
    # (filtered before the gate: a zero-phase filter would smear the hits back into the silences)
    for ch in range(2):
        mix[ch] = spectral(mix[ch], 30, None, 4)
        # a low shelf: the sub below 60 Hz a few dB down, so small speakers lose nothing they need
        mix[ch] -= 0.36 * spectral(mix[ch], None, 60, 4)

    # silence before the big hits: what was ringing stops, and nothing new starts
    gate = np.ones(n)
    for a, b in doc["silences"]:
        i, j, r = int(a * SR), int(b * SR), int(0.012 * SR)
        gate[i:j] = 0
        gate[i - r:i] = np.minimum(gate[i - r:i], np.linspace(1, 0, r))
    mix *= gate

    end = int(length * SR)
    mix = mix[:, :end]
    tail = int(0.7 * SR)
    mix[:, -tail:] *= np.linspace(1, 0, tail) ** 1.5

    # master: a gentle soft clip for density, then -14 LUFS, with peaks no higher than -1.6 dBFS,
    # which leaves AAC headroom
    level = np.percentile(np.abs(mix), 99.7)
    mix = np.tanh(mix / level * 0.95)
    mix *= 10 ** ((-14.0 - lufs(mix)) / 20)
    mix *= min(1.0, 10 ** (-1.6 / 20) / np.max(np.abs(mix)))

    q = mix.T * 8388607 + (rng.uniform(-0.5, 0.5, mix.T.shape) + rng.uniform(-0.5, 0.5, mix.T.shape))
    q = np.clip(np.round(q), -8388608, 8388607).astype("<i4")
    raw = q.reshape(-1).view(np.uint8).reshape(-1, 4)[:, :3].tobytes()
    with wave.open(out_path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(3)
        w.setframerate(SR)
        w.writeframes(raw)
    print(f"wrote {out_path}: {length:.2f} s, {len(doc['cues'])} cues")


if __name__ == "__main__":
    main()
