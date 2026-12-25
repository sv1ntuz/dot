#!/usr/bin/env bash
# Unattended bring-up: try build variants one after another until the USB console
# answers. A failed boot reboots itself (watchdog) into Android, boot.sh sends it
# back to fastboot via adb, the next variant goes. Needs: phone in Android, adb
# authorized, cable in. Only ever `fastboot boot` (RAM).
#   tools/auto.sh                 variants "1 2" of DOT_USB_PWR
#   tools/auto.sh 2 1             custom order
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
variants=("${@:-1}")
[[ $# -gt 0 ]] || variants=(1 2)
mkdir -p logs
report="logs/auto-$(date +%Y%m%d-%H%M%S).txt"

wait_android() {
  echo "== waiting for the phone to come back (Android/fastboot, up to 240 s)..."
  for _ in $(seq 240); do
    [[ "$(adb get-state 2>/dev/null)" == device ]] && return 0
    fastboot devices | grep -q fastboot && return 0
    sleep 1
  done
  return 1
}

for v in "${variants[@]}"; do
  echo "######## DOT_USB_PWR=$v" | tee -a "$report"
  DOT_AUTORESET=1 DOT_USB_PWR=$v tools/build.sh >/dev/null || { echo "build failed" | tee -a "$report"; exit 2; }
  if tools/run.sh --no-build; then
    echo "variant $v: USB console UP ($(readlink logs/latest.log))" | tee -a "$report"
    exit 0
  fi
  echo "variant $v: no USB console" | tee -a "$report"
  wait_android || { echo "phone did not come back - stop" | tee -a "$report"; exit 1; }
done
echo "no variant brought USB up" | tee -a "$report"
exit 1
