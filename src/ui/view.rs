//! From an app's drawing to its window. Pages that scroll are drawn once, at full length,
//! and only moved afterwards; bars of real glass float above and bend what passes below.

use super::gfx::{mix, rect, Canvas, Font, Rect};
use super::glass::{Below, Glass};
use super::{Host, Scr, Ui, BAR, BLACK, CW, H, HI, M, W, WHITE, WI};
use crate::sfmt;

pub const TABS: Rect = rect(M, HI - 232, CW, 168);
pub const TAB_W: i32 = (CW - 24) / 4;
const NAMES: [&str; 4] = ["Вид", "Обои", "Время", "Питание"];
const PILL_Y: i32 = 118;

/// 64 bytes at a time with plain registers: apps have no vector unit.
#[inline]
fn fast(d: &mut [u32], s: &[u32]) {
    #[cfg(target_arch = "aarch64")]
    if (d.as_ptr() as usize | s.as_ptr() as usize) & 15 == 0 && d.len() == s.len() {
        let n = d.len() / 16;
        if n > 0 {
            // SAFETY: n * 64 bytes lie inside both slices, which cannot overlap
            unsafe {
                core::arch::asm!(
                    "2:",
                    "prfm pldl1strm, [{s}, #512]",
                    "ldp {a}, {b}, [{s}]",
                    "ldp {c}, {e}, [{s}, #16]",
                    "ldp {f}, {g}, [{s}, #32]",
                    "ldp {h}, {i}, [{s}, #48]",
                    "add {s}, {s}, #64",
                    "stp {a}, {b}, [{d}]",
                    "stp {c}, {e}, [{d}, #16]",
                    "stp {f}, {g}, [{d}, #32]",
                    "stp {h}, {i}, [{d}, #48]",
                    "add {d}, {d}, #64",
                    "subs {n}, {n}, #1",
                    "b.ne 2b",
                    s = inout(reg) s.as_ptr() => _, d = inout(reg) d.as_mut_ptr() => _, n = inout(reg) n => _,
                    a = out(reg) _, b = out(reg) _, c = out(reg) _, e = out(reg) _,
                    f = out(reg) _, g = out(reg) _, h = out(reg) _, i = out(reg) _,
                    options(nostack)
                );
            }
        }
        d[n * 16..].copy_from_slice(&s[n * 16..]);
        return;
    }
    d.copy_from_slice(s);
}

/// Copy `clip` between pictures; the source starts `dy` rows further down.
fn copy(src: &[u32], dst: &mut [u32], clip: Rect, dy: i32, bg: u32) {
    let rows = (src.len() / W) as i32;
    for y in clip.y..clip.y + clip.h {
        let o = y as usize * W + clip.x as usize;
        let d = &mut dst[o..o + clip.w as usize];
        if y + dy < 0 || y + dy >= rows {
            d.fill(bg);
        } else {
            let s = (y + dy) as usize * W + clip.x as usize;
            fast(d, &src[s..s + clip.w as usize]);
        }
    }
}

/// Bring the window up to date. `bufs`: the app's own pictures, the last one is the draft.
/// Returns what changed.
pub fn render(u: &mut Ui, bufs: &mut [u32], win: &mut [u32], host: &dyn Host) -> Rect {
    let n = bufs.len() - W * H;
    let (page, draft) = bufs.split_at_mut(n);
    let mut clip = u.take_damage();
    if clip.empty() {
        return clip;
    }
    if !u.scrolls() {
        u.draw(&mut Canvas { px: &mut *draft, clip }, page, page, host);
        copy(draft, win, clip, 0, 0);
        return clip;
    }
    let dirty = u.take_page().and(rect(0, 0, WI, (n / W) as i32));
    if !dirty.empty() {
        let mut cv = Canvas { px: &mut *page, clip: dirty };
        cv.fill(dirty, u.page_bg());
        u.app_draw(&mut cv, host.now_ms(), &[], host);
        u.phone_draw(&mut cv, host);
        cv.text(Font::Large, M, 158, u.where_(), u.page_ink());
    }
    // glass shows what is near it too
    for g in [TABS, rect(0, 0, WI, PILL_Y + 110)] {
        if !g.grow(110).and(clip).empty() && clip != rect(0, 0, WI, BAR) {
            clip = clip.or(g.grow(48)).and(Rect::ALL);
        }
    }
    let dy = u.sc.px();
    copy(page, win, clip, dy, u.page_bg());
    u.over(&mut Canvas { px: win, clip }, page, draft, host);
    clip
}

impl Ui {
    pub fn scrolls(&self) -> bool {
        matches!(self.scr, Scr::Log) || self.scr == Scr::Store && self.asked().is_none() || self.scr == Scr::Settings && self.set
    }

    pub(super) fn page_bg(&self) -> u32 {
        if self.scr == Scr::Log { BLACK } else { self.th().bg }
    }

    pub(super) fn page_ink(&self) -> u32 {
        if self.scr == Scr::Log { WHITE } else { self.th().fg }
    }

    /// Bars above the page.
    fn over(&self, cv: &mut Canvas, page: &[u32], draft: &mut [u32], host: &dyn Host) {
        let (bg, ink) = (self.page_bg(), self.page_ink());
        let dark = self.dark || self.scr == Scr::Log;
        let below = Below { px: page, dy: self.sc.px() };
        // the page fades out below the status bar
        let k = (self.sc.px() * 6).clamp(0, 255);
        if k > 0 {
            let v = rect(0, 0, WI, 190).and(cv.clip);
            for y in v.y..v.y + v.h {
                let a = if y < 90 { 235 } else { 235 * (190 - y) / 100 } * k / 255;
                cv.fill_a(rect(v.x, y, v.w, 1), bg, a.max(1) as u32);
            }
        }
        let tint = if dark { 0xff2a2a30 } else { WHITE };
        // the title comes back as a glass pill once the large one has left
        let k = (self.sc.px() - 90).clamp(0, 110);
        if k > 0 {
            let w = super::gfx::text_w(Font::Bold, self.where_()) + 120;
            let r = rect((WI - w) / 2, PILL_Y - (110 - k) * 260 / 110, w, 104);
            cv.glass(below, &Glass::new(r, tint, 120));
            cv.text_in(Font::Bold, r, self.where_(), ink);
        }
        if self.scr == Scr::Settings && !TABS.grow(60).and(cv.clip).empty() {
            let g = Glass::new(TABS, tint, 128);
            cv.glass(below, &g);
            let sel = self.acc_ink();
            let name = |cv: &mut Canvas, i: usize, c: u32| {
                cv.text_in(Font::Bold, rect(TABS.x + 12 + i as i32 * TAB_W, TABS.y, TAB_W, TABS.h), NAMES[i], c);
            };
            // resting: a quiet pill; moving or held: it lifts off as a clear magnifying drop
            let l = (self.tabs.lift * 256.0) as i32;
            let grow = |a: i32, b: i32| a + (b - a) * l / 256;
            let (w, h) = (grow(TAB_W - 8, TAB_W + 44), grow(TABS.h - 24, TABS.h + 46));
            let r = rect(TABS.x + 12 + (self.tabs.x * TAB_W as f32) as i32 + (TAB_W - w) / 2, TABS.cy() - h / 2, w, h);
            if l < 200 {
                cv.rrect(r, 999, if dark { WHITE } else { BLACK }, (34 * (256 - l) / 256) as u32);
            }
            for i in 0..4 {
                name(cv, i, if i == self.tabs.at() { sel } else { ink });
            }
            if l > 24 {
                let a = TABS.grow(90).and(Rect::ALL);
                copy(cv.px, draft, a.and(cv.clip), 0, 0);
                let mut g = Glass::new(r, WHITE, 8);
                g.frost = false;
                g.zoom = grow(256, 300);
                g.rim = grow(8, 44);
                cv.glass(Below { px: draft, dy: 0 }, &g);
            }
        }
        self.status(cv, ink, host);
    }

    /// Status bar and the home indicator.
    pub(super) fn status(&self, cv: &mut Canvas, ink: u32, host: &dyn Host) {
        let t = match self.local(host.now_ms()) {
            Some(t) => sfmt!(8, "{}:{:02}", t.hour, t.min),
            None => sfmt!(8, "--:--"),
        };
        super::bar::draw(cv, ink, t.as_str(), host.battery());
        if self.scr != Scr::Home {
            cv.rrect(rect(WI / 2 - 190, HI - 30, 380, 10), 5, mix(ink, self.page_bg(), 50), 255);
        }
    }
}
