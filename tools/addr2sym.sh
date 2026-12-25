#!/usr/bin/env bash
# Map an offset from the crash report ("ELR - base = 0x...") to a function.
#   tools/addr2sym.sh 0x76c8
ELF="$(cd "$(dirname "$0")/.." && pwd)/target/aarch64-unknown-none-softfloat/release/dot"
for a in "$@"; do
  llvm-nm -n --demangle "$ELF" | awk -v a=$((a)) '
    { v = strtonum("0x" $1); if (v <= a) { best = $3; bv = v } else exit }
    END { printf "%#x  %s +%#x\n", a, best, a - bv }'
done
