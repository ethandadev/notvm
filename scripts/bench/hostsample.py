#!/usr/bin/env python3
"""Sample the Mac's load while a guest benchmark runs: the CPU use of the notvm process tree (the process
and its child, which runs the machine) and of virgl_render_server, a separate helper, and the GPU's "Device Utilization %" from ioreg. Runs until SIGTERM/SIGINT, then prints one JSON
line with the means and maxima. Usage: hostsample.py <notvm pid> [interval seconds]"""
import json, re, signal, subprocess, sys, time

pid = sys.argv[1]
step = int(sys.argv[2]) if len(sys.argv) > 2 else 2
stop = False
def done(*_):
    global stop
    stop = True
signal.signal(signal.SIGTERM, done)
signal.signal(signal.SIGINT, done)

def children(p):
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,comm="], capture_output=True, text=True).stdout
    return {l.split()[0]: l.split(None, 2)[2] for l in out.splitlines() if l.split()[1] == p}

top = subprocess.Popen(["top", "-l", "0", "-s", str(step), "-o", "cpu", "-n", "12", "-stats", "pid,command,cpu"],
                       stdout=subprocess.PIPE, text=True)
vm, helper, gpu = [], [], []
cur = {}
samples = 0
def gpu_util():
    o = subprocess.run(["ioreg", "-r", "-d", "1", "-w0", "-c", "IOAccelerator"], capture_output=True, text=True).stdout
    m = re.search(r'"Device Utilization %"=(\d+)', o)
    return int(m.group(1)) if m else None

import threading
def poll_gpu():
    while not stop:
        g = gpu_util()
        if g is not None:
            gpu.append(g)
        time.sleep(1)
threading.Thread(target=poll_gpu, daemon=True).start()

kids = children(pid)
while not stop:
    line = top.stdout.readline()
    if not line:
        break
    if line.startswith("PID"):
        # a new sample begins: the first one is "since boot" and is dropped
        if cur and samples >= 1:
            vm.append(cur.get("vm", 0.0)); helper.append(cur.get("helper", 0.0))
        if cur:
            samples += 1
        cur = {}
        continue
    f = line.split()
    if len(f) < 3:
        continue
    try:
        c = float(f[-1])
    except ValueError:
        continue
    name = " ".join(f[1:-1])
    if "virgl_render" in name:
        cur["helper"] = cur.get("helper", 0.0) + c
    elif f[0] == pid or f[0] in kids:
        cur["vm"] = cur.get("vm", 0.0) + c
top.terminate()
def stat(a):
    return {"mean": round(sum(a) / len(a), 1), "max": round(max(a), 1), "n": len(a)} if a else None
print(json.dumps({"notvm_cpu_pct": stat(vm), "render_server_cpu_pct": stat(helper), "gpu_util_pct": stat(gpu)}))
