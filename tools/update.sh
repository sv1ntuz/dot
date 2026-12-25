#!/usr/bin/env bash
# Permanent update over USB: the new system is stored on the phone and stays after power
# off. The flashed image starts it; if it does not come up, the flashed one remains.
#   tools/update.sh [--no-build]
exec env DOT_LOAD=install DOT_FILE=out/dot.signed "$(dirname "$0")/reload.sh" "$@"
