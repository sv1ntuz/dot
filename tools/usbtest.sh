#!/usr/bin/env bash
# RAM only: start IMG over fastboot, then reset the USB PHY and see whether Dot brings it back.
set -uo pipefail
cd "$(dirname "$0")/.."; IMG="${1:-out/dot.img}"
for _ in $(seq 1800); do [[ -n "$(fastboot devices)" ]] && break; sleep 1; done
[[ -n "$(fastboot devices)" ]] || { echo "no phone in fastboot after 30 min"; exit 1; }
old=$(readlink logs/latest.log)
fastboot boot "$IMG" || exit 1
up() { for _ in $(seq 40); do [[ "$(readlink logs/latest.log)" != "$old" ]] && grep -aq 'dot> ' logs/latest.log && return 0; sleep 1; done; return 1; }
up || { echo "Dot did not appear on USB after fastboot boot"; exit 1; }
sleep 8; echo "== started; PHY as fastboot left it:"; tr -d '\r' < logs/latest.log | grep -a 'usb-phy'
DOT_TIMEOUT=4 python3 tools/cmd.py "usb restart"; sleep 12
echo "== after our own PHY start:"; ls -l /dev/ttyACM*
DOT_TIMEOUT=5 python3 tools/cmd.py "usb"; DOT_TIMEOUT=5 python3 tools/cmd.py "disk"
journalctl -k --since "-1 min" --no-pager | grep -i 'usb ' | tail -8
tail -c 3000 logs/console.log | tr -d '\r' | grep -a 'usb-phy\|!!!' | tail
