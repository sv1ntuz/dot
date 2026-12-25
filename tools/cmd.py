#!/usr/bin/env python3
"""Run a shell command on the phone through consoled and print its output.

    tools/cmd.py info
    tools/cmd.py "peek 0xa600000 64"
"""
import os
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOG = os.path.join(ROOT, "logs", "console.log")
FIFO = os.path.join(ROOT, "logs", "cmd.fifo")
PROMPT = b"dot> "


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    line = " ".join(sys.argv[1:])
    timeout = float(os.environ.get("DOT_TIMEOUT", "5"))
    if not os.path.exists(FIFO):
        sys.exit("consoled is not running (tools/consoled.py &)")
    start = os.path.getsize(LOG)
    with open(FIFO, "wb", buffering=0) as f:
        f.write(line.encode() + b"\r")
    end = time.time() + timeout
    out = b""
    while time.time() < end:
        with open(LOG, "rb") as f:
            f.seek(start)
            out = f.read()
        # complete once the prompt comes back after our echoed line (threads may
        # log after it, so look for it anywhere, then give them a moment)
        i = out.find(b"\n")
        if i >= 0 and out.find(PROMPT.rstrip(), i) >= 0:
            time.sleep(0.15)
            with open(LOG, "rb") as f:
                f.seek(start)
                out = f.read()
            break
        time.sleep(0.05)
    else:
        print("(timeout, partial output)", file=sys.stderr)
    text = out.decode(errors="replace").replace("\r\n", "\n")
    lines = text.split("\n")[1:]  # drop the echoed command
    lines = [l[len(PROMPT):] if l.startswith(PROMPT.decode()) else l for l in lines]
    lines = [l for l in lines if l.strip() and l.strip() != PROMPT.decode().strip()]
    print("\n".join(lines))


if __name__ == "__main__":
    main()
