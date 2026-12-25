//! True-colour drawing on a 1080x2392 xRGB canvas: antialiased text and shapes,
//! alpha, dithered gradients. Integer only (the kernel is built soft-float).
//! Everything is clipped to `clip`, so a redraw costs only what changed.

use super::{H, W};

#[cfg(not(feature = "sdk"))]
static FONTS: &[u8] = include_bytes!("fonts.bin");
#[cfg(not(feature = "sdk"))]
static ICONS: &[u8] = include_bytes!("icons.bin");
/// Installed programs read the fonts of the system, the kernel says where they are.
#[cfg(feature = "sdk")]
pub static mut FONTS: &[u8] = &[];
#[cfg(feature = "sdk")]
static ICONS: &[u8] = &[];

#[inline(always)]
fn fonts() -> &'static [u8] {
    #[allow(unused_unsafe, static_mut_refs)]
    unsafe {
        FONTS
    }
}
pub const ICON: i32 = 176;

/// Order of tools/mkui.py's FONTS.
#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    Small,
    Body,
    Bold,
    Title,
    Num,
    Clock,
    Large,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub const ALL: Rect = rect(0, 0, W as i32, H as i32);
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn and(&self, o: Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let (w, h) = ((self.x + self.w).min(o.x + o.w) - x, (self.y + self.h).min(o.y + o.h) - y);
        // empty in one direction means empty: callers index with x and y
        if w <= 0 || h <= 0 { rect(0, 0, 0, 0) } else { rect(x, y, w, h) }
    }
    pub fn or(&self, o: Rect) -> Rect {
        if self.empty() {
            return o;
        }
        if o.empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        rect(x, y, (self.x + self.w).max(o.x + o.w) - x, (self.y + self.h).max(o.y + o.h) - y)
    }
    pub fn empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn grow(&self, d: i32) -> Rect {
        rect(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }
    pub fn cx(&self) -> i32 {
        self.x + self.w / 2
    }
    pub fn cy(&self) -> i32 {
        self.y + self.h / 2
    }
}

fn r16(o: usize) -> i32 {
    let f = fonts();
    u16::from_le_bytes([f[o], f[o + 1]]) as i32
}
fn r32(o: usize) -> u32 {
    let f = fonts();
    u32::from_le_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]])
}

pub(super) struct Glyph {
    pub adv: i32,
    pub ox: i32,
    pub oy: i32,
    pub w: i32,
    pub h: i32,
    pub data: &'static [u8],
}

pub(super) fn glyph(f: Font, c: char) -> Option<Glyph> {
    let h = 4 + 20 * f as usize;
    let n = r32(h + 4) as usize;
    let tab = r32(h + 8) as usize;
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let m = (lo + hi) / 2;
        let o = tab + 20 * m;
        let code = r32(o);
        if code == c as u32 {
            let (w, h) = (r16(o + 10), r16(o + 12));
            let d = r32(o + 16) as usize;
            return Some(Glyph {
                adv: r16(o + 4),
                ox: r16(o + 6) as i16 as i32,
                oy: r16(o + 8) as i16 as i32,
                w,
                h,
                data: &fonts()[d..d + (w * h) as usize],
            });
        }
        if code < c as u32 {
            lo = m + 1
        } else {
            hi = m
        }
    }
    None
}

fn kerning(f: Font, left: char, right: char) -> i32 {
    let h = 4 + 20 * f as usize;
    let count = r32(h + 12) as usize;
    let table = r32(h + 16) as usize;
    let key = ((left as u64) << 32) | right as u64;
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let o = table + 12 * mid;
        let pair = ((r32(o) as u64) << 32) | r32(o + 4) as u64;
        if pair == key {
            return i16::from_le_bytes([fonts()[o + 8], fonts()[o + 9]]) as i32;
        }
        if pair < key { lo = mid + 1; } else { hi = mid; }
    }
    0
}

pub fn text_w(f: Font, t: &str) -> i32 {
    let mut width = 0;
    let mut previous = None;
    for ch in t.chars() {
        if let Some(g) = glyph(f, ch) {
            if let Some(prev) = previous { width += kerning(f, prev, ch); }
            width += g.adv;
            previous = Some(ch);
        } else {
            previous = None;
        }
    }
    width
}

/// (line height, ascent)
pub fn metrics(f: Font) -> (i32, i32) {
    let h = 4 + 20 * f as usize;
    (r16(h), r16(h + 2))
}

#[inline(always)]
pub fn mix(b: u32, f: u32, a: u32) -> u32 {
    // two channels at a time; a in 0..=255
    let a = a + (a >> 7);
    let ia = 256 - a;
    let rb = ((f & 0xff00ff) * a + (b & 0xff00ff) * ia) >> 8 & 0xff00ff;
    let g = ((f & 0x00ff00) * a + (b & 0x00ff00) * ia) >> 8 & 0x00ff00;
    0xff00_0000 | rb | g
}

pub fn isqrt(v: u32) -> u32 {
    if v == 0 {
        return 0;
    }
    let mut x = 1u32 << ((33 - v.leading_zeros()) / 2);
    loop {
        let y = (x + v / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}

/// Hue 0..1536, saturation and value 0..=255.
pub fn hsv(h: u32, s: u32, v: u32) -> u32 {
    let h = h % 1536;
    let f = h & 255;
    let (p, q, t) = (v * (255 - s) / 255, v * (255 - s * f / 255) / 255, v * (255 - s * (255 - f) / 255) / 255);
    let (r, g, b) = match h >> 8 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    0xff00_0000 | r << 16 | g << 8 | b
}

const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// 8.8 channels to a pixel with ordered dithering: no banding in slow gradients.
#[inline(always)]
pub fn dither(x: i32, y: i32, r: u32, g: u32, b: u32) -> u32 {
    let d = BAYER[(y & 7) as usize][(x & 7) as usize] as u32 * 4;
    let q = |v: u32| ((v + d) >> 8).min(255);
    0xff00_0000 | q(r) << 16 | q(g) << 8 | q(b)
}

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub clip: Rect,
}

impl Canvas<'_> {
    #[inline(always)]
    fn at(x: i32, y: i32) -> usize {
        y as usize * W + x as usize
    }

    #[inline]
    pub fn dot(&mut self, x: i32, y: i32, c: u32, a: u32) {
        if a != 0 && self.clip.has(x, y) {
            let p = &mut self.px[Self::at(x, y)];
            *p = if a >= 255 { c } else { mix(*p, c, a) };
        }
    }

    pub fn fill(&mut self, r: Rect, c: u32) {
        self.fill_a(r, c, 255)
    }

    pub fn fill_a(&mut self, r: Rect, c: u32, a: u32) {
        let r = r.and(self.clip);
        if r.empty() {
            return;
        }
        for y in r.y..r.y + r.h {
            let o = Self::at(r.x, y);
            let row = &mut self.px[o..o + r.w as usize];
            if a >= 255 {
                row.fill(c);
            } else {
                for p in row {
                    *p = mix(*p, c, a);
                }
            }
        }
    }

    /// Rounded rectangle, antialiased corners.
    pub fn rrect(&mut self, r: Rect, rad: i32, c: u32, a: u32) {
        let rad = rad.min(r.w / 2).min(r.h / 2);
        if r.and(self.clip).empty() {
            return;
        }
        self.fill_a(rect(r.x, r.y + rad, r.w, r.h - 2 * rad), c, a);
        for dy in 0..rad {
            // span of this row: distance from the corner centre, 1/16 px
            let v = (rad - dy) * 16 - 8;
            let mut solid = rad;
            for dx in 0..rad {
                let h = (rad - dx) * 16 - 8;
                let d = isqrt((h * h + v * v) as u32) as i32;
                let cov = (rad * 16 + 8 - d).clamp(0, 16);
                if cov == 16 {
                    solid = dx;
                    break;
                }
                let al = cov as u32 * a / 16;
                for (x, y) in [
                    (r.x + dx, r.y + dy),
                    (r.x + r.w - 1 - dx, r.y + dy),
                    (r.x + dx, r.y + r.h - 1 - dy),
                    (r.x + r.w - 1 - dx, r.y + r.h - 1 - dy),
                ] {
                    self.dot(x, y, c, al);
                }
            }
            self.fill_a(rect(r.x + solid, r.y + dy, r.w - 2 * solid, 1), c, a);
            self.fill_a(rect(r.x + solid, r.y + r.h - 1 - dy, r.w - 2 * solid, 1), c, a);
        }
    }

    pub fn disc(&mut self, cx: i32, cy: i32, rad: i32, c: u32, a: u32) {
        self.rrect(rect(cx - rad, cy - rad, 2 * rad, 2 * rad), rad, c, a);
    }

    /// Ring; `part` of 65536 is drawn in `c`, clockwise from the top, the rest in `bg`.
    pub fn ring(&mut self, cx: i32, cy: i32, rad: i32, th: i32, part: u32, c: u32, bg: u32) {
        let b = rect(cx - rad - 1, cy - rad - 1, 2 * rad + 2, 2 * rad + 2).and(self.clip);
        let (o, i) = (rad * 16, (rad - th) * 16);
        for y in b.y..b.y + b.h {
            for x in b.x..b.x + b.w {
                let (dx, dy) = ((x - cx) * 16 + 8, (y - cy) * 16 + 8);
                let d2 = dx * dx + dy * dy;
                if d2 > (o + 16) * (o + 16) || (i > 16 && d2 < (i - 16) * (i - 16)) {
                    continue;
                }
                let d = isqrt(d2 as u32) as i32;
                let cov = (o + 8 - d).clamp(0, 16).min((d - i + 8).clamp(0, 16)) as u32;
                let col = if turn(dx, dy) < part { c } else { bg };
                self.dot(x, y, col, cov * 255 / 16);
            }
        }
    }

    /// Disc with every hue around it, white in the middle.
    pub fn wheel(&mut self, cx: i32, cy: i32, rad: i32) {
        let b = rect(cx - rad, cy - rad, 2 * rad, 2 * rad).and(self.clip);
        for y in b.y..b.y + b.h {
            for x in b.x..b.x + b.w {
                let (dx, dy) = ((x - cx) * 16 + 8, (y - cy) * 16 + 8);
                let d = isqrt((dx * dx + dy * dy) as u32) as i32;
                let cov = (rad * 16 + 8 - d).clamp(0, 16) as u32;
                let s = (d * 400 / (rad * 16)).min(255) as u32;
                self.dot(x, y, hsv(turn(dx, dy) * 1536 / 65536, s, 255), cov * 255 / 16);
            }
        }
    }

    /// Thick line with round ends.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, w: i32, c: u32) {
        let b = rect(x0.min(x1) - w, y0.min(y1) - w, (x1 - x0).abs() + 2 * w, (y1 - y0).abs() + 2 * w).and(self.clip);
        let (vx, vy) = ((x1 - x0) as i64, (y1 - y0) as i64);
        let len2 = (vx * vx + vy * vy).max(1);
        for y in b.y..b.y + b.h {
            for x in b.x..b.x + b.w {
                let (px, py) = ((x - x0) as i64, (y - y0) as i64);
                let t = ((px * vx + py * vy) * 1024 / len2).clamp(0, 1024);
                let (dx, dy) = (px * 16 - vx * t / 64, py * 16 - vy * t / 64);
                let d = isqrt((dx * dx + dy * dy).min(u32::MAX as i64) as u32) as i32;
                let cov = (w * 8 + 8 - d).clamp(0, 16) as u32;
                self.dot(x, y, c, cov * 255 / 16);
            }
        }
    }

    /// `y` is the top of the line box. Returns the x after the text.
    pub fn text(&mut self, f: Font, x: i32, y: i32, t: &str, c: u32) -> i32 {
        let (lh, asc) = metrics(f);
        if y > self.clip.y + self.clip.h || y + lh < self.clip.y {
            return x + text_w(f, t);
        }
        let mut x = x;
        let mut previous = None;
        for ch in t.chars() {
            let Some(g) = glyph(f, ch) else { previous = None; continue };
            if let Some(prev) = previous { x += kerning(f, prev, ch); }
            let full = rect(x + g.ox, y + asc + g.oy, g.w, g.h);
            let v = full.and(self.clip);
            for yy in v.y..v.y + v.h {
                let src = ((yy - full.y) * g.w + v.x - full.x) as usize;
                let o = Self::at(v.x, yy);
                for (p, &a) in self.px[o..o + v.w as usize].iter_mut().zip(&g.data[src..src + v.w as usize]) {
                    if a == 255 {
                        *p = c
                    } else if a != 0 {
                        *p = mix(*p, c, a as u32)
                    }
                }
            }
            x += g.adv;
            previous = Some(ch);
        }
        x
    }

    pub fn text_c(&mut self, f: Font, cx: i32, y: i32, t: &str, c: u32) {
        self.text(f, cx - text_w(f, t) / 2, y, t, c);
    }

    pub fn text_r(&mut self, f: Font, rx: i32, y: i32, t: &str, c: u32) {
        self.text(f, rx - text_w(f, t), y, t, c);
    }

    /// Text centred in a rectangle.
    pub fn text_in(&mut self, f: Font, r: Rect, t: &str, c: u32) {
        self.text_c(f, r.cx(), r.cy() - metrics(f).0 / 2, t, c);
    }

    pub fn icon(&mut self, i: usize, x: i32, y: i32, dim: bool) {
        let full = rect(x, y, ICON, ICON);
        let v = full.and(self.clip);
        for yy in v.y..v.y + v.h {
            for xx in v.x..v.x + v.w {
                let p = icon_px(i, xx - x, yy - y);
                let mut c = p | 0xff00_0000;
                if dim {
                    c = mix(c, 0xff00_0000, 90);
                }
                self.dot(xx, yy, c, p >> 24);
            }
        }
    }

    /// App icon at any size with rounded corners of its own.
    pub fn icon_at(&mut self, i: usize, r: Rect) {
        let v = r.and(self.clip);
        for y in v.y..v.y + v.h {
            let sy = (y - r.y) * ICON / r.h;
            for x in v.x..v.x + v.w {
                let p = icon_px(i, (x - r.x) * ICON / r.w, sy);
                self.dot(x, y, p | 0xff00_0000, p >> 24);
            }
        }
    }

    /// The white parts of an app icon as a symbol.
    pub fn glyph_icon(&mut self, i: usize, r: Rect, c: u32) {
        let v = r.and(self.clip);
        for y in v.y..v.y + v.h {
            for x in v.x..v.x + v.w {
                let p = icon_px(i, (x - r.x) * ICON / r.w, (y - r.y) * ICON / r.h);
                let w = (p >> 16 & 255).min(p & 255); // green background: red and blue are low
                self.dot(x, y, c, (w.saturating_sub(150) * 255 / 100).min(255) * (p >> 24) / 255);
            }
        }
    }

    /// Part (from the top left, sw * sh) of a picture `sw` wide, scaled into `r`.
    pub fn picture(&mut self, src: &[u32], sw: i32, sh: i32, r: Rect, rad: i32) {
        let v = r.and(self.clip);
        for y in v.y..v.y + v.h {
            let dy = y - r.y;
            let e = (rad - dy).max(dy - (r.h - 1 - rad)).max(0);
            let ins = rad - isqrt((rad * rad - e * e).max(0) as u32) as i32;
            let sy = (dy * sh / r.h).min(sh - 1);
            for x in v.x.max(r.x + ins)..(v.x + v.w).min(r.x + r.w - ins) {
                self.px[Self::at(x, y)] = 0xff00_0000 | src[(sy * sw + (x - r.x) * sw / r.w) as usize];
            }
        }
    }

    /// Copy the clip area from an image of the whole screen.
    pub fn blit(&mut self, src: &[u32]) {
        let r = self.clip;
        for y in r.y..r.y + r.h {
            let o = Self::at(r.x, y);
            self.px[o..o + r.w as usize].copy_from_slice(&src[o..o + r.w as usize]);
        }
    }

    /// Dithered gradient between two colours; `horiz` left to right, else downwards.
    pub fn grad(&mut self, r: Rect, a: u32, b: u32, horiz: bool) {
        let v = r.and(self.clip);
        let n = (if horiz { r.w } else { r.h } - 1).max(1) as u32;
        let ch = |s: u32, k: u32| ((a >> s & 255) * (n - k) + (b >> s & 255) * k) * 255 / n;
        for y in v.y..v.y + v.h {
            for x in v.x..v.x + v.w {
                let k = (if horiz { x - r.x } else { y - r.y }) as u32;
                self.px[Self::at(x, y)] = dither(x, y, ch(16, k), ch(8, k), ch(0, k));
            }
        }
    }
}

/// White or black, whichever is readable on `bg`: at least 3:1, the HIG's minimum for
/// bold and large text (28: gamma 2 here reads a little lower than the real curve).
pub fn ink_on(bg: u32) -> u32 {
    let sq = |s: u32| (bg >> s & 255) * (bg >> s & 255);
    let l = (sq(16) * 213 + sq(8) * 715 + sq(0) * 72) / 65025; // luminance, 0..1000
    if 1050 * 10 / (l + 50) >= 28 { 0xffff_ffff } else { 0xff00_0000 }
}

/// Icon pixel as ARGB.
#[inline(always)]
pub fn icon_px(i: usize, x: i32, y: i32) -> u32 {
    if i >= crate::proto::NBUILT || cfg!(feature = "sdk") {
        return super::pkg::icon(i, x, y, ICON);
    }
    let o = i * (ICON * ICON * 4) as usize + (y * ICON + x) as usize * 4;
    let s = &ICONS[o..o + 4];
    (s[3] as u32) << 24 | (s[0] as u32) << 16 | (s[1] as u32) << 8 | s[2] as u32
}

/// Angle of (dx, dy) as a fraction of 65536, clockwise from the top.
pub fn turn(dx: i32, dy: i32) -> u32 {
    // octant-wise atan: max error about 0.2 degrees
    let (ax, ay) = (dx.unsigned_abs(), dy.unsigned_abs());
    let (lo, hi) = if ax < ay { (ax, ay) } else { (ay, ax) };
    if hi == 0 {
        return 0;
    }
    let t = lo * 4096 / hi;
    // atan(t)/(2 pi)*65536 ~ t*(0.125 + 0.0436*(1-t)) for t in 0..1
    let a = (t as u64 * (8192 * 4096 + 2850 * (4096 - t as u64)) / 4096 / 4096) as u32;
    let q = if ax < ay { a } else { 16384 - a };
    match (dx >= 0, dy < 0) {
        (true, true) => q,
        (true, false) => 32768 - q,
        (false, false) => 32768 + q,
        (false, true) => (65536 - q) & 0xffff,
    }
}

// ---------------------------------------------------------------- wallpapers

struct Blob {
    x: i32,
    y: i32,
    r: i32,
    c: u32,
}

pub struct Wall {
    pub name: &'static str,
    /// dark text on it
    pub light: bool,
    top: u32,
    bot: u32,
    b: [Blob; 5],
}

const fn blob(x: i32, y: i32, r: i32, c: u32) -> Blob {
    Blob { x, y, r, c }
}

pub const WALLS: [Wall; 6] = [
    Wall {
        name: "Сияние",
        light: false,
        top: 0x120a3a,
        bot: 0x05060f,
        b: [blob(150, 500, 1000, 0x3a2bd8), blob(1000, 900, 950, 0xd41f8a), blob(250, 1500, 900, 0x0aa6c8), blob(950, 2000, 900, 0xff6a2a), blob(300, 2350, 700, 0x5b1fd0)],
    },
    Wall {
        name: "Закат",
        light: false,
        top: 0x1a1446,
        bot: 0x2a0a2c,
        b: [blob(200, 300, 900, 0x4a2f9a), blob(900, 950, 900, 0xe0457b), blob(300, 1350, 850, 0xff8a3c), blob(800, 1700, 800, 0xffc24a), blob(540, 2350, 900, 0x6a1a5a)],
    },
    Wall {
        name: "Океан",
        light: false,
        top: 0x04283a,
        bot: 0x02101f,
        b: [blob(900, 300, 900, 0x13b0c0), blob(100, 800, 850, 0x1261c8), blob(950, 1400, 850, 0x0a7fa8), blob(200, 1800, 800, 0x22d0a0), blob(800, 2300, 850, 0x103a9a)],
    },
    Wall {
        name: "Лес",
        light: false,
        top: 0x0c2a1c,
        bot: 0x04110c,
        b: [blob(200, 400, 900, 0x1f9a55), blob(1000, 700, 700, 0xb8d84a), blob(900, 1500, 900, 0x0f7a68), blob(100, 1700, 800, 0x5aa02a), blob(600, 2350, 800, 0x0a4a3a)],
    },
    Wall {
        name: "Утро",
        light: true,
        top: 0xdfe9ff,
        bot: 0xffe9dc,
        b: [blob(150, 350, 900, 0xb9ccff), blob(1000, 800, 850, 0xffc9e2), blob(200, 1400, 850, 0xc8f3ee), blob(950, 1800, 850, 0xffdfae), blob(350, 2350, 700, 0xe2ccff)],
    },
    Wall {
        name: "Ночь",
        light: false,
        top: 0x000000,
        bot: 0x000000,
        b: [blob(1000, 2392, 1100, 0x5a0a10), blob(900, 2392, 600, 0xc01820), blob(0, 0, 1, 0), blob(0, 0, 1, 0), blob(0, 0, 1, 0)],
    },
];

/// Wallpaper colour at a point, channels in 8.8 (max 255 * 256).
fn wall_at(w: &Wall, x: i32, y: i32) -> [u32; 3] {
    let t = (y.clamp(0, H as i32 - 1) * 256 / H as i32) as u32;
    let mut c = [16, 8, 0].map(|s| (w.top >> s & 255) * (256 - t) + (w.bot >> s & 255) * t);
    for b in &w.b {
        let (dx, dy) = ((x - b.x) as i64, (y - b.y) as i64);
        let r2 = b.r as i64 * b.r as i64;
        let d2 = dx * dx + dy * dy;
        if d2 < r2 {
            let k = ((r2 - d2) * 1024 / r2) as u32;
            let k = k * k / 1024; // smooth edge
            for (v, s) in c.iter_mut().zip([16, 8, 0]) {
                *v = ((*v as u64 * (1024 - k) as u64 + ((b.c >> s & 255) * 256) as u64 * k as u64) >> 10) as u32;
            }
        }
    }
    c
}

/// Render wallpaper `i` into a whole-screen buffer: exact every 8 px, interpolated between.
pub fn wallpaper(i: usize, out: &mut [u32]) {
    const G: usize = 8;
    const N: usize = W / G + 1;
    let w = &WALLS[i];
    let node = |y: i32| {
        let mut r = [[0u32; 3]; N];
        for (k, v) in r.iter_mut().enumerate() {
            *v = wall_at(w, (k * G) as i32, y);
        }
        r
    };
    let mut a = node(0);
    let mut y0 = 0;
    while y0 < H {
        let b = node((y0 + G) as i32);
        for dy in 0..G.min(H - y0) {
            let y = y0 + dy;
            let row = &mut out[y * W..(y + 1) * W];
            let v = |k: usize, c: usize| a[k][c] * (G - dy) as u32 + b[k][c] * dy as u32;
            for k in 0..N - 1 {
                for dx in 0..G {
                    let l = |c: usize| (v(k, c) * (G - dx) as u32 + v(k + 1, c) * dx as u32) / (G * G) as u32;
                    let x = k * G + dx;
                    row[x] = dither(x as i32, y as i32, l(0), l(1), l(2));
                }
            }
        }
        a = b;
        y0 += G;
    }
}

impl Canvas<'_> {
    /// Small preview of wallpaper `i` with rounded corners.
    pub fn wall_thumb(&mut self, i: usize, r: Rect, rad: i32) {
        let v = r.and(self.clip);
        for y in v.y..v.y + v.h {
            // the colour changes slowly: one sample per 4x4 block, dithered
            let mut c = [0; 3];
            for x in v.x..v.x + v.w {
                if x == v.x || x & 3 == 0 {
                    c = wall_at(&WALLS[i], ((x & !3) - r.x) * W as i32 / r.w, ((y & !3) - r.y) * H as i32 / r.h);
                }
                let (ex, ey) = ((rad - (x - r.x)).max(x - r.x - r.w + 1 + rad).max(0), (rad - (y - r.y)).max(y - r.y - r.h + 1 + rad).max(0));
                let d = isqrt((ex * ex + ey * ey) as u32 * 256) as i32;
                let cov = (rad * 16 + 8 - d).clamp(0, 16) as u32;
                if cov == 0 {
                    continue;
                }
                self.dot(x, y, dither(x, y, c[0], c[1], c[2]), cov * 255 / 16);
            }
        }
    }
}

/// Fixed-capacity string for formatting without an allocator.
pub struct Str<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Str<N> {
    pub const fn new() -> Self {
        Self { buf: [0; N], len: 0 }
    }
    pub fn as_str(&self) -> &str {
        unsafe { core::str::from_utf8_unchecked(&self.buf[..self.len]) }
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
    pub fn push(&mut self, c: char) {
        let mut b = [0u8; 4];
        let _ = core::fmt::Write::write_str(self, c.encode_utf8(&mut b));
    }
    pub fn pop(&mut self) -> Option<char> {
        let c = self.as_str().chars().next_back()?;
        self.len -= c.len_utf8();
        Some(c)
    }
}

impl<const N: usize> core::fmt::Write for Str<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for ch in s.chars() {
            let n = ch.len_utf8();
            if self.len + n > N {
                return Err(core::fmt::Error);
            }
            ch.encode_utf8(&mut self.buf[self.len..]);
            self.len += n;
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! sfmt {
    ($n:expr, $($a:tt)*) => {{
        let mut s = $crate::ui::gfx::Str::<$n>::new();
        let _ = core::fmt::Write::write_fmt(&mut s, format_args!($($a)*));
        s
    }};
}
