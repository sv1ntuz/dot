#!/usr/bin/env bash
# RAM-boot an image on the Nothing Phone (3a).
#
# SAFETY: only ever runs `fastboot boot` (image lives in RAM, gone after a reboot).
# Never flashes, erases or switches slots.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMG="${1:-$ROOT/out/dot.img}"
SERIAL="${DOT_SERIAL:-00148154C000621}"
[[ -f "$IMG" ]] || { echo "no image: $IMG" >&2; exit 1; }

if [[ "$(adb get-state 2>/dev/null)" == device ]]; then
  model=$(adb shell getprop ro.product.device | tr -d '\r')
  [[ "$model" == Asteroids ]] || { echo "adb device is '$model', not Asteroids - abort" >&2; exit 1; }
  echo "== Android -> bootloader"
  adb reboot bootloader
elif adb devices | grep -q unauthorized; then
  echo "== adb unauthorized: hold Vol-Down + Power to enter fastboot (or allow USB debugging)"
fi

echo "== waiting for fastboot (up to 120 s)..."
for _ in $(seq 120); do
  fastboot devices | grep -q fastboot && break
  sleep 1
done
fastboot devices | grep -q fastboot || { echo "no fastboot device" >&2; exit 1; }

# ABL reports product "pineapple", so identify the phone by serial.
serial=$(fastboot getvar serialno 2>&1 | awk '/serialno:/{print $2}')
[[ "$serial" == "$SERIAL" ]] || { echo "unexpected device '$serial' (want $SERIAL) - abort" >&2; exit 1; }

echo "== fastboot boot $(basename "$IMG") (RAM only)"
fastboot boot "$IMG"
