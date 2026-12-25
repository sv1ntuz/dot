#!/usr/bin/env bash
# Build out/dot.img (Android boot image v4 whose "kernel" is our raw arm64 Image).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

TARGET=aarch64-unknown-none-softfloat
export RUSTFLAGS="--sysroot=$ROOT/toolchain/sysroot \
 -C linker=ld.lld -C relocation-model=pic -C target-feature=+strict-align \
 -C link-arg=-T$ROOT/link.ld -C link-arg=-pie -C link-arg=--no-dynamic-linker \
 -C link-arg=-znotext -C link-arg=--pack-dyn-relocs=none -C link-arg=--build-id=none"
KFLAGS="$RUSTFLAGS"
mkdir -p out

# user processes first: the kernel carries them (src/proc.rs)
RUSTFLAGS="--sysroot=$ROOT/toolchain/sysroot -C linker=ld.lld -C relocation-model=static \
 -C target-feature=+strict-align -C link-arg=-T$ROOT/user/user.ld -C link-arg=--build-id=none" \
  cargo build --release --target $TARGET --manifest-path user/Cargo.toml
U=user/target/$TARGET/release/dotuser
llvm-objcopy -O binary -j .text -j .rodata "$U" out/user.text
llvm-objcopy -O binary -j .data "$U" out/user.data
python3 - "$(llvm-nm "$U" | awk '$3=="_end"{print $1}')" "$(llvm-nm "$U" | awk '$3=="_start"{print $1}')" <<'EOF'
import struct, sys
end, entry = (int(a, 16) for a in sys.argv[1:])
t, d = open('out/user.text', 'rb').read(), open('out/user.data', 'rb').read()
t += bytes(-len(t) % 64)
h = struct.pack('<IIIIQ', 0x55424f44, len(t), len(d), end - 0x4001000000, entry)
f = open('src/ui/fonts.bin', 'rb').read()
h = h.ljust(24, b'\0') + struct.pack('<II', t.index(f), len(f))  # programs share the fonts
open('out/user.bin', 'wb').write(h.ljust(64, b'\0') + t + d)
print(f'user: code {len(t)}, data {len(d)}, private {end - 0x4001000000}')
EOF
[[ "${1:-}" == --user ]] && exit 0

export RUSTFLAGS="$KFLAGS"
cargo build --release --target $TARGET

ELF=target/$TARGET/release/dot
mkdir -p out
llvm-objcopy -O binary "$ELF" out/dot.bin

# image_size (header offset 16) = everything up to _end: file + bss + stack
END=$(llvm-nm "$ELF" | awk '$3=="_end"{print $1}')
python3 - "$END" out/dot.bin <<'EOF'
import struct, sys
end = int(sys.argv[1], 16); path = sys.argv[2]
b = bytearray(open(path, 'rb').read())
assert b[56:60] == b'ARM\x64', 'no arm64 header'
struct.pack_into('<Q', b, 16, end)
# build number (reserved header field): an installed update must be newer than the flashed image
struct.pack_into('<Q', b, 32, int(__import__('time').time()))
open(path, 'wb').write(b)
print(f'image: {len(b)} bytes in file, image_size {end:#x}')
EOF

python3 tools/sign.py out/dot.bin out/dot.signed
mkbootimg --header_version 4 --kernel out/dot.bin --os_version 16.0.0 \
  --os_patch_level 2025-09 --cmdline "" -o out/dot.img
echo "built out/dot.img ($(stat -c %s out/dot.img) bytes)"
