#!/usr/bin/env bash
# Hot reload: build and start the new kernel on the running phone over USB.
# No fastboot, no buttons. Needs a running Dot with `load` (v0.2+) and consoled.
#   tools/reload.sh [--no-build]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
[[ "${1:-}" == --no-build ]] || tools/build.sh >/dev/null
[[ -p logs/cmd.fifo ]] && kill -0 "$(cat logs/consoled.pid 2>/dev/null)" 2>/dev/null \
  || { echo "consoled not running: start tools/run.sh once" >&2; exit 1; }
ls /dev/ttyACM* >/dev/null 2>&1 || { echo "phone not connected (no ttyACM)" >&2; exit 1; }
before=$(readlink logs/latest.log || true)
mark=$(stat -c %s logs/console.log)
python3 - "${DOT_FILE:-out/dot.bin}" logs/cmd.fifo <<'PY'
import sys, zlib
img = open(sys.argv[1], 'rb').read()
crc = zlib.crc32(img) & 0xffffffff
with open(sys.argv[2], 'wb', buffering=0) as f:
    f.write(f"{__import__('os').environ.get('DOT_LOAD', 'load')} {len(img)} {crc:08x}\r".encode())
    for i in range(0, len(img), 16384):
        f.write(img[i:i + 16384])
print(f"== sent {len(img)} bytes, crc {crc:08x}")
PY
for _ in $(seq 60); do
  tail -c +"$mark" logs/console.log | grep -a -q "kexec\] \(CRC ok\|.*aborted\|bad\|.*fastboot\)" && break
  sleep 0.5
done
tail -c +"$mark" logs/console.log | tr -d '\r' | grep -a "kexec" || true
tail -c +"$mark" logs/console.log | grep -a -q "CRC ok" || { echo "== reload failed" >&2; exit 1; }
echo "== waiting for the new kernel..."
for _ in $(seq 60); do
  now=$(readlink logs/latest.log || true)
  if [[ "$now" != "$before" ]] && grep -a -q "dot> " "logs/$now" 2>/dev/null; then
    echo "== logs/$now"; tr -d '\r' < "logs/$now" | head -60; exit 0
  fi
  sleep 0.5
done
echo "== new kernel did not come up on USB within 30 s" >&2
exit 1
