#!/usr/bin/env python3
"""Measure the guest's network through notvm's NAT: download, upload and round trips, against a server on this Mac.

    scripts/bench/net.py <disk image> [--rounds 3] [--notvm target/release/notvm]

The disk is one that scripts/bench/run.py takes: its Linux must configure its network by itself and have curl and
python3. A throwaway copy is booted.
"""
import argparse, hashlib, http.server, importlib.util, os, re, shutil, socket, socketserver, statistics
import subprocess, sys, tempfile, threading

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.dont_write_bytecode = True


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


guest_run = module("guest_run", os.path.join(ROOT, "scripts", "guest-run.py"))
bench = module("bench_run", os.path.join(HERE, "run.py"))

SIZE = 512 << 20
BLOCK = os.urandom(1 << 20)

# Run in the guest: one byte to the Mac and back, again and again, for three seconds.
TRIPS = """import socket, sys, time
s = socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=10)
s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
n, start = 0, time.time()
try:
    while time.time() - start < 3:
        s.sendall(b"x")
        s.recv(1)
        n += 1
    print("trips", n / (time.time() - start))
except TimeoutError:
    print("stalled after", n)
"""

uploads = []


class Web(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        body = TRIPS.encode() if self.path == "/trips.py" else None
        self.send_response(200)
        self.send_header("Content-Length", str(len(body) if body else SIZE))
        self.end_headers()
        if body:
            self.wfile.write(body)
        else:
            for _ in range(SIZE // len(BLOCK)):
                self.wfile.write(BLOCK)

    def do_PUT(self):
        left, digest, block = int(self.headers["Content-Length"]), hashlib.sha256(), memoryview(bytearray(1 << 20))
        while left:
            count = self.rfile.readinto(block[: min(left, len(block))])
            if not count:
                break
            digest.update(block[:count])
            left -= count
        uploads.append(digest.hexdigest())
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        while data := self.request.recv(1):
            self.request.sendall(data)


def serve(handler, server):
    server = server(("127.0.0.1", 0), handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("disk")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--notvm", default=os.path.join(ROOT, "target", "release", "notvm"))
    options = parser.parse_args()
    if subprocess.run(["pgrep", "-x", "notvm"], capture_output=True).returncode == 0:
        sys.exit("notvm is already running; stop it first so that it does not skew the numbers")

    web = serve(Web, http.server.ThreadingHTTPServer)
    echo = serve(Echo, socketserver.ThreadingTCPServer)
    digest = hashlib.sha256()
    for _ in range(SIZE // len(BLOCK)):
        digest.update(BLOCK)
    sent = digest.hexdigest()

    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(options.disk))) as work:
        kernel, initrd = bench.kernel_files(options.disk, work)
        copy, notvm = os.path.join(work, "disk.img"), os.path.join(work, "notvm")
        subprocess.run(["cp", "-c", options.disk, copy], check=True)
        shutil.copy(options.notvm, notvm)
        subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements",
                        os.path.join(ROOT, "entitlements.plist"), notvm], check=True, capture_output=True)
        script = os.path.join(work, "run.sh")
        with open(script, "w") as f:
            f.write(f"#!/bin/sh\nexec '{notvm}' --kernel '{kernel}' --initrd '{initrd}' "
                    f"--cmdline 'console=ttyAMA0 root=/dev/nvme0n1p2 rw' --disk '{copy}' "
                    f"--cpus {bench.CPUS} --mem {bench.MEMORY} --no-usb --no-audio\n")
        os.chmod(script, 0o755)

        results = {"Download": [], "Upload": [], "Round trips": []}
        stalls = 0
        guest = guest_run.Guest(script)
        try:
            if not guest.login():
                sys.exit("cannot log in:\n" + guest.buf[-2000:].decode(errors="replace"))

            def measure(command, pattern):
                output = guest.run(command, timeout=180) or ""
                found = re.search(pattern, output)
                if not found:
                    sys.exit(f"no result from {command}: {output.strip()[-300:]}")
                return found.group(1)

            gateway = "10.0.2.2"
            measure(f"for i in $(seq 30); do curl -so /tmp/trips.py http://{gateway}:{web}/trips.py && break; "
                    "sleep 1; done; test -s /tmp/trips.py && echo ready", r"(ready)")
            for round_ in range(options.rounds):
                print(f"round {round_ + 1}", file=sys.stderr)
                speed = measure(f"curl -s -o /tmp/file -w 'speed %{{speed_download}}\\n' http://{gateway}:{web}/file",
                                r"speed (\d+)")
                results["Download"].append(int(speed) / 1e6)
                if measure("sha256sum /tmp/file", r"([0-9a-f]{64})") != sent:
                    sys.exit("the download arrived damaged")
                # Without "Expect:", curl waits a second for a go-ahead this server does not send, and counts it.
                speed = measure(f"curl -s -H Expect: -T /tmp/file -w 'speed %{{speed_upload}}\\n' http://{gateway}:{web}/up",
                                r"speed (\d+)")
                results["Upload"].append(int(speed) / 1e6)
                if not uploads or uploads[-1] != sent:
                    sys.exit("the upload arrived damaged")
                # Right after the large transfers, where a lost packet has shown itself.
                trips = measure(f"python3 /tmp/trips.py {gateway} {echo}", r"(trips [\d.]+|stalled after \d+)")
                if trips.startswith("trips"):
                    results["Round trips"].append(float(trips.split()[1]))
                else:
                    stalls += 1
        finally:
            guest.close()

        print(f"\n{bench.CPUS} cores, {bench.MEMORY} MiB, median of {options.rounds}\n")
        print("| Test | notvm | lowest to highest |\n|---|---|---|")
        for name, values in results.items():
            unit = "per second" if name == "Round trips" else "MB/s"
            if values:
                print(f"| {name} | {statistics.median(values):,.0f} {unit} | {min(values):,.0f} to {max(values):,.0f} |")
        print(f"| Connections that stopped answering | {stalls} of {options.rounds} | |")


if __name__ == "__main__":
    main()
