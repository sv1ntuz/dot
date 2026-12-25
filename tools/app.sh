#!/usr/bin/env bash
# Build a program for Dot, sign it and install it over USB.
#   tools/app.sh apps/counter [--build-only]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; APP="$(cd "$1" && pwd)"; cd "$ROOT"
T=aarch64-unknown-none-softfloat; N=$(basename "$APP")
export RUSTFLAGS="--sysroot=$ROOT/toolchain/sysroot -C linker=ld.lld -C relocation-model=static \
 -C target-feature=+strict-align -C link-arg=-T$ROOT/user/user.ld -C link-arg=--build-id=none"
cargo build --release --target $T --manifest-path "$APP/Cargo.toml"
E=("$APP"/target/$T/release/*.d); E="${E[0]%.d}"; O="$ROOT/out/$N"
llvm-objcopy -O binary -j .text -j .rodata "$E" "$O.text"
llvm-objcopy -O binary -j .data "$E" "$O.data" 2>/dev/null || : > "$O.data"
python3 - "$APP/Cargo.toml" "$O" "$(llvm-nm "$E" | awk '$3=="_end"{print $1}')" "$(llvm-nm "$E" | awk '$3=="_start"{print $1}')" <<'PY'
import struct, sys, tomllib
m = tomllib.load(open(sys.argv[1], 'rb'))['package']['metadata']['dot']
o, end, entry = sys.argv[2], int(sys.argv[3], 16), int(sys.argv[4], 16)
bits = {'haptic': 1, 'notify': 2, 'background': 4, 'log': 8, 'info': 16}
name = m['name'].encode()
assert 0 < len(name) < 24, 'name: at most 23 bytes (11 Cyrillic letters)'
t, d = open(o + '.text', 'rb').read(), open(o + '.data', 'rb').read()
t += bytes(-len(t) % 64)
h = struct.pack('<4sIII24s', b'DAPP', 1, sum(bits[r] for r in m['rights']), int(m['color'], 16), name).ljust(64, b'\0')
u = struct.pack('<IIIIQ', 0x55424f44, len(t), len(d), end - 0x4001000000, entry).ljust(64, b'\0')
open(o + '.raw', 'wb').write(h + u + t + d)
PY
python3 tools/sign.py "$O.raw" "$O.dapp"
echo "built out/$N.dapp ($(stat -c %s "$O.dapp") bytes)"
[[ "${2:-}" == --build-only ]] && exit 0
mark=$(stat -c %s logs/console.log)
python3 - "$O.dapp" <<'PY'
import sys, zlib
b = open(sys.argv[1], 'rb').read()
with open('logs/cmd.fifo', 'wb', buffering=0) as f:
    f.write(f"package {len(b)} {zlib.crc32(b):08x}\r".encode() + b)
PY
for _ in $(seq 30); do
  tail -c +"$mark" logs/console.log | tr -d '\r' | grep -a 'package\] ' && exit 0
  sleep 0.3
done
echo "no answer from the phone" >&2; exit 1
