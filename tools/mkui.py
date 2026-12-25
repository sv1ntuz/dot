#!/usr/bin/env python3
"""UI assets: src/ui/fonts.bin (Inter, 8-bit coverage) and src/ui/icons.bin (RGBA).

fonts.bin: u32 count, then per font: u16 line, u16 ascent, u32 glyphs, u32 table offset.
Glyph (20 bytes, sorted by code): u32 code, u16 advance, i16 ox, i16 oy, u16 w, u16 h,
u16 pad, u32 data offset. src/ui/gfx.rs reads the same layout; font order = gfx::Font.
Font: Inter, SIL OFL 1.1.
"""
import colorsys, math, struct
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont, ImageFilter, ImageChops

UI = Path(__file__).resolve().parent.parent / "src" / "ui"
F = "/usr/share/fonts/rsms-inter-fonts/"
TEXT = [chr(c) for c in range(0x20, 0x7F)] + [chr(c) for c in range(0x400, 0x460)] + list("°·•…№«»—–×÷−±←→↑↓√")
NUM = list("0123456789:.,-−+×÷=% eE()")
FONTS = [
    ("Inter-Medium.ttf", 36, TEXT),            # Small
    ("Inter-Regular.ttf", 51, TEXT),           # Body
    ("Inter-SemiBold.ttf", 51, TEXT),          # Bold
    ("InterDisplay-SemiBold.ttf", 78, TEXT),   # Title
    ("InterDisplay-Regular.ttf", 150, NUM),      # Num
    ("InterDisplay-SemiBold.ttf", 300, list("0123456789:-")),  # Clock
    ("InterDisplay-Bold.ttf", 102, TEXT),       # Large (iOS large title, 34 pt)
]


def fonts():
    head, tables, data = [], [], bytearray()
    tab_off = 4 + 12 * len(FONTS)
    for name, size, chars in FONTS:
        f = ImageFont.truetype(F + name, size)
        asc, desc = f.getmetrics()
        chars = sorted(set(chars))
        digit = max(round(f.getlength(d)) for d in "0123456789")
        t = bytearray()
        for ch in chars:
            adv = round(f.getlength(ch))
            x0, y0, x1, y1 = f.getbbox(ch, anchor="ls")
            shift = 0
            if ch.isdigit():  # tabular figures: clocks must not jitter
                shift = (digit - adv) // 2
                adv = digit
            w, h = max(0, x1 - x0), max(0, y1 - y0)
            off = len(data)
            if w and h:
                im = Image.new("L", (w, h), 0)
                ImageDraw.Draw(im).text((-x0, -y0), ch, font=f, fill=255, anchor="ls")
                data += im.tobytes()
            t += struct.pack("<IHhhHHHI", ord(ch), adv, x0 + shift, y0, w, h, 0, off)
        head.append((asc + desc, asc, len(chars), tab_off))
        tab_off += len(t)
        tables.append(t)
    out = struct.pack("<I", len(FONTS))
    for h in head:
        out += struct.pack("<HHII", *h)
    for t in tables:
        out += t
    base = len(out)
    out = bytearray(out)
    pos = 4 + 12 * len(FONTS)  # make the data offsets absolute
    for (_, _, n, _) in head:
        for i in range(n):
            o = struct.unpack_from("<I", out, pos + 16)[0]
            struct.pack_into("<I", out, pos + 16, o + base)
            pos += 20
    (UI / "fonts.bin").write_bytes(out + data)
    print("fonts.bin", len(out) + len(data))


N, S = 176, 4      # icon size, supersampling
B = N * S


def grad(c0, c1):
    im = Image.new("RGB", (1, B))
    for y in range(B):
        t = y / (B - 1)
        im.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(c0, c1)))
    return im.resize((B, B))


def hexc(s):
    return tuple(int(s[i:i + 2], 16) for i in (0, 2, 4))


def icon(c0, c1, paint):
    base = grad(hexc(c0), hexc(c1)).convert("RGBA")
    # soft light from above
    hl = Image.new("L", (B, B), 0)
    ImageDraw.Draw(hl).ellipse((-B * .2, -B * .75, B * 1.2, B * .5), fill=46)
    base.alpha_composite(Image.merge("RGBA", [Image.new("L", (B, B), 255)] * 3 + [hl.filter(ImageFilter.GaussianBlur(B / 14))]))
    fg = Image.new("RGBA", (B, B), (0, 0, 0, 0))
    paint(ImageDraw.Draw(fg), fg)
    sh = Image.new("RGBA", (B, B), (0, 0, 0, 0))
    sh.putalpha(fg.getchannel("A").filter(ImageFilter.GaussianBlur(B / 60)).point(lambda a: a * 80 // 255))
    base.alpha_composite(ImageChops.offset(sh, 0, B // 60))
    base.alpha_composite(fg)
    m = Image.new("L", (B, B), 0)  # superellipse
    px = [(B / 2 + B / 2 * math.copysign(abs(math.cos(a)) ** .42, math.cos(a)),
           B / 2 + B / 2 * math.copysign(abs(math.sin(a)) ** .42, math.sin(a))) for a in (i * math.tau / 720 for i in range(720))]
    ImageDraw.Draw(m).polygon(px, fill=255)
    base.putalpha(m)
    return base.resize((N, N), Image.LANCZOS)


def p(v):
    return v * B / 100


def box(*a):
    return tuple(p(v) for v in a)


W = (255, 255, 255, 255)


def cap(d, x0, y0, x1, y1, w, c):
    d.line(box(x0, y0, x1, y1), fill=c, width=round(p(w)))
    for x, y in ((x0, y0), (x1, y1)):
        d.ellipse(box(x - w / 2, y - w / 2, x + w / 2, y + w / 2), fill=c)


def calendar(d, im):
    d.rounded_rectangle(box(20, 22, 80, 80), p(11), fill=W)
    d.rounded_rectangle(box(20, 22, 80, 46), p(11), fill=(235, 40, 50, 255))
    d.rectangle(box(20, 36, 80, 46), fill=(235, 40, 50, 255))
    for r in range(2):
        for c in range(4):
            d.ellipse(box(28 + c * 12.5, 53 + r * 12, 34.5 + c * 12.5, 59.5 + r * 12), fill=(235, 40, 50, 255) if (r, c) == (1, 2) else (90, 96, 110, 255))


def dial(d, col, hand):
    d.ellipse(box(22, 26, 78, 82), fill=W)
    d.ellipse(box(29, 33, 71, 75), fill=col)
    cap(d, 50, 54, *hand, 5.5, W)
    d.ellipse(box(45.5, 49.5, 54.5, 58.5), fill=W)


def timer(d, im):
    dial(d, (240, 120, 20, 255), (62, 42))
    d.pieslice(box(22, 26, 78, 82), -90, -45, fill=(255, 225, 150, 255))
    d.ellipse(box(29, 33, 71, 75), fill=(240, 120, 20, 255))
    cap(d, 50, 54, 62, 42, 5.5, W)


def stopwatch(d, im):
    d.rounded_rectangle(box(43, 13, 57, 20), p(3), fill=W)
    d.rectangle(box(47, 18, 53, 28), fill=W)
    cap(d, 73, 27, 77, 31, 6, W)
    dial(d, (10, 150, 140, 255), (50, 40))


def calc(d, im):
    cols = [(255, 255, 255, 255), (255, 255, 255, 255), (255, 255, 255, 255), (255, 150, 30, 255)]
    for i, (x, y) in enumerate(((21, 21), (53, 21), (21, 53), (53, 53))):
        d.rounded_rectangle(box(x, y, x + 26, y + 26), p(7), fill=cols[i])
        cx, cy, k = x + 13, y + 13, (60, 66, 80, 255) if i < 3 else W
        if i == 0:
            cap(d, cx - 6, cy, cx + 6, cy, 3.6, k); cap(d, cx, cy - 6, cx, cy + 6, 3.6, k)
        elif i == 1:
            cap(d, cx - 6, cy, cx + 6, cy, 3.6, k)
        elif i == 2:
            cap(d, cx - 5, cy - 5, cx + 5, cy + 5, 3.6, k); cap(d, cx - 5, cy + 5, cx + 5, cy - 5, 3.6, k)
        else:
            cap(d, cx - 6, cy - 3, cx + 6, cy - 3, 3.6, k); cap(d, cx - 6, cy + 4, cx + 6, cy + 4, 3.6, k)


def paint(d, im):
    n = 180
    for i in range(n):
        c = tuple(round(v * 255) for v in colorsys.hsv_to_rgb(i / n, .85, 1)) + (255,)
        d.pieslice(box(18, 18, 82, 82), i * 360 / n - 90, (i + 1.6) * 360 / n - 90, fill=c)
    d.ellipse(box(37, 37, 63, 63), fill=W)


def snake(d, im):
    pts = [(24, 70), (24, 50), (42, 50), (42, 30), (60, 30), (60, 62), (76, 62)]
    for a, b in zip(pts, pts[1:]):
        cap(d, *a, *b, 12, W)
    d.ellipse(box(75.5, 58, 79.5, 62), fill=(20, 110, 40, 255))
    d.ellipse(box(70, 26, 82, 38), fill=(255, 70, 70, 255))


def bricks(d, im):
    cs = ["ff5a5f", "ffb020", "3ddc84", "38b6ff", "b56bff", "ff7ac6"]
    for r in range(3):
        for c in range(3):
            d.rounded_rectangle(box(18 + c * 22, 20 + r * 12, 38 + c * 22, 30 + r * 12), p(2.5), fill=hexc(cs[(r * 2 + c) % 6]) + (255,))
    d.ellipse(box(53, 60, 63, 70), fill=W)
    d.rounded_rectangle(box(32, 76, 66, 83), p(3.5), fill=W)


def screen(d, im):
    out = Image.new("RGB", (B, B))
    al = Image.new("L", (B, B), 0)
    for (x, y), c in zip(((50, 37), (36, 60), (64, 60)), ((255, 50, 60), (40, 220, 90), (50, 110, 255))):
        l = Image.new("RGB", (B, B)); ImageDraw.Draw(l).ellipse(box(x - 22, y - 22, x + 22, y + 22), fill=c)
        out = ImageChops.add(out, l)
        ImageDraw.Draw(al).ellipse(box(x - 22, y - 22, x + 22, y + 22), fill=255)
    out.putalpha(al)
    im.alpha_composite(out)


def log(d, im):
    d.rounded_rectangle(box(23, 18, 77, 82), p(8), fill=W)
    for i, w in enumerate((34, 26, 36, 20)):
        cap(d, 32, 31 + i * 13, 32 + w - 2, 31 + i * 13, 4.6, (235, 60, 60, 255) if i == 1 else (120, 130, 150, 255))


def tasks(d, im):
    for i, (h, c) in enumerate(((26, "7af0c0"), (46, "ffffff"), (34, "ffd166"), (56, "ff7a90"))):
        d.rounded_rectangle(box(20 + i * 16, 80 - h, 31 + i * 16, 80), p(4), fill=hexc(c) + (255,))


def about(d, im):
    for r in range(5):
        for c in range(5):
            on = "01110" "10001" "10001" "10001" "01110"
            x, y = 22 + c * 12.5, 22 + r * 12.5
            red = (r, c) == (2, 2)
            d.ellipse(box(x, y, x + 8, y + 8), fill=(230, 30, 40, 255) if red else W if on[r * 5 + c] == "1" else (255, 255, 255, 50))


def settings(d, im):
    for i, k in enumerate((62, 36, 56)):
        y = 30 + i * 20
        cap(d, 22, y, 78, y, 5, (255, 255, 255, 130))
        cap(d, 22, y, k, y, 5, W)
        d.ellipse(box(k - 7.5, y - 7.5, k + 7.5, y + 7.5), fill=W)


def phone(d, im):
    # handset: thick arc with two rounded ends, turned by 45 degrees
    t = Image.new("RGBA", (B, B), (0, 0, 0, 0)); q = ImageDraw.Draw(t)
    q.arc(box(22, 30, 78, 98), 198, 342, fill=W, width=round(p(12)))
    q.rounded_rectangle(box(17, 48, 37, 66), p(6), fill=W)
    q.rounded_rectangle(box(63, 48, 83, 66), p(6), fill=W)
    im.alpha_composite(t.rotate(135, Image.BICUBIC, center=(B / 2, B / 2)))


def messages(d, im):
    d.ellipse(box(17, 21, 83, 73), fill=W)
    d.polygon(box(26, 60, 24, 82, 46, 70), fill=W)


def safari(d, im):
    d.ellipse(box(14, 14, 86, 86), fill=W)
    d.ellipse(box(18, 18, 82, 82), fill=(40, 130, 245, 255))
    for i in range(24):
        a = i * math.tau / 24
        r = 26 if i % 2 else 24
        d.line(box(50 + r * math.cos(a), 50 + r * math.sin(a), 50 + 29 * math.cos(a), 50 + 29 * math.sin(a)), fill=(255, 255, 255, 220), width=round(p(1.4)))
    d.polygon(box(70, 30, 55, 55, 45, 45), fill=(255, 65, 60, 255))
    d.polygon(box(30, 70, 45, 45, 55, 55), fill=W)


def store(d, im):
    cap(d, 50, 24, 29, 66, 8, W)
    cap(d, 50, 24, 71, 66, 8, W)
    cap(d, 22, 60, 78, 60, 8, W)


def camera(d, im):
    k = (60, 62, 68, 255)
    d.rounded_rectangle(box(38, 24, 62, 40), p(5), fill=k)
    d.rounded_rectangle(box(16, 32, 84, 76), p(10), fill=k)
    d.ellipse(box(34, 38, 66, 70), fill=(240, 240, 244, 255))
    d.ellipse(box(38, 42, 62, 66), fill=k)
    d.ellipse(box(43, 47, 57, 61), fill=(90, 130, 190, 255))
    d.ellipse(box(72, 38, 78, 44), fill=(255, 200, 40, 255))


def photos(d, im):
    cs = ["ff9500", "ffcc00", "8fd14f", "34c759", "32ade6", "5856d6", "af52de", "ff375f"]
    for i, c in enumerate(cs):
        t = Image.new("RGBA", (B, B), (0, 0, 0, 0))
        ImageDraw.Draw(t).rounded_rectangle(box(40.5, 15, 59.5, 47), p(9.5), fill=hexc(c) + (205,))
        im.alpha_composite(t.rotate(-i * 45, Image.BICUBIC, center=(B / 2, B / 2)))


ICONS = [  # order = the home grid in src/ui/mod.rs
    ("5b7cfa", "3148c8", calendar), ("ffb347", "f06a12", timer), ("2fd6c3", "0a8f8a", stopwatch),
    ("5a6478", "2a3040", calc), ("2b2d42", "14151f", paint), ("63d471", "1f8f45", snake),
    ("4b2a8c", "1d1147", bricks), ("1c1c24", "08080c", screen), ("8fa3bf", "52657f", log),
    ("3a4a9f", "1a2158", tasks), ("2a2a2e", "0c0c0e", about), ("8e8e98", "50505a", settings),
    ("6fe27a", "1fb445", phone), ("6fe27a", "1fb445", messages), ("f4f5f8", "d9dbe2", safari),
    ("2fb4ff", "1667f0", store), ("e6e7ec", "c3c5cd", camera), ("ffffff", "f0f0f4", photos),
]


def main():
    fonts()
    out = bytearray()
    sheet = Image.new("RGB", (N * 6, N * 3), (40, 40, 60))
    for i, (a, b, f) in enumerate(ICONS):
        im = icon(a, b, f)
        sheet.paste(im, (i % 6 * N, i // 6 * N), im)
        out += im.tobytes()
    (UI / "icons.bin").write_bytes(out)
    print("icons.bin", len(out))
    sheet.save("icons-preview.png")


main()
