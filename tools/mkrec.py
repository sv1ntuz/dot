#!/usr/bin/env python3
"""src/recovery.bin: pictures of the recovery screen. count u32, then (w u16, h u16, at u32)
for each, then run-length data: (length u8, brightness u8)."""
import struct
from PIL import Image, ImageDraw, ImageFont
F = "/usr/share/fonts/rsms-inter-fonts/"
S = 4
def cable():
    w, h = 560, 900
    i = Image.new("L", (w * S, h * S)); d = ImageDraw.Draw(i)
    r = lambda x0, y0, x1, y1, rad, **k: d.rounded_rectangle([x0 * S, y0 * S, x1 * S, y1 * S], rad * S, **k)
    # laptop
    r(90, 20, 470, 270, 26, outline=255, width=9 * S)
    r(20, 284, 540, 312, 14, fill=255)
    r(230, 284, 330, 296, 6, fill=0)
    # arrow
    d.line([(236 * S, 420 * S), (280 * S, 376 * S), (324 * S, 420 * S)], fill=255, width=11 * S, joint="curve")
    for x, y in ((236, 420), (324, 420)):
        d.ellipse([(x - 5) * S, (y - 5) * S, (x + 5) * S, (y + 5) * S], fill=255)
    # USB-C plug and cable
    r(236, 480, 324, 560, 20, outline=255, width=9 * S)
    r(258, 500, 302, 512, 6, fill=255)
    r(216, 556, 344, 720, 26, fill=255)
    r(262, 712, 298, 770, 10, fill=255)
    r(271, 760, 289, 896, 8, fill=255)
    return i.resize((w, h), Image.LANCZOS)
def text(t, size, name="Inter-SemiBold.ttf"):
    f = ImageFont.truetype(F + name, size)
    w = int(f.getlength(t)) + 4
    i = Image.new("L", (w, size * 5 // 4)); ImageDraw.Draw(i).text((2, 0), t, 255, f)
    return i
P = [cable()] + [text(t, 46) for t in ("Запустить Dot", "Стереть всё и настроить заново", "Перезагрузить", "Выключить",
     "Точно стереть? Нажмите ещё раз", "Стираю данные…")] + [text(t, 36, "Inter-Regular.ttf") for t in
     ("Подключите телефон к компьютеру", "Громкость: выбор.  Питание: нажать")]
head, data = struct.pack("<I", len(P)), b""
base = 4 + 8 * len(P)
for i in P:
    head += struct.pack("<HHI", *i.size, base + len(data))
    b, n = i.tobytes(), 0
    while n < len(b):
        k = 1
        while k < 255 and n + k < len(b) and b[n + k] == b[n]: k += 1
        data += bytes((k, b[n])); n += k
open("src/recovery.bin", "wb").write(head + data); print(len(head + data))
