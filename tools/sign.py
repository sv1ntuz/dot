#!/usr/bin/env python3
"""Append Dot's Ed25519 signature: tools/sign.py IN OUT.
The secret key is ~/.config/dot/sign.key, made on first use; whoever has it can install
systems and programs. src/pubkey.bin is its public half, built into the kernel."""
import os, sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

path = os.path.expanduser("~/.config/dot/sign.key")
pub = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "src", "pubkey.bin")
if not os.path.exists(path):
    if os.path.exists(pub):
        sys.exit(f"{path} is missing: without it the phone accepts nothing")
    os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    os.write(fd, Ed25519PrivateKey.generate().private_bytes_raw())
    os.close(fd)
key = Ed25519PrivateKey.from_private_bytes(open(path, "rb").read())
if not os.path.exists(pub):
    open(pub, "wb").write(key.public_key().public_bytes_raw())
if len(sys.argv) == 3:
    data = open(sys.argv[1], "rb").read()
    open(sys.argv[2], "wb").write(data + key.sign(data))
