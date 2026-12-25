#!/usr/bin/env bash
# Like "Restore" in Finder: install the built system over USB and erase everything on the phone.
# Works in recovery too (hold Vol+ while the phone starts).
set -euo pipefail
cd "$(dirname "$0")/.."
cp out/dot.bin out/clean.bin
python3 tools/mark.py out/clean.bin 0
python3 tools/sign.py out/clean.bin out/clean.signed
exec env DOT_LOAD=install DOT_FILE=out/clean.signed tools/reload.sh --no-build
