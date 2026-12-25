#!/usr/bin/env python3
"""Screenshot of the phone over the USB console -> logs/shot-*.png (540x1196, 24-bit).

    tools/shot.py                                      take one now
    tools/shot.py "tap 170 1300" "swipe 540 2380 540 1500"   run shell commands first
"""
import os, subprocess, sys, time
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOG = os.path.join(ROOT, "logs", "console.log")


def cmd(line):
    subprocess.run([sys.executable, os.path.join(ROOT, "tools", "cmd.py"), line], capture_output=True)


def main():
    for c in sys.argv[1:]:
        cmd(c)
        time.sleep(0.7)
    start = os.path.getsize(LOG)
    cmd("shot")
    end = time.time() + 25
    while time.time() < end:
        with open(LOG, "rb") as f:
            f.seek(start)
            out = f.read()
        if b"\nENDSHOT" in out:
            break
        time.sleep(0.1)
    else:
        sys.exit("no complete screenshot in 25 s")
    out = out[out.rindex(b"\nSHOT "):]
    w, h = map(int, out.split(b"\n")[1].split()[1:3])
    rows = [bytes.fromhex(l[2:].strip().decode()) for l in out.split(b"\n") if l.startswith(b"R ")]
    if len(rows) != h or any(len(r) != w * 3 for r in rows):
        sys.exit(f"bad shot: {len(rows)} rows of {h}")
    path = os.path.join(ROOT, "logs", time.strftime("shot-%Y%m%d-%H%M%S.png"))
    Image.frombytes("RGB", (w, h), b"".join(rows)).save(path)
    print(path)


main()
