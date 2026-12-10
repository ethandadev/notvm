#!/usr/bin/env python3
"""Reboot the guest from inside and check it comes back with its disk intact, then power off.

Needs the firmware and disk (scripts/build-firmware.sh, scripts/make-uefi-disk.py).
"""
import importlib.util, os, subprocess, sys, time

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
spec = importlib.util.spec_from_file_location("guest_run", os.path.join(root, "scripts", "guest-run.py"))
guest_run = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guest_run)
os.chdir(root)

BOOT_ID = "cat /proc/sys/kernel/random/boot_id"


def vm_running():
    return subprocess.run(["pgrep", "-x", "notvm"], capture_output=True).returncode == 0


def check(ok, what):
    print(f"{'PASS' if ok else 'FAIL'}: {what}")
    if not ok:
        raise SystemExit(1)


if vm_running():
    sys.exit("a notvm VM is already running")
guest = guest_run.Guest("./scripts/run-uefi.sh")
try:
    check(guest.login(), "first boot")
    before = guest.run(f"echo kept > /root/persist; sync; {BOOT_ID}").split()[-2]
    guest.send("reboot")
    check(guest.login(), "login after guest reboot")
    after = guest.run(f"cat /root/persist; rm /root/persist; {BOOT_ID}")
    check("kept" in after, "disk contents survived the reboot")
    check(before not in after, "the machine really restarted (new boot id)")
finally:
    guest.close()
time.sleep(2)
check(not vm_running(), "power-off leaves no VMM process")
