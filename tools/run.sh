#!/usr/bin/env bash
# Build, RAM-boot and show the boot log that arrives over USB. No photos needed.
#   tools/run.sh            build + boot + wait for the shell prompt (90 s)
#   tools/run.sh --no-build
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
[[ "${1:-}" == --no-build ]] || tools/build.sh

mkdir -p logs
if ! { [[ -f logs/consoled.pid ]] && kill -0 "$(cat logs/consoled.pid)" 2>/dev/null; }; then
  nohup python3 tools/consoled.py -q >> logs/consoled.out 2>&1 &
  sleep 0.5
fi

before=$(readlink logs/latest.log 2>/dev/null || true)
tools/boot.sh

echo "== waiting for the USB console..."
for _ in $(seq 90); do
  now=$(readlink logs/latest.log 2>/dev/null || true)
  if [[ -n "$now" && "$now" != "$before" ]] && grep -q "dot> " "logs/$now" 2>/dev/null; then
    echo "== logs/$now"
    cat "logs/$now"; echo
    exit 0
  fi
  sleep 1
done
echo "== no console after 90 s (see logs/consoled.out; check the screen)" >&2
tail -5 logs/consoled.out >&2 || true
exit 1
