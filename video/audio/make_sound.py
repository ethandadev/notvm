#!/usr/bin/env python3
"""The notvm reel's sound: a 120 BPM track in A minor plus foley, all synthesised with numpy.

Every effect is placed from the cue list the film itself exports (NotvmFilm --cues cues.json),
so each slam, clack, keystroke and hit lands on the frame it belongs to. The music follows the
chapter map: a countdown intro, a groove, a drop on "none", a breakdown that stops dead for the
pause (18.75 to 19.0 s is silent), half time for the snapshots, the main drop for the speed
chapter, a build into the logo hit and a resolve under the end card.

usage: make_sound.py cues.json out.wav
"""
import json
import sys
import wave

import numpy as np

SR = 48000
rng = np.random.default_rng(7)
BEAT = 0.5
A4 = 440.0


def hz(note):
    """MIDI note number to Hz."""
    return A4 * 2 ** ((note - 69) / 12)


def env_exp(n, decay):
    return np.exp(-np.arange(n) / SR / decay)


def fades(x, a=0.002, r=0.004):
    n = len(x)
    na, nr = min(n, int(a * SR)), min(n, int(r * SR))
    if na:
        x[:na] *= np.linspace(0, 1, na)
    if nr:
        x[-nr:] *= np.linspace(1, 0, nr)
    return x


def pan_st(x, p):
    """Mono to stereo, constant power; p may be an array (moving pan)."""
    a = (np.clip(p, -1, 1) + 1) * np.pi / 4
    return np.stack([x * np.cos(a), x * np.sin(a)])


def band_noise(dur, fc0, fc1, bw=0.5, hop=256, n_fft=1024, curve="exp"):
    """Noise through a band that sweeps from fc0 to fc1 (Hz), by spectral synthesis."""
    n = int(dur * SR)
    frames = n // hop + 4
    t = np.linspace(0, 1, frames)
    fc = fc0 * (fc1 / fc0) ** t if curve == "exp" else fc0 + (fc1 - fc0) * t
    f = np.fft.rfftfreq(n_fft, 1 / SR)
    lf = np.log2(np.maximum(f, 1))[None, :]
    mag = np.exp(-((lf - np.log2(fc)[:, None]) / bw) ** 2)
    ph = rng.uniform(0, 2 * np.pi, mag.shape)
    spec = mag * np.exp(1j * ph)
    fr = np.fft.irfft(spec, n_fft, axis=1) * np.hanning(n_fft)[None, :]
    out = np.zeros(frames * hop + n_fft)
    for i in range(frames):
        out[i * hop:i * hop + n_fft] += fr[i]
    out = out[n_fft // 2:n_fft // 2 + n]
    return out / (np.max(np.abs(out)) + 1e-9)


def lp_spectral(x, fc):
    """Zero-phase low-pass by FFT (static cutoff)."""
    X = np.fft.rfft(x)
    f = np.fft.rfftfreq(len(x), 1 / SR)
    X *= 1 / np.sqrt(1 + (f / fc) ** 4)
    return np.fft.irfft(X, len(x))


def hp_spectral(x, fc):
    X = np.fft.rfft(x)
    f = np.fft.rfftfreq(len(x), 1 / SR)
    X *= 1 / np.sqrt(1 + (fc / np.maximum(f, 1)) ** 4)
    return np.fft.irfft(X, len(x))


def saw(f, dur, cutoff, cutoff_end=None, kmax=60):
    """Band-limited saw by additive synthesis, with a (time-varying) low-pass shaped spectrum."""
    n = int(dur * SR)
    t = np.arange(n) / SR
    fc = np.full(n, cutoff) if cutoff_end is None else cutoff * (cutoff_end / cutoff) ** (t / max(dur, 1e-3))
    out = np.zeros(n)
    for k in range(1, kmax + 1):
        fk = f * k
        if fk > 16000:
            break
        a = (1 / k) / np.sqrt(1 + (fk / fc) ** 4)
        out += a * np.sin(2 * np.pi * fk * t + k * 0.3)
    return out


# ---------------------------------------------------------------- instruments

def kick(gain=1.0, decay=0.32, f0=160, f1=46):
    n = int(0.6 * SR)
    t = np.arange(n) / SR
    f = f1 + (f0 - f1) * np.exp(-t / 0.03)
    ph = 2 * np.pi * np.cumsum(f) / SR
    x = np.sin(ph) * np.exp(-t / decay)
    click = rng.normal(0, 1, n) * np.exp(-t / 0.003) * 0.25
    return fades(np.tanh(1.6 * (x + click)) * gain)


def clap(gain=1.0):
    n = int(0.35 * SR)
    t = np.arange(n) / SR
    noise = band_noise(0.35, 1500, 1500, bw=0.6)
    e = np.zeros(n)
    for d in (0, 0.011, 0.022):
        e += np.where(t >= d, np.exp(-(t - d) / 0.008), 0)
    e += np.where(t >= 0.03, 0.7 * np.exp(-(t - 0.03) / 0.11), 0)
    return fades(noise * e * gain * 0.6)


def hat(gain=1.0, open_=False):
    d = 0.16 if open_ else 0.03
    n = int((d * 4) * SR)
    x = hp_spectral(rng.normal(0, 1, n), 7500)
    x /= np.max(np.abs(x)) + 1e-9
    return fades(x * env_exp(n, d) * gain * 0.35)


def pluck_fm(f, dur, gain=1.0, index=2.5, ratio=2.0, decay=0.18):
    n = int(dur * SR)
    t = np.arange(n) / SR
    idx = index * np.exp(-t / 0.08)
    x = np.sin(2 * np.pi * f * t + idx * np.sin(2 * np.pi * f * ratio * t))
    return fades(x * np.exp(-t / decay) * gain)


def bell(f, dur=1.6, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    x = np.zeros(n)
    for r, a, d in ((1, 1, 1.2), (2.76, 0.5, 0.6), (5.4, 0.25, 0.3), (8.93, 0.12, 0.18)):
        x += a * np.sin(2 * np.pi * f * r * t) * np.exp(-t / d)
    return fades(x * gain * 0.5, a=0.001)


def pad(notes, dur, gain=1.0, cutoff=1400, attack=0.25):
    n = int(dur * SR)
    t = np.arange(n) / SR
    x = np.zeros(n)
    for m in notes:
        for det in (-0.08, 0.0, 0.07):
            x += saw(hz(m + det), dur, cutoff, kmax=24) * 0.3
    e = np.minimum(1, t / attack) * np.minimum(1, (dur - t) / 0.3)
    return x * np.clip(e, 0, 1) * gain / max(1, len(notes))


# ---------------------------------------------------------------- foley

def whoosh(dur, pan=0.0, up=True, gain=1.0):
    dur = max(dur, 0.06)
    lo, hi = 350, 4200
    x = band_noise(dur + 0.08, lo if up else hi, hi if up else lo, bw=0.7)
    n = len(x)
    t = np.linspace(0, 1, n)
    e = np.sin(np.pi * np.clip(t * 1.05, 0, 1)) ** 2
    p = np.linspace(-pan, pan, n) if pan else 0.0
    return pan_st(fades(x * e * gain * 0.55), p)


def thock(pitch=0.0, gain=1.0):
    n = int(0.25 * SR)
    t = np.arange(n) / SR
    f = 190 * 2 ** (pitch / 12)
    x = np.sin(2 * np.pi * f * t * (1 - 0.3 * t)) * np.exp(-t / 0.05)
    x += band_noise(0.25, 900, 600, bw=0.6) * np.exp(-t / 0.012) * 0.6
    return pan_st(fades(x * gain * 0.8, a=0.0005), 0)


def clack(pitch=0.0, gain=1.0):
    n = int(0.15 * SR)
    t = np.arange(n) / SR
    k = 2 ** (pitch / 12)
    x = 0.7 * np.sin(2 * np.pi * 1250 * k * t) * np.exp(-t / 0.025) + 0.45 * np.sin(2 * np.pi * 2480 * k * t) * np.exp(-t / 0.015)
    x += rng.normal(0, 1, n) * np.exp(-t / 0.002) * 0.5
    return pan_st(fades(x * gain * 0.7, a=0.0003), 0)


def tick(pitch=0.0, gain=1.0):
    n = int(0.03 * SR)
    t = np.arange(n) / SR
    x = np.sin(2 * np.pi * 4200 * 2 ** (pitch / 24) * t) * np.exp(-t / 0.004) + rng.normal(0, 1, n) * np.exp(-t / 0.0015) * 0.4
    return pan_st(fades(x * gain * 0.45, a=0.0002), 0)


def key(pitch=0.0, gain=1.0):
    n = int(0.06 * SR)
    t = np.arange(n) / SR
    x = band_noise(0.06, 2600 * 2 ** (pitch / 36), 2400, bw=0.5) * np.exp(-t / 0.008) * 0.7
    x += np.sin(2 * np.pi * 130 * t) * np.exp(-t / 0.012) * 0.5
    return pan_st(fades(x * gain * 0.6, a=0.0003), rng.uniform(-0.15, 0.15))


def impact(gain=1.0, big=True):
    n = int(1.6 * SR)
    t = np.arange(n) / SR
    f = 30 + 30 * np.exp(-t / 0.25)
    sub = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t / 0.6)
    crash = lp_spectral(rng.normal(0, 1, n), 2500) * np.exp(-t / 0.35)
    crash /= np.max(np.abs(crash)) + 1e-9
    k = np.zeros(n)
    kk = kick(1.0, decay=0.4)
    k[:len(kk)] = kk
    x = 0.9 * sub + 0.35 * crash + 0.8 * k
    return pan_st(fades(np.tanh(1.3 * x) * gain * 0.85, a=0.0005, r=0.2), 0)


def slam(gain=1.0):
    n = int(0.5 * SR)
    t = np.arange(n) / SR
    x = np.sin(2 * np.pi * 70 * t * (1 - 0.25 * t)) * np.exp(-t / 0.18)
    x += lp_spectral(rng.normal(0, 1, n), 900) * np.exp(-t / 0.05) * 1.6
    x += rng.normal(0, 1, n) * np.exp(-t / 0.002) * 0.5
    return pan_st(fades(np.tanh(1.5 * x) * gain * 0.85, a=0.0003), 0)


def pop(pitch=0.0, gain=1.0):
    n = int(0.09 * SR)
    t = np.arange(n) / SR
    f = 700 * 2 ** (pitch / 12) * (1 - 0.35 * t / 0.09)
    x = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t / 0.03)
    return pan_st(fades(x * gain * 0.5, a=0.0005), 0)


def tone(dur, pitch=0.0, gain=1.0):
    f = hz(69 + pitch)
    x = pluck_fm(f, dur + 0.5, gain=0.6, index=1.6, ratio=3.0, decay=0.35) + 0.4 * bell(f * 2, dur + 0.5, 0.4)
    return pan_st(x * gain, 0)


def glass(pitch=0.0, gain=1.0):
    return pan_st(bell(2093 * 2 ** (pitch / 12) / 2, 1.0, gain), 0)


def scrape(dur, gain=1.0):
    return whoosh(dur, 0, True, gain * 0.7)


def swell(dur, gain=1.0):
    x = band_noise(dur, 800, 6000, bw=0.9)
    t = np.linspace(0, 1, len(x))
    return pan_st(fades(x * t ** 2 * gain * 0.5, r=0.002), 0)


def riser(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    noise = band_noise(dur, 500, 9000, bw=0.8)
    f = 220 * 2 ** (2 * t / dur)
    s = np.sin(2 * np.pi * np.cumsum(f) / SR) + 0.5 * np.sin(2 * np.pi * np.cumsum(f * 1.5) / SR)
    e = (t / dur) ** 2
    return pan_st(fades((0.6 * noise + 0.25 * s) * e * gain * 0.6, r=0.003), 0)


def ratchet(dur, gain=1.0, rate0=22, rate1=10):
    n = int(dur * SR)
    out = np.zeros(n + int(0.03 * SR))
    tt = 0.0
    i = 0
    while tt < dur:
        c = tick(rng.uniform(-3, 3), 1.0)[0]
        s = int(tt * SR)
        out[s:s + len(c)] += c
        r = rate0 + (rate1 - rate0) * tt / dur
        tt += 1 / r
        i += 1
    return pan_st(out[:n] * gain * 1.6, 0)


def flap(dur, pan=0.0, gain=1.0):
    x = band_noise(dur + 0.05, 1200, 2600, bw=0.6)
    t = np.linspace(0, 1, len(x))
    e = np.sin(np.pi * t) ** 6 + 0.6 * np.exp(-((t - 0.5) / 0.08) ** 2)
    return pan_st(fades(x * e * gain * 0.6), pan)


def zip_(dur, down=False, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    f0, f1 = (300, 2400) if not down else (2400, 300)
    f = f0 * (f1 / f0) ** (t / dur)
    x = np.sign(np.sin(2 * np.pi * np.cumsum(f) / SR)) * 0.15 + band_noise(dur, f0 * 2, f1 * 2, bw=0.5) * 0.4
    x = lp_spectral(x, 6000)
    return pan_st(fades(x * np.sin(np.pi * t / dur) * gain * 0.6), 0)


def whirr(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    f = 180 * 2 ** (1.5 * t / dur)
    am = 0.5 + 0.5 * np.sin(2 * np.pi * (8 + 30 * t / dur) * t)
    x = np.sin(2 * np.pi * np.cumsum(f) / SR) * am + band_noise(dur, 600, 3000, bw=0.5) * 0.3 * am
    return pan_st(fades(x * gain * 0.4, a=0.05), 0)


def fall(dur, pan=0.0, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    f = 1400 * (300 / 1400) ** (t / dur)
    x = np.sin(2 * np.pi * np.cumsum(f) / SR) * (1 - t / dur)
    return pan_st(fades(x * gain * 0.25), pan)


def chirp(dur, gain=1.0):
    """Exactly `dur` long: the 0.40 s resume, rising linearly in pitch."""
    n = int(round(dur * SR))
    t = np.arange(n) / SR
    f = 440 + (1760 - 440) * t / dur
    ph = 2 * np.pi * np.cumsum(f) / SR
    x = np.sin(ph) + 0.25 * np.sin(2 * ph) + 0.1 * np.sin(3 * ph)
    return pan_st(fades(x * gain * 0.4, a=0.002, r=0.003), 0)


def shutter(gain=1.0):
    a = clack(9, 1.0)[0]
    b = clack(4, 0.8)[0]
    n = int(0.2 * SR)
    x = np.zeros(n)
    x[:len(a)] += a
    s = int(0.045 * SR)
    x[s:s + len(b)] += b[:n - s]
    x += band_noise(0.2, 3000, 1500, bw=0.6) * env_exp(n, 0.02) * 0.3
    return pan_st(x * gain, 0)


def glitch(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    sq = np.sign(np.sin(2 * np.pi * 110 * t)) * 0.5 + np.sign(np.sin(2 * np.pi * 1630 * t)) * 0.2
    gate = (np.floor(t / (BEAT / 8)) % 2 == 0).astype(float) * (rng.uniform(0.4, 1, n // 64 + 1).repeat(64)[:n])
    x = np.round((sq + rng.normal(0, 0.3, n)) * 4) / 4 * gate
    return pan_st(fades(x * gain * 0.35), 0)


def shatter(gain=1.0):
    n = int(1.0 * SR)
    out = np.zeros(n)
    for _ in range(26):
        s = int(rng.uniform(0, 0.25) * SR)
        b = bell(rng.uniform(2500, 7000) / 2, 0.4, rng.uniform(0.2, 0.6))
        e = min(n - s, len(b))
        out[s:s + e] += b[:e]
    out += hp_spectral(rng.normal(0, 1, n), 3000) * env_exp(n, 0.08) * 0.3
    return pan_st(out * gain * 0.6, 0)


def rewind(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    f = 600 * 2 ** (3 * t / dur) * (1 + 0.3 * np.sin(2 * np.pi * 40 * t))
    ph = 2 * np.pi * np.cumsum(f) / SR
    x = (np.sin(ph) + 0.4 * np.sin(2.01 * ph)) * 0.4 + band_noise(dur, 1500, 6000, bw=0.6) * 0.4
    return pan_st(fades(x * gain * 0.6), np.sin(2 * np.pi * 6 * t) * 0.6)


def suck(dur, gain=1.0):
    x = band_noise(dur, 6000, 500, bw=0.8)
    t = np.linspace(0, 1, len(x))
    return pan_st(fades(x * t ** 3 * gain * 0.7, r=0.002), 0)


def jet(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    x = band_noise(dur, 2500, 400, bw=0.9)
    f = 900 * (0.55 ** (t / dur))
    x += 0.2 * np.sin(2 * np.pi * np.cumsum(f) / SR)
    e = np.exp(-((t / dur - 0.25) / 0.25) ** 2)
    return pan_st(fades(x * e * gain * 0.7), np.linspace(-0.9, 0.9, n))


def blip(pitch=0.0, gain=1.0):
    n = int(0.07 * SR)
    t = np.arange(n) / SR
    f = hz(81 + pitch)
    x = np.sign(np.sin(2 * np.pi * f * t)) * 0.3 * np.exp(-t / 0.03)
    return pan_st(fades(lp_spectral(x, 5000) * gain), 0)


def card(pan=0.0, gain=1.0):
    a = thock(-3, 0.8)
    w = whoosh(0.12, 0, False, 0.4)
    n = max(a.shape[1], w.shape[1])
    out = np.zeros((2, n))
    out[:, :a.shape[1]] += a
    out[:, :w.shape[1]] += w
    return out * gain


def toggle(gain=1.0):
    a = clack(7, 0.8)
    b = blip(12, 0.5)
    n = int(0.15 * SR)
    out = np.zeros((2, n))
    out[:, :a.shape[1]] += a
    s = int(0.04 * SR)
    out[:, s:s + b.shape[1]] += b[:, :n - s]
    return out * gain


def logo(gain=1.0):
    imp = impact(1.0)
    n = int(3.0 * SR)
    out = np.zeros((2, n))
    out[:, :imp.shape[1]] += imp
    for m, d, a in ((57, 0.0, 0.6), (64, 0.0, 0.5), (72, 0.0, 0.4), (76, 0.06, 0.35), (83, 0.12, 0.3)):
        b = bell(hz(m), 2.6, a)
        s = int(d * SR)
        out[:, s:s + len(b)] += pan_st(b, (m - 70) / 20)[:, :n - s]
    return out * gain


def mixs(*xs):
    """Sum stereo arrays of different lengths."""
    n = max(x.shape[1] for x in xs)
    out = np.zeros((2, n))
    for x in xs:
        out[:, :x.shape[1]] += x
    return out


def rip(dur, gain=1.0):
    crackle = ratchet(dur, 0.5, 70, 35)
    return mixs(whoosh(dur, 0, False, gain), crackle * gain)


def pullback(dur, gain=1.0):
    n = int(dur * SR)
    t = np.arange(n) / SR
    rumble = lp_spectral(rng.normal(0, 1, n), 160) * np.sin(np.pi * t / dur)
    rumble /= np.max(np.abs(rumble)) + 1e-9
    return mixs(whoosh(dur, 0, False, gain), pan_st(rumble * 0.5 * gain, 0))


FOLEY = {
    "whoosh": lambda c: whoosh(c["dur"], c["pan"], True, c["gain"]),
    "whoosh_down": lambda c: whoosh(c["dur"], c["pan"], False, c["gain"]),
    "swish": lambda c: whoosh(max(0.08, c["dur"]), c["pan"], True, c["gain"] * 0.6),
    "thock": lambda c: thock(c["pitch"], c["gain"]),
    "clack": lambda c: clack(c["pitch"], c["gain"]),
    "tick": lambda c: tick(c["pitch"], c["gain"]),
    "key": lambda c: key(c["pitch"], c["gain"]),
    "enter": lambda c: mixs(thock(4, c["gain"]), key(0, 1.0)),
    "keycap": lambda c: thock(-8 + c["pitch"], c["gain"] * 1.2),
    "impact": lambda c: impact(c["gain"]),
    "slam": lambda c: slam(c["gain"]),
    "pop": lambda c: pop(c["pitch"], c["gain"]),
    "tone": lambda c: tone(c["dur"], c["pitch"], c["gain"]),
    "glass": lambda c: glass(c["pitch"], c["gain"]),
    "scrape": lambda c: scrape(c["dur"], c["gain"]),
    "swell": lambda c: swell(max(0.1, c["dur"]), c["gain"]),
    "riser": lambda c: riser(c["dur"], c["gain"]),
    "rip": lambda c: rip(c["dur"], c["gain"]),
    "ratchet": lambda c: ratchet(c["dur"], c["gain"]),
    "shuffle": lambda c: ratchet(c["dur"], c["gain"], 30, 30),
    "flap": lambda c: flap(c["dur"], c["pan"], c["gain"]),
    "zip": lambda c: zip_(c["dur"], False, c["gain"]),
    "zip_down": lambda c: zip_(c["dur"], True, c["gain"]),
    "whirr": lambda c: whirr(c["dur"], c["gain"]),
    "fall": lambda c: fall(c["dur"], c["pan"], c["gain"]),
    "split": lambda c: whoosh(c["dur"], -1.0, True, c["gain"] * 0.7) + whoosh(c["dur"], 1.0, True, c["gain"] * 0.7),
    "shimmer": lambda c: pan_st(sum(np.pad(bell(hz(84 + i * 3), 0.5, 0.3), (int(i * 0.05 * SR), int((5 - i) * 0.05 * SR))) for i in range(6)), 0) * c["gain"],
    "plop": lambda c: pop(-10, c["gain"]),
    "trickle": lambda c: ratchet(c["dur"], c["gain"] * 0.8, 24, 40),
    "pullback": lambda c: pullback(c["dur"], c["gain"]),
    "chirp": lambda c: chirp(c["dur"], c["gain"]),
    "ticks": lambda c: ratchet(c["dur"], c["gain"], 40, 25),
    "shutter": lambda c: shutter(c["gain"]),
    "glitch": lambda c: glitch(c["dur"], c["gain"]),
    "shatter": lambda c: shatter(c["gain"]),
    "rewind": lambda c: rewind(c["dur"], c["gain"]),
    "suck": lambda c: suck(c["dur"], c["gain"]),
    "clone": lambda c: mixs(whoosh(c["dur"], c["pan"], True, c["gain"] * 0.6), pan_st(pluck_fm(hz(76 + c["pitch"]), c["dur"], 0.4), 0)),
    "jet": lambda c: jet(c["dur"], c["gain"]),
    "blip": lambda c: blip(c["pitch"], c["gain"]),
    "card": lambda c: card(c["pan"], c["gain"]),
    "toggle": lambda c: toggle(c["gain"]),
    "logo": lambda c: logo(c["gain"]),
    "tape_stop": None,
}


# ---------------------------------------------------------------- music

CHORDS = [  # A minor: Am F C G, one chord per bar (2 s)
    (57, [57, 60, 64]), (53, [53, 57, 60]), (48, [48, 52, 55]), (55, [55, 59, 62]),
]


def section(t):
    """Which part of the arrangement plays at t."""
    if t < 2.0: return "count"
    if t < 3.5: return "build1"
    if t < 4.0: return "riser"
    if t < 9.0: return "groove"
    if t < 9.5: return "predrop"
    if t < 11.0: return "drop"
    if t < 17.0: return "groove2"
    if t < 17.5: return "groove2"
    if t < 18.75: return "pause"
    if t < 19.4: return "silence"
    if t < 20.0: return "groove"
    if t < 21.0: return "drum"
    if t < 22.5: return "groove"
    if t < 28.5: return "half"
    if t < 34.5: return "main"
    if t < 38.0: return "dash"
    if t < 39.0: return "build2"
    if t < 39.5: return "logo"
    if t < 46.0: return "end"
    return "none"


def add(buf, x, t0, gain=1.0):
    s = int(round(t0 * SR))
    if s >= buf.shape[1]:
        return
    if x.ndim == 1:
        x = np.stack([x, x]) * 0.7071
    e = min(buf.shape[1], s + x.shape[1])
    if s < 0:
        x = x[:, -s:]
        s = 0
    buf[:, s:e] += x[:, :e - s] * gain


def music(length):
    n = int(length * SR) + SR
    drums = np.zeros((2, n))
    bass = np.zeros((2, n))
    synth = np.zeros((2, n))
    kick_env = np.zeros(n)
    K = kick()
    sixteenth = BEAT / 4

    def put_kick(t, g=1.0):
        add(drums, K, t, g)
        s = int(t * SR)
        m = min(n - s, int(0.4 * SR))
        kick_env[s:s + m] = np.maximum(kick_env[s:s + m], g * np.exp(-np.arange(m) / SR / 0.11))

    steps = int(length / sixteenth)
    for i in range(steps):
        t = i * sixteenth
        sec = section(t + 1e-6)
        beat_i, sub = divmod(i, 4)
        bar = int(t // 2.0)
        root, chord = CHORDS[bar % 4]
        on_beat = sub == 0
        if sec == "count":
            if on_beat:
                put_kick(t, 0.7)
        elif sec in ("build1",):
            if on_beat:
                put_kick(t, 0.9)
            if sub == 2:
                add(drums, hat(0.6), t)
        elif sec == "riser":
            add(drums, clap(0.25 + 0.6 * (t - 3.5) / 0.5), t)  # a snare roll on 16ths
        elif sec in ("groove", "groove2", "drop", "main", "dash", "drum", "half", "end"):
            big = sec in ("drop", "main")
            if sec == "half":
                if i % 8 == 0 or i % 16 == 6:
                    put_kick(t, 1.0)
                if i % 16 == 8:
                    add(drums, clap(1.0), t)
            elif sec == "drum":
                if sub in (0, 2):
                    put_kick(t, 0.95)
                if beat_i % 2 == 1 and on_beat:
                    add(drums, clap(0.9), t)
            elif sec == "end":
                if t < 43.5 and on_beat and beat_i % 2 == 0:
                    put_kick(t, 0.7)
                elif t >= 43.5 and on_beat and beat_i % 4 == 0:
                    put_kick(t, 0.5)
            else:
                if on_beat:
                    put_kick(t, 1.0)
                if on_beat and beat_i % 2 == 1:
                    add(drums, clap(1.0 if big else 0.85), t)
            # hats
            if sec != "end" or t < 43.5:
                hg = 0.55 if sub % 2 == 0 else 0.35
                if sec == "half":
                    hg *= 1.0 if sub % 2 == 0 else 0.0
                add(drums, hat(hg * (1.2 if big else 1.0), open_=(sub == 2 and big)), t)
            # bass: eighths (sixteenths in the drops)
            if sec in ("groove", "groove2", "drop", "main", "dash", "drum", "half"):
                if big or sub % 2 == 0:
                    f = hz(root - 24 + (12 if (big and sub == 3) else 0))
                    d = sixteenth * (0.9 if big else 1.8)
                    b = saw(f, d, 380 if not big else 600, 140, kmax=40) * 0.5
                    add(bass, fades(b, 0.003, 0.02), t)
            # arp
            if sec in ("groove2", "main", "half", "drop", "dash"):
                if sec != "half" or sub % 2 == 0:
                    note = chord[(i // 1) % 3] + 12 + (12 if (i // 3) % 2 else 0)
                    add(synth, pan_st(pluck_fm(hz(note), sixteenth * 2.2, 0.22 if sec != "main" else 0.28), 0.35 if i % 2 else -0.35), t)
        elif sec == "build2":
            u = (t - 38.0)
            if sub in (0, 2) or u > 0.5:
                add(drums, clap(0.3 + 0.7 * u), t)
            if on_beat:
                put_kick(t, 0.9)
        elif sec == "logo":
            pass
        elif sec == "pause":
            if t < 17.5:
                if on_beat:
                    put_kick(t, 1.0)
                add(drums, hat(0.4), t)
            elif on_beat and t >= 18.0:
                put_kick(t, 0.45)  # a heartbeat under the pause

    # pads: chords per bar where they belong
    pads = np.zeros((2, n))
    for bar in range(int(length // 2)):
        t = bar * 2.0
        root, chord = CHORDS[bar % 4]
        sec = section(t + 0.01)
        if sec in ("count", "groove2", "pause", "half", "end", "drop", "main"):
            g = {"count": 0.35, "groove2": 0.25, "pause": 0.5, "half": 0.3, "end": 0.55, "drop": 0.3, "main": 0.25}[sec]
            cut = 900 if sec in ("count", "pause") else 1600
            add(pads, pan_st(pad(chord + [chord[0] + 12], 2.1, g, cut), 0), t)
    # the end card's resolve: A minor add9, long
    add(pads, pan_st(pad([57, 60, 64, 71], 6.5, 0.6, 1800, attack=0.4), 0), 39.5)

    # sidechain bass, synths and pads from the kick
    duck = 1 - 0.75 * np.clip(kick_env, 0, 1)
    bass *= duck
    synth *= 1 - 0.5 * np.clip(kick_env, 0, 1)
    pads *= 1 - 0.6 * np.clip(kick_env, 0, 1)
    return drums, bass, synth, pads


def reverb(x, seconds=1.4, mix=0.25):
    n_ir = int(seconds * SR)
    t = np.arange(n_ir) / SR
    out = np.zeros_like(x)
    for ch in range(2):
        ir = rng.normal(0, 1, n_ir) * np.exp(-t / (seconds / 6.9))
        ir = lp_spectral(ir, 6000)
        ir[:int(0.012 * SR)] = 0
        ir /= np.sqrt(np.sum(ir ** 2))
        m = len(x[ch]) + n_ir
        nfft = 1 << (m - 1).bit_length()
        y = np.fft.irfft(np.fft.rfft(x[ch], nfft) * np.fft.rfft(ir, nfft), nfft)[:len(x[ch])]
        out[ch] = y
    return x + mix * out


def tape_stop(x, t0, dur):
    """Slows the mix to a halt over dur from t0, then silence (in place)."""
    s, n = int(t0 * SR), int(dur * SR)
    tt = np.arange(n) / SR
    pos = tt - tt ** 2 / (2 * dur)            # playback position as the rate falls 1 -> 0
    src = s + pos * SR
    for ch in range(2):
        seg = np.interp(src, np.arange(x.shape[1]), x[ch])
        x[ch, s:s + n] = seg * np.linspace(1, 0.2, n)


def main():
    cues_path, out_path = sys.argv[1], sys.argv[2]
    doc = json.load(open(cues_path))
    length = float(doc["length"])
    drums, bass, synth, pads = music(length)
    mus = 0.95 * drums + 0.8 * bass + 0.55 * synth + 0.6 * pads
    n = mus.shape[1]
    fx = np.zeros((2, n))
    for c in doc["cues"]:
        f = FOLEY.get(c["kind"])
        if f is None:
            continue
        add(fx, f(c), c["t"], 0.9)
    wet = reverb(fx, 1.3, 0.22)
    mus = reverb(mus, 1.1, 0.12)
    # the pause: on 18.75 the music winds down in a tenth of a second (the picture slows to a
    # fifth), then nothing at all until the hit on 19.0
    s0, s1 = doc["silence"]
    tape_stop(mus, s0, 0.1)
    a, b = int(s0 * SR), int(s1 * SR)
    mus[:, a + int(0.1 * SR):b] = 0
    gate = np.ones(n)
    gate[a:b] = 0
    gate[a - int(0.01 * SR):a] = np.linspace(1, 0, int(0.01 * SR))
    mix = mus + 0.9 * wet * gate
    # the film cuts to black at the end: a 30 ms fade so the cut has no click
    end = int(length * SR)
    mix = mix[:, :end]
    mix[:, -int(0.03 * SR):] *= np.linspace(1, 0, int(0.03 * SR))
    # master: gentle glue, then a soft clip, then peaks under -1 dBFS
    mix = np.tanh(1.2 * mix / (np.max(np.abs(mix)) + 1e-9) * 1.4) / np.tanh(1.68)
    peak = np.max(np.abs(mix))
    mix *= 10 ** (-1.2 / 20) / peak
    # 24-bit PCM with TPDF dither
    q = mix.T * 8388607 + (rng.uniform(-0.5, 0.5, mix.T.shape) + rng.uniform(-0.5, 0.5, mix.T.shape))
    q = np.clip(np.round(q), -8388608, 8388607).astype("<i4")
    raw = q.reshape(-1).view(np.uint8).reshape(-1, 4)[:, :3].tobytes()
    with wave.open(out_path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(3)
        w.setframerate(SR)
        w.writeframes(raw)
    print(f"wrote {out_path}: {length:.2f} s, {len(doc['cues'])} cues, peak {20 * np.log10(np.max(np.abs(mix))):.2f} dBFS")


if __name__ == "__main__":
    main()
