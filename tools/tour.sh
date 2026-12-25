#!/usr/bin/env bash
# The whole system in the simulator -> OUT/NN.png + OUT/sheet.png
set -euo pipefail
O="${1:?usage: tour.sh OUTDIR}"; mkdir -p "$O"; rm -f "$O"/*.png
cd "$(dirname "$0")/../sim"; cargo build --release 2>&1 | grep -E '^error' -A9 && exit 1
B="swipe:540,2380,540,1500 wait:900"
# grid: settings 170, store 420, photos 660 at y 1240; dock: phone 170, safari 420, messages 660, camera 900 at y 2214
./target/release/dot-sim "$O" "shot swipe:540,2000,540,900 wait:900 full tap:170,2214 wait:64 shot wait:60 shot wait:900 \
 tap:200,850 tap:540,850 tap:850,1130 tap:540,2030 wait:100 shot $B tap:420,2214 wait:900 shot $B tap:660,2214 wait:900 shot $B tap:900,2214 wait:900 shot $B \
 tap:420,1240 wait:900 tap:850,460 tap:850,630 tap:850,970 tap:850,1150 tap:850,1320 wait:200 shot $B shot \
 swipe:900,20,900,800 wait:700 full tap:402,620 wait:900 shot wait:5600 tap:660,1240 wait:900 shot tap:200,600 wait:300 shot $B \
 tap:170,1240 wait:900 shot tap:300,380 wait:300 swipe:540,1900,540,900 wait:1500 shot $B shot tap:170,2214 wait:900 shot \
 hold:540,2380 move:560,2200 move:600,1900 move:640,1700 wait:100 shot wait:200 up wait:900 shot tap:540,1200 wait:900 $B \
 tap:900,1240 wait:900 shot $B tap:170,1510 wait:900 shot $B swipe:900,20,900,800 wait:700 shot swipe:540,1900,540,900 wait:700 key:ok wait:300 key:ok wait:300 shot"
python3 - "$O" <<'P'
from PIL import Image
import glob, sys
f = sorted(glob.glob(sys.argv[1] + '/[0-9]*.png')); w, h, n = 300, 664, 9
s = Image.new('RGB', (w * n, h * -(-len(f) // n)), (90, 0, 90))
for i, p in enumerate(f):
    s.paste(Image.open(p).resize((w - 6, h - 6), 3), (i % n * w, i // n * h))
s.save(sys.argv[1] + '/sheet.png'); print(len(f), 'screens')
P
