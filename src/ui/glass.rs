//! Liquid Glass: a slab with a convex rim lying on a live picture. Light is bent by
//! Snell's law (n = 1.5, table below), each colour a little differently; the flat middle
//! is slightly frosted, the rim is clear and catches light. Integer only.

use super::gfx::{glyph, isqrt, metrics, mix, text_w, Canvas, Font, Rect};
use super::W;
use crate::sync::Global;

/// Sideways shift of the light in 1/256 of the rim's width, from the edge inwards.
/// Squircle profile, tools: see README.
const LENS: [i32; 65] = [238, 235, 218, 200, 183, 168, 154, 141, 130, 119, 110, 101, 93, 86, 79, 73, 68, 62, 58, 53, 49, 45, 42, 38, 35, 32, 30, 27, 25, 23, 21, 19, 17, 16, 14, 13, 11, 10, 9, 8, 7, 6, 5, 5, 4, 3, 3, 2, 2, 2, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

const LOW: usize = 40_000;
struct Low([u32; LOW], [u32; LOW]);
static BUF: Global<Low> = Global::new(Low([0; LOW], [0; LOW]));

/// The picture below the glass: rows of W pixels, row 0 belongs to screen row `-dy`.
#[derive(Clone, Copy)]
pub struct Below<'a> {
    pub px: &'a [u32],
    pub dy: i32,
}

impl Below<'_> {
    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> u32 {
        let h = (self.px.len() / W) as i32;
        self.px[(y + self.dy).clamp(0, h - 1) as usize * W + x.clamp(0, W as i32 - 1) as usize]
    }
}

#[derive(Clone, Copy)]
pub struct Glass {
    pub r: Rect,
    pub rad: i32,
    /// width of the bent rim
    pub rim: i32,
    pub tint: u32,
    pub ta: u32,
    /// blur in the middle; without it the slab is clear
    pub frost: bool,
    /// the bent rim is frosted as well: quieter below small labels
    pub soft: bool,
    /// magnification of the middle in 1/256 (256 = none)
    pub zoom: i32,
}

impl Glass {
    pub const fn new(r: Rect, tint: u32, ta: u32) -> Self {
        Glass { r, rad: 999, rim: 54, tint, ta, frost: true, soft: false, zoom: 256 }
    }
}

const PAD: i32 = 8;
const SH: i32 = 30; // shadow

/// Quarter-size blurred copy of what lies below `r`. Returns its row length.
fn frost(b: &Below, r: Rect) -> usize {
    let Low(a, t) = BUF.get();
    let (w, h) = (((r.w + 2 * PAD) / 4 + 2) as usize, ((r.h + 2 * PAD) / 4 + 2) as usize);
    if w * h > LOW {
        return 0;
    }
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (r.x - PAD + x as i32 * 4, r.y - PAD + y as i32 * 4);
            let q = [b.at(px, py), b.at(px + 2, py + 1), b.at(px + 1, py + 2), b.at(px + 3, py + 3)];
            let rb: u32 = q.iter().map(|c| (c & 0xff00ff) >> 2 & 0x3f003f).sum();
            let g: u32 = q.iter().map(|c| (c & 0xff00) >> 2 & 0x3f00).sum();
            a[y * w + x] = rb | g;
        }
    }
    for _ in 0..3 {
        box5(a, t, w, h);
        box5(t, a, h, w);
    }
    w
}

/// Box of 5 along the rows, result transposed.
fn box5(a: &[u32], out: &mut [u32], w: usize, h: usize) {
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        let at = |x: i32| row[x.clamp(0, w as i32 - 1) as usize];
        // two sums per word: 5 * 255 fits 11 bits
        let (mut rb, mut g) = (0, 0);
        let sp = |c: u32| ((c >> 16 & 255) << 16 | c & 255, c >> 8 & 255);
        for x in -2..=2 {
            let (p, q) = sp(at(x));
            rb += p;
            g += q;
        }
        for x in 0..w as i32 {
            let f = |v: u32| v * 205 >> 10;
            out[x as usize * h + y] = f(rb >> 16) << 16 | f(g) << 8 | f(rb & 0xffff);
            let ((p, q), (s, t)) = (sp(at(x + 3)), sp(at(x - 2)));
            rb = rb + p - s;
            g = g + q - t;
        }
    }
}

impl Canvas<'_> {
    pub fn glass(&mut self, b: Below, g: &Glass) {
        let r = g.r;
        let v = r.grow(SH).and(self.clip);
        if v.empty() || r.w < 8 || r.h < 8 {
            return;
        }
        let rad = g.rad.min(r.w / 2).min(r.h / 2);
        let rim = g.rim.min(rad);
        let lw = if g.frost { frost(&b, r) } else { 0 };
        let low = &BUF.get().0;
        let blurred = |x: i32, y: i32| {
            // between four samples, weights in quarters
            let (px, py) = ((x - r.x + PAD).max(0), (y - r.y + PAD).max(0));
            let o = (py >> 2) as usize * lw + (px >> 2) as usize;
            let (fx, fy) = ((px & 3) as u32, (py & 3) as u32);
            let (c0, c1, c2, c3) = (low[o], low[o + 1], low[o + lw], low[o + lw + 1]);
            let w = [(4 - fx) * (4 - fy), fx * (4 - fy), (4 - fx) * fy, fx * fy];
            let ch = |m: u32| (((c0 & m) * w[0] + (c1 & m) * w[1] + (c2 & m) * w[2] + (c3 & m) * w[3]) >> 4) & m;
            0xff00_0000 | ch(0xff00ff) | ch(0xff00)
        };
        let (cx, cy) = (r.cx(), r.cy());
        for y in v.y..v.y + v.h {
            let (dy, sy) = if y < r.y + rad { (r.y + rad - y, -1) } else { ((y - (r.y + r.h - 1 - rad)).max(0), 1) };
            // straight part between the round ends: everything depends on the row alone
            let (m0, m1) = ((r.x + rad).max(v.x), (r.x + r.w - rad).min(v.x + v.w));
            if m0 < m1 {
                self.straight(&b, g, y, m0, m1, (dy, sy), (rad, rim), lw, low);
            }
            for x in (v.x..m0.max(v.x).min(v.x + v.w)).chain(m1.max(m0).max(v.x)..v.x + v.w) {
                let (dx, sx) = if x < r.x + rad { (r.x + rad - x, -1) } else { ((x - (r.x + r.w - 1 - rad)).max(0), 1) };
                let o = y as usize * W + x as usize;
                let mid = |x: i32, y: i32| {
                    let (x, y) = if g.zoom == 256 { (x, y) } else { (cx + (x - cx) * 256 / g.zoom, cy + (y - cy) * 256 / g.zoom) };
                    if lw > 0 { blurred(x, y) } else { b.at(x, y) }
                };
                if dx.max(dy) <= rad - rim && dx * dx + dy * dy <= (rad - rim) * (rad - rim) {
                    self.px[o] = mix(mid(x, y), g.tint, g.ta);
                    continue;
                }
                let len = (isqrt(((dx * dx + dy * dy) as u32) << 8) as i32).max(1); // 1/16 px
                let d = rad * 16 - len; // from the edge inwards
                if d < -8 {
                    let k = SH * 16 + d;
                    if k > 0 {
                        self.px[o] = mix(self.px[o], 0xff00_0000, (k * k / (SH * 16) * 40 / (SH * 16)) as u32);
                    }
                    continue;
                }
                let (nx, ny) = (dx * sx * 4096 / len, dy * sy * 4096 / len); // unit vector, 1/256
                let t = d.max(0) * 256 / (rim * 16); // 0 edge .. 256 flat
                let i = (t >> 2).min(63) as usize;
                let bend = (LENS[i] * (4 - (t & 3)) + LENS[i + 1] * (t & 3)) * rim >> 2; // 1/256 px
                let at = |f: i32| {
                    let s = bend * f >> 8;
                    (x - (nx * s >> 16), y - (ny * s >> 16))
                };
                let (p, q, s) = (at(232), at(256), at(280));
                let see = |p: (i32, i32)| if g.soft && lw > 0 { blurred(p.0, p.1) } else { b.at(p.0, p.1) };
                let mut c = 0xff00_0000 | (see(p) & 0xff0000) | (see(q) & 0xff00) | (see(s) & 0xff);
                if t > 128 {
                    c = mix(c, mid(x, y), ((t - 128) * 2).min(255) as u32);
                }
                c = mix(c, g.tint, g.ta);
                // light from the top left, its reflection inside at the bottom right
                let along = (nx + ny) * 181 >> 8; // -256..256
                let lit = along * along >> 8;
                let glow = (256 - t).max(0) * (256 - t).max(0) >> 8;
                let mut hi = glow * lit >> 11;
                if d < 40 {
                    hi += (40 - d) * (36 + (lit * 190 >> 8)) / 40;
                }
                c = mix(c, 0xffff_ffff, hi.clamp(0, 240) as u32);
                let cov = (d + 8).clamp(0, 16) as u32;
                self.px[o] = if cov == 16 { c } else { mix(self.px[o], c, cov * 255 / 16) };
            }
        }
    }

    /// Row `y` of the slab from x0 to x1, between its round ends.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn straight(&mut self, b: &Below, g: &Glass, y: i32, x0: i32, x1: i32, (dy, sy): (i32, i32), (rad, rim): (i32, i32), lw: usize, low: &[u32]) {
        let r = g.r;
        let o = y as usize * W;
        let d = (rad - dy) * 16;
        if d < -8 {
            let k = SH * 16 + d;
            if k > 0 {
                let a = (k * k / (SH * 16) * 40 / (SH * 16)) as u32;
                for p in &mut self.px[o + x0 as usize..o + x1 as usize] {
                    *p = mix(*p, 0xff00_0000, a);
                }
            }
            return;
        }
        // blurred row at `yy`: rows of the small picture first, then along x
        let mut line = [0u32; W];
        let mut soft = |yy: i32, z: i32| {
            let py = (yy - r.y + PAD).max(0);
            let (o, fy) = ((py >> 2) as usize * lw, (py & 3) as u32);
            let v = |i: usize| {
                let (p, q) = (low[o + i], low[o + lw + i]);
                let ch = |m: u32| ((p & m) * (4 - fy) + (q & m) * fy) >> 2 & m;
                (ch(0xff00ff), ch(0xff00))
            };
            let mut last = usize::MAX;
            let (mut a, mut c) = ((0, 0), (0, 0));
            for x in x0..x1 {
                let px = (if z == 256 { x } else { r.cx() + (x - r.cx()) * 256 / z } - r.x + PAD).max(0);
                let i = (px >> 2) as usize;
                if i != last {
                    a = if i == last.wrapping_add(1) { c } else { v(i) };
                    c = v(i + 1);
                    last = i;
                }
                let f = (px & 3) as u32;
                line[x as usize] = ((a.0 * (4 - f) + c.0 * f) >> 2 & 0xff00ff) | ((a.1 * (4 - f) + c.1 * f) >> 2 & 0xff00);
            }
        };
        let my = if g.zoom == 256 { y } else { r.cy() + (y - r.cy()) * 256 / g.zoom };
        let n = x0 as usize..x1 as usize;
        if lw > 0 {
            soft(my, g.zoom);
        } else {
            for x in x0..x1 {
                line[x as usize] = b.at(if g.zoom == 256 { x } else { r.cx() + (x - r.cx()) * 256 / g.zoom }, my);
            }
        }
        let out = &mut self.px[o + n.start..o + n.end];
        if dy <= rad - rim {
            for (p, &c) in out.iter_mut().zip(&line[n]) {
                *p = mix(c, g.tint, g.ta);
            }
            return;
        }
        let t = d.max(0) * 256 / (rim * 16);
        let i = (t >> 2).min(63) as usize;
        let bend = (LENS[i] * (4 - (t & 3)) + LENS[i + 1] * (t & 3)) * rim >> 2;
        let ys = [232, 256, 280].map(|f| y - (256 * sy * (bend * f >> 8) >> 16));
        let mid = if t > 128 { ((t - 128) * 2).min(255) as u32 } else { 0 };
        let glow = (256 - t).max(0) * (256 - t).max(0) >> 8;
        let mut hi = glow * 128 >> 11;
        if d < 40 {
            hi += (40 - d) * (36 + (128 * 190 >> 8)) / 40;
        }
        let (hi, cov) = (hi.clamp(0, 240) as u32, (d + 8).clamp(0, 16) as u32);
        let put = |p: &mut u32, c: u32, m: u32| {
            let c = if mid > 0 { mix(c, m, mid) } else { c };
            let c = mix(mix(c, g.tint, g.ta), 0xffff_ffff, hi);
            *p = if cov == 16 { c } else { mix(*p, c, cov * 255 / 16) };
        };
        if g.soft && lw > 0 {
            let flat = line;
            let o = ((ys[1] - r.y + PAD).max(0) >> 2) as usize * lw;
            for (k, p) in out.iter_mut().enumerate() {
                let x = n.start + k;
                let px = (x as i32 - r.x + PAD).max(0);
                let (i, f) = (o + (px >> 2) as usize, (px & 3) as u32);
                put(p, mix(low[i], low[i + 1], f * 64), flat[x]);
            }
            return;
        }
        let h = (b.px.len() / W) as i32;
        let [s0, s1, s2] = ys.map(|y| (y + b.dy).clamp(0, h - 1) as usize * W + n.start);
        let len = n.end - n.start;
        let (s0, s1, s2) = (&b.px[s0..s0 + len], &b.px[s1..s1 + len], &b.px[s2..s2 + len]);
        for (k, p) in out.iter_mut().enumerate() {
            put(p, 0xff00_0000 | (s0[k] & 0xff0000) | (s1[k] & 0xff00) | (s2[k] & 0xff), line[n.start + k]);
        }
    }
}

// ---------------------------------------------------------------- glass digits

const TW: usize = 1000;
const TH: usize = 330;
struct Mask([u8; TW * TH], [u8; TW * TH], [u8; TW * TH]);
static MASK: Global<Mask> = Global::new(Mask([0; TW * TH], [0; TW * TH], [0; TW * TH]));

/// Box blur of 2 * R + 1 along the rows, transposed.
fn soft(a: &[u8], out: &mut [u8], w: usize, h: usize, r: i32) {
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        let at = |x: i32| if x < 0 || x >= w as i32 { 0 } else { row[x as usize] as i32 };
        let mut s: i32 = (0..=r).map(at).sum();
        for x in 0..w as i32 {
            out[x as usize * h + y] = (s / (2 * r + 1)) as u8;
            s += at(x + r + 1) - at(x - r);
        }
    }
}

impl Canvas<'_> {
    /// Text cut from glass: its thickness follows from the distance to the outline.
    pub fn glass_text(&mut self, b: Below, f: Font, cx: i32, y: i32, t: &str, tint: u32, ta: u32) {
        let x0 = cx - TW as i32 / 2;
        if super::gfx::rect(x0, y, TW as i32, TH as i32).and(self.clip).empty() {
            return;
        }
        let Mask(m, h, tmp) = MASK.get();
        m.fill(0);
        let asc = metrics(f).1;
        let mut x = (TW as i32 - text_w(f, t)) / 2;
        for ch in t.chars() {
            let Some(g) = glyph(f, ch) else { continue };
            for gy in 0..g.h {
                for gx in 0..g.w {
                    let (px, py) = (x + g.ox + gx, asc + g.oy + gy);
                    if px >= 0 && py >= 0 && px < TW as i32 && py < TH as i32 {
                        let p = &mut m[py as usize * TW + px as usize];
                        *p = (*p).max(g.data[(gy * g.w + gx) as usize]);
                    }
                }
            }
            x += g.adv;
        }
        h.copy_from_slice(m);
        for r in [6, 5, 4] {
            soft(h, tmp, TW, TH, r);
            soft(tmp, h, TH, TW, r);
        }
        for py in 2..TH - 2 {
            for px in 2..TW - 2 {
                let o = py * TW + px;
                let (sx, sy) = (x0 + px as i32, y + py as i32);
                if m[o] == 0 || !self.clip.has(sx, sy) {
                    continue;
                }
                // slope of the surface: towards the middle of the stroke
                let gx = h[o + 2] as i32 - h[o - 2] as i32;
                let gy = h[o + 2 * TW] as i32 - h[o - 2 * TW] as i32;
                let (cr, cg, cb) = (b.at(sx + gx, sy + gy), b.at(sx + gx * 5 / 4, sy + gy * 5 / 4), b.at(sx + gx * 3 / 2, sy + gy * 3 / 2));
                let mut c = 0xff00_0000 | (cr & 0xff0000) | (cg & 0xff00) | (cb & 0xff);
                c = mix(c, tint, ta);
                let along = gx + gy; // > 0: faces the light at the top left
                let hi = (along.abs() - 26).max(0) * 3;
                c = mix(c, 0xffff_ffff, hi.min(150) as u32);
                let q = sy as usize * W + sx as usize;
                self.px[q] = mix(self.px[q], c, m[o] as u32);
            }
        }
    }
}
