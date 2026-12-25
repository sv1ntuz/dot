#!/usr/bin/env python3
"""Save partitions of the phone to the PC over the USB console.

    tools/backup.py DIR boot_a boot_b ...
"""
import os, subprocess, sys, time, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOG = os.path.join(ROOT, "logs", "console.log")


def save(name, out):
    start = os.path.getsize(LOG)
    subprocess.run([sys.executable, os.path.join(ROOT, "tools", "cmd.py"), f"disk dump {name}"],
                   capture_output=True, env={**os.environ, "DOT_TIMEOUT": "0.5"})
    pos, rest, blocks, total, t = start, b"", {}, None, time.time()
    while True:
        with open(LOG, "rb") as f:
            f.seek(pos)
            new = f.read()
        pos += len(new)
        if new:
            t = time.time()
        elif time.time() - t > 30:
            sys.exit(f"{name}: the phone went quiet")
        *lines, rest = (rest + new).split(b"\n")
        for l in lines:
            l = l.rstrip(b"\r")
            if l.startswith(b"DUMP "):
                total = int(l.split()[1])
            elif l.startswith(b"D ") and len(l) == 11 + 8192:
                blocks[int(l[2:10], 16)] = bytes.fromhex(l[11:].decode())
            elif l.startswith(b"ENDDUMP "):
                sent, crc = int(l.split()[1]), int(l.split()[2], 16)
                image = b"".join(blocks.get(i, bytes(4096)) for i in range(total))
                if len(blocks) != sent or zlib.crc32(image) != crc:
                    sys.exit(f"{name}: damaged in transfer ({len(blocks)}/{sent} blocks)")
                open(out, "wb").write(image)
                print(f"{name}: {len(image)} bytes, crc {crc:08x} ok, starts {image[:8]!r}", flush=True)
                return
            elif b"!!! [dump]" in l:
                sys.exit(l.decode(errors="replace"))
        time.sleep(0.05)


os.makedirs(sys.argv[1], exist_ok=True)
for n in sys.argv[2:]:
    save(n, os.path.join(sys.argv[1], n + ".img"))
