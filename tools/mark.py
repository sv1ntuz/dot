#!/usr/bin/env python3
"""Mark a kernel image "clean": when it first starts, Dot erases all data. tools/mark.py FILE KERNEL_OFFSET"""
import struct, sys, time
at = int(sys.argv[2])
b = bytearray(open(sys.argv[1], "rb").read())
assert b[at + 56:at + 60] == b"ARM\x64", "no kernel there"
struct.pack_into("<Q", b, at + 40, int(time.time()))
open(sys.argv[1], "wb").write(b)
