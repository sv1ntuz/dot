#!/usr/bin/env bash
# Put Dot into the boot partition of slot a, so that the phone starts it by itself.
# Waits for the phone in fastboot (hold Vol- and Power). Back to Android's kernel:
#   fastboot flash boot_a ~/Projects/dot-backup/boot_a.img
set -euo pipefail
cd "$(dirname "$0")/.."
BACKUP="$HOME/Projects/dot-backup/boot_a.img"
[[ -s $BACKUP ]] || { echo "no backup of boot_a: not flashing" >&2; exit 1; }
for _ in $(seq 900); do [[ -n "$(fastboot devices)" ]] && break; sleep 1; done
[[ -n "$(fastboot devices)" ]] || { echo "no phone in fastboot after 15 min" >&2; exit 1; }
slot=$(fastboot getvar current-slot 2>&1 | sed -n 's/^current-slot: *//p')
product=$(fastboot getvar product 2>&1 | sed -n 's/^product: *//p')
echo "product $product, slot $slot"
[[ $slot == a ]] || { echo "active slot is not a (backup and plan are for a): stopping" >&2; exit 1; }
[[ -s out/flash.img ]] || cp out/dot.img out/flash.img
# marked: the phone starts empty, with the first-start assistant. KEEP=1 leaves the data.
[[ -n "${KEEP:-}" ]] || python3 tools/mark.py out/flash.img 4096
mark=$(readlink logs/latest.log || true)
fastboot flash boot_a out/flash.img
fastboot reboot
echo "== flashed; waiting for Dot on USB"
for _ in $(seq 60); do
  now=$(readlink logs/latest.log || true)
  [[ $now != "$mark" ]] && grep -aq "dot> " "logs/$now" 2>/dev/null && { echo "== Dot started by itself"; grep -a 'boot\]\|storage\|usb\|!!!' "logs/$now" | head -20; exit 0; }
  sleep 1
done
echo "== no USB console in 60 s; look at the phone's screen"
