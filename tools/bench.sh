#!/usr/bin/env bash
# Opens and closes apps on the phone with real taps, then prints the frame times.
cd "$(dirname "$0")/.."; c(){ DOT_TIMEOUT=0.4 python3 tools/cmd.py "$1" >/dev/null; }
m=$(stat -Lc %s logs/latest.log); c "swipe 540 2000 540 700 120"; sleep 0.8
for x in "170 2214" "420 1240" "170 1240" "660 2214"; do c "tap $x"; sleep 0.9; c "swipe 540 2380 540 1500 120"; sleep 0.9; done
c "swipe 900 20 900 800 150"; sleep 0.8; c "swipe 540 1900 540 900 150"; sleep 5
tail -c +"$m" logs/latest.log | tr -d '\r' | grep -a 'frames,\|!!!\|MHz\|cpu'
