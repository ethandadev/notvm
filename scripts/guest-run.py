#!/usr/bin/env python3
"""Boot the guest, log in as root, run shell commands, print their output and power off.

    scripts/guest-run.py [--direct] "dmesg -l warn" "lscpu"

Boots through UEFI (scripts/run-uefi.sh) unless --direct (scripts/run-arch.sh) is given. One VM at a time.
"""
import os, pty, re, select, signal, subprocess, sys, time

ESCAPES = re.compile(rb"\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1bP[^\x1b]*\x1b\\|\x1b\[[0-9;?!=]*[a-zA-Z]|\x1b[\\78]|\r")


class Guest:
    def __init__(self, script):
        self.buf, self.pos = b"", 0
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execv(script, [script])  # the run script execs notvm, so self.pid is the VMM itself

    def wait(self, pattern, timeout):
        """Wait for `pattern` after the previous match, so old boot messages never satisfy it."""
        end = time.time() + timeout
        while time.time() < end:
            m = re.compile(pattern).search(self.buf, self.pos)
            if m:
                self.pos = m.end()
                return m
            if select.select([self.fd], [], [], 0.2)[0]:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    return None
                if not data:
                    return None
                self.buf += data
        return None

    def send(self, line):
        data = line.encode() + b"\r"
        while data:  # a long command may not fit the terminal's buffer in one write
            data = data[os.write(self.fd, data) :]

    def login(self):
        if not self.wait(rb"login: ", 90):
            return False
        time.sleep(1)
        self.send("root")
        if not self.wait(rb"Password: ", 20):
            return False
        time.sleep(1)  # login flushes pending input when it starts reading the password
        self.send("root")
        return bool(self.wait(rb"\]# ", 30))

    def run(self, command, timeout=60):
        # The shell computes the end marker, so the echoed command line cannot match it.
        self.send("stty -echo; export SYSTEMD_PAGER= PAGER=cat; echo __BEGIN$((40+2))__")
        self.wait(rb"__BEGIN42__[^\n]*\n", 20)  # the line may end in CR and terminal escapes
        start = self.pos
        self.send(f"{command}; echo __END$((40+2))__")
        m = self.wait(rb"__END42__", timeout)
        if not m:
            return None
        return ESCAPES.sub(b"", self.buf[start : m.start()]).decode(errors="replace")

    def close(self):
        """Power the guest off cleanly; kill the VMM only if that does not finish."""
        try:
            self.send("poweroff")
        except OSError:
            pass
        for _ in range(100):
            if os.waitpid(self.pid, os.WNOHANG)[0] == self.pid:
                return
            self.wait(rb"\0never", 0.2)
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)


def main():
    os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    args = sys.argv[1:]
    script = "./scripts/run-uefi.sh"
    if args[:1] == ["--direct"]:
        script, args = "./scripts/run-arch.sh", args[1:]
    if not args:
        sys.exit(__doc__)
    if subprocess.run(["pgrep", "-x", "notvm"], capture_output=True).returncode == 0:
        sys.exit("a notvm VM is already running")
    guest = Guest(script)
    status = 0
    try:
        if not guest.login():
            print(guest.buf[-2000:].decode(errors="replace"))
            sys.exit("could not log in to the guest")
        for command in args:
            out = guest.run(command)
            print(f"$ {command}")
            if out is None:
                status = 1
                print("(timed out)")
                break
            print(out.rstrip())
    finally:
        guest.close()
    sys.exit(status)


if __name__ == "__main__":
    main()
