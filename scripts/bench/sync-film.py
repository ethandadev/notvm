#!/usr/bin/env python3
"""sync-film.py film.mp4: picture minus sound for every click and white square of sync-guest.py in a recording made
with `notvm ctl <disk> record film.mp4 <seconds> --sound`. Needs ffmpeg and ffprobe."""
import array, subprocess, sys, re
f = sys.argv[1]
pcm = array.array('h', subprocess.run(['ffmpeg', '-v', 'error', '-i', f, '-map', '0:a', '-ac', '1', '-ar', '48000', '-f', 's16le', '-'], capture_output=True, check=True).stdout)
astart = float(subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'a', '-show_entries', 'stream=start_time', '-of', 'csv=p=0', f], capture_output=True, text=True).stdout.split()[0])
clicks, last = [], -48000
for i, v in enumerate(pcm):
    if abs(v) > 6000 and i - last > 24000:
        clicks.append(i / 48000 + astart); last = i
r = subprocess.run(['ffmpeg', '-v', 'info', '-i', f, '-map', '0:v', '-vf', 'crop=600:440:20:20,scale=1:1,format=gray,showinfo', '-fps_mode', 'passthrough', '-f', 'rawvideo', '-'], capture_output=True, check=True)
times = [float(m) for m in re.findall(rb'pts_time:([0-9.]+)', r.stderr)]
assert len(times) == len(r.stdout), (len(times), len(r.stdout))
squares, white = [], False
for t, v in zip(times, r.stdout):
    if v > 128 and not white: squares.append(t)
    white = v > 128
d = []
for t in clicks:
    near = min(squares, key=lambda s: abs(s - t), default=None)
    if near is not None and abs(near - t) < 0.4: d.append((t, (near - t) * 1000))
ms = sorted(x for _, x in d)
print(f'audio {len(pcm) / 48000:.2f} s, video {times[-1]:.2f} s, frames {len(times)}, clicks {len(clicks)}, squares {len(squares)}, paired {len(d)}')
if ms:
    print(f'picture minus sound, ms: mean {sum(ms) / len(ms):+.1f} median {ms[len(ms) // 2]:+.1f} p5 {ms[len(ms) // 20]:+.1f} p95 {ms[len(ms) * 19 // 20]:+.1f} min {ms[0]:+.1f} max {ms[-1]:+.1f}')
    m = 0
    while True:
        part = [x for t, x in d if m * 60 <= t < (m + 1) * 60]
        if not part: break
        print(f'  minute {m + 1}: n {len(part)} mean {sum(part) / len(part):+.1f}'); m += 1
