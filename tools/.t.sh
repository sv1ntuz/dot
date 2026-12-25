#!/usr/bin/env bash
# Scrolls Settings on the phone and drags the glass tab, then prints the frame times.
cd "$(dirname "$0")/.."; c(){ DOT_TIMEOUT=0.4 python3 tools/cmd.py "$1" >/dev/null; }
c "swipe 540 2000 540 700 120"; sleep 0.8; c "open 11"; sleep 6
m=$(stat -Lc %s logs/latest.log)
for _ in 1 2 3; do c "swipe 540 1800 540 700 300"; sleep 0.8; c "swipe 540 700 540 1800 300"; sleep 0.8; done
c "swipe 200 2240 900 2240 500"; sleep 1; c "swipe 900 2240 200 2240 500"; sleep 1
DOT_TIMEOUT=1 python3 tools/cmd.py ps | grep -E 'settings|backb|touch'; sleep 5
tail -c +"$m" logs/latest.log | tr -d '\r' | grep -a 'frames,\|scrolling\\|title\|!!!\|panic'
