#!/usr/bin/env bash
# Live update: new apps, home screen and display server on the running phone. The kernel
# and USB keep running, files and settings stay. Kernel changes: tools/reload.sh.
#   tools/live.sh [--no-build]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
[[ "${1:-}" == --no-build ]] || tools/build.sh --user
ls /dev/ttyACM* >/dev/null 2>&1 || { echo "phone not connected (no ttyACM)" >&2; exit 1; }
mark=$(stat -c %s logs/console.log); t0=$(date +%s%N)
python3 - out/user.bin logs/cmd.fifo <<'PY'
import sys, zlib
img = open(sys.argv[1], 'rb').read()
with open(sys.argv[2], 'wb', buffering=0) as f:
    f.write(f"update {len(img)} {zlib.crc32(img):08x}\r".encode())
    for i in range(0, len(img), 16384):
        f.write(img[i:i + 16384])
PY
for _ in $(seq 100); do
  new=$(tail -c +"$mark" logs/console.log | tr -d '\r')
  if grep -a -q 'display server up' <<<"$new"; then
    echo "== live in $(( ($(date +%s%N) - t0) / 1000000 )) ms"; grep -a -E 'proc\]|!!!' <<<"$new" || true; exit 0
  fi
  if grep -a -q 'kexec\] .*\(aborted\|bad\)' <<<"$new"; then break; fi
  sleep 0.1
done
tail -c +"$mark" logs/console.log | tr -d '\r' | tail -20; echo "== update failed" >&2; exit 1
