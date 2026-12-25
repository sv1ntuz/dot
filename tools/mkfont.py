#!/usr/bin/env python3
"""Render the console font into src/font.bin (8-bit alpha, W x H per glyph).

Glyph order: ASCII 0x20..0x7E (95), then Cyrillic U+0400..U+045F (96).
src/fb.rs maps code points to this order; keep both in sync.
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

W, H, SIZE = 16, 32, 26
FONT = "/usr/share/fonts/jetbrains-mono-nl-fonts/JetBrainsMonoNL-Medium.ttf"

chars = [chr(c) for c in range(0x20, 0x7F)] + [chr(c) for c in range(0x400, 0x460)]
font = ImageFont.truetype(sys.argv[1] if len(sys.argv) > 1 else FONT, SIZE)
ascent, descent = font.getmetrics()
top = (H - (ascent + descent)) // 2

out = bytearray()
for ch in chars:
    img = Image.new("L", (W, H), 0)
    d = ImageDraw.Draw(img)
    adv = font.getlength(ch)
    d.text(((W - adv) / 2, top), ch, font=font, fill=255)
    out += img.tobytes()

dst = Path(__file__).resolve().parent.parent / "src" / "font.bin"
dst.write_bytes(out)
print(f"{dst}: {len(chars)} glyphs {W}x{H}, {len(out)} bytes")
