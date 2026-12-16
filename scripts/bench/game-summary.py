#!/usr/bin/env python3
"""Reads the files game-bench.sh wrote (<mode>-<test>-<n>.out/.host) and prints a markdown table of the median of the runs
for each mode and test, with each run's value and the Mac-side CPU and GPU use. Usage: game-summary.py <outdir>"""
import glob, json, os, re, statistics, sys

out = sys.argv[1]
ansi = re.compile(r"\x1b\[[0-9;]*m")
PAT = {
    "glmark2": r"glmark2 Score: (\d+)", "glmark2-es2": r"glmark2 Score: (\d+)",
    "vkmark": r"vkmark Score: (\d+)", "stk": r"Average FPS: ([\d.]+)", "0ad": r"average FPS: ([\d.]+)", "0ad-vk": r"average FPS: ([\d.]+)",
}
rows = {}
for f in sorted(glob.glob(os.path.join(out, "*.out"))):
    mode, test, n = re.match(r"(.+?)-(glmark2-es2|glmark2|vkmark|stk|0ad-vk|0ad)-(\d+)\.out$", os.path.basename(f)).groups()
    m = re.findall(PAT[test], ansi.sub("", open(f, errors="replace").read()))
    host = {}
    try:
        host = json.loads(open(f[:-4] + ".host").read())
    except Exception:
        pass
    rows.setdefault((test, mode), []).append((float(m[-1]) if m else None, host))
for (test, mode), runs in sorted(rows.items()):
    vals = [v for v, _ in runs if v is not None]
    def mean(key, sub):
        a = [h[key][sub] for _, h in runs if h.get(key)]
        return round(sum(a) / len(a), 1) if a else None
    med = statistics.median(vals) if vals else None
    print(f"{test:12} {mode:8} median {med}  runs {vals}  notvm cpu% {mean('notvm_cpu_pct','mean')} (max {mean('notvm_cpu_pct','max')})"
          f"  render-server cpu% {mean('render_server_cpu_pct','mean')}  gpu util% mean {mean('gpu_util_pct','mean')} max {mean('gpu_util_pct','max')}")
