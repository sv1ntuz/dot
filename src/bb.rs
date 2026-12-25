//! backboardd: the display server. Owns the framebuffer and the touch screen, composes
//! layers (home, app windows, lock screen, control centre, banners), runs all system
//! animations as springs and routes touches. Apps only draw their own window and say
//! what changed, so motion stays smooth whatever an app does.
//!
//! Hardware-free: `Sys` is the outside world (user/ on the phone, sim/ on the PC).

use crate::proto::*;
use crate::rows;
use crate::sfmt;
use crate::ui::gfx::{self, icon_px, isqrt, mix, rect, wallpaper, Canvas, Font, Rect, ICON, WALLS};
use crate::ui::glass::{Below, Glass};
use crate::ui::bar::{self, ISLAND, ISLAND_Y};
use crate::ui::{app_name, pkg, time, Ui};

const WI: i32 = W as i32;
const HI: i32 = H as i32;
const WHITE: u32 = 0xffffffff;

pub trait Sys {
    fn now(&self) -> u64;
    fn send(&mut self, job: usize, m: &Msg) -> bool;
    fn stat(&self) -> [i32; 16];
    fn save_prefs(&mut self, p: &Prefs);
    fn power(&mut self, off: bool);
    fn haptic(&mut self, kind: usize);
    /// (frame the panel is at, pictures it can show)
    fn vsync(&self) -> (u32, usize);
    /// Show picture `i` from the next frame on; returns the current frame.
    fn flip(&mut self, i: usize, moving: bool) -> u32;
    /// The screen went dark or came back.
    fn idle(&mut self, on: bool);
}

/// Picture memory of the server: W * H each.
pub struct Bufs<'a> {
    pub fb: [&'a mut [u32]; 3],
    pub wall: &'a mut [u32],
    pub lock: &'a mut [u32],
    pub cc: &'a mut [u32],
    /// blurred picture below the control centre
    pub back: &'a mut [u32],
    /// screenshots, NSHOTS * SHOT_W * SHOT_H
    pub shots: &'a mut [u32],
    /// banner in rows 0..BN_H, then one label per app
    pub aux: &'a mut [u32],
    /// windows by job
    pub win: [&'a [u32]; NJOBS],
}

// ---------------------------------------------------------------- springs

#[derive(Clone, Copy)]
struct Sp {
    v: f32,
    d: f32, // per second
    to: f32,
}

const fn sp(v: f32) -> Sp {
    Sp { v, d: 0.0, to: v }
}

impl Sp {
    fn set(&mut self, v: f32) {
        *self = sp(v);
    }
    /// `n`: frames of the 120 Hz panel, `resp`: seconds of one swing, `damp`: 1 = no overshoot.
    fn step(&mut self, n: u32, resp: f32, damp: f32) {
        if !self.on() {
            return;
        }
        let w = 6.283 / resp;
        let (k, c) = (w * w, 2.0 * damp * w);
        for _ in 0..n * 4 {
            self.d += (k * (self.to - self.v) - c * self.d) * (1.0 / 480.0);
            self.v += self.d * (1.0 / 480.0);
        }
    }
    fn on(&self) -> bool {
        self.v != self.to || self.d != 0.0
    }
    /// Close enough: stop. `e` is the visible unit.
    fn rest(&mut self, e: f32) {
        let q = |x: f32| if x < 0.0 { -x } else { x };
        if q(self.to - self.v) < e && q(self.d) < e * 20.0 {
            self.set(self.to);
        }
    }
}

// ---------------------------------------------------------------- layers

#[derive(Clone, Copy)]
enum Pic<'a> {
    Px(&'a [u32]),
    Icon(usize),
}

#[derive(Clone, Copy)]
struct Layer<'a> {
    pic: Pic<'a>,
    sw: i32,
    sh: i32, // part of the picture shown (from its top left)
    r: Rect,
    rad: i32,
    a: u32,   // 0..=255
    dim: u32, // 0..=255 towards black
}

struct Scene<'a> {
    l: [Layer<'a>; 32],
    n: usize,
}

const EMPTY: Layer = Layer { pic: Pic::Icon(0), sw: 1, sh: 1, r: rect(0, 0, 0, 0), rad: 0, a: 0, dim: 0 };

impl<'a> Scene<'a> {
    fn add(&mut self, l: Layer<'a>) {
        if self.n < self.l.len() && l.a > 0 && !l.r.and(Rect::ALL).empty() {
            self.l[self.n] = l;
            self.n += 1;
        }
    }
    fn px(&mut self, p: &'a [u32], sh: i32, r: Rect, rad: i32, a: u32, dim: u32) {
        self.add(Layer { pic: Pic::Px(p), sw: WI, sh, r, rad, a, dim });
    }

    /// One row. What the topmost opaque picture covers is not drawn below it.
    fn row(&self, y: i32, out: &mut [u32], tmp: &mut [u32], smooth: bool) {
        let ls = &self.l[..self.n];
        let top = ls.iter().enumerate().rev().find_map(|(i, l)| Some((i, l.solid(y)?)));
        let (at, (a, b)) = top.unwrap_or((0, (0, 0)));
        if a > 0 || b < WI {
            for (x0, x1) in [(0, a), (b, WI)] {
                if x0 < x1 {
                    out[x0 as usize..x1 as usize].fill(0xff00_0000);
                    for l in &ls[..at] {
                        l.row(y, out, tmp, smooth, x0, x1);
                    }
                }
            }
        }
        for l in &ls[at..] {
            l.row(y, out, tmp, smooth, 0, WI);
        }
    }
}

impl Layer<'_> {
    /// Inset of row `dy` at the rounded corners in 1/16 px.
    fn inset(&self, dy: i32) -> i32 {
        let r = self.r;
        let rad = self.rad.min(r.w / 2).min(r.h / 2);
        let e = if dy < rad { rad - dy } else if dy >= r.h - rad { dy - (r.h - rad) + 1 } else { 0 };
        if e == 0 {
            return 0;
        }
        let v = e * 16 - 8;
        rad * 16 - isqrt((rad * rad * 256 - v * v).max(0) as u32) as i32
    }

    /// Columns this picture hides completely.
    fn solid(&self, y: i32) -> Option<(i32, i32)> {
        let r = self.r;
        let dy = y - r.y;
        if self.a < 255 || !matches!(self.pic, Pic::Px(_)) || dy < 0 || dy >= r.h {
            return None;
        }
        let i = (self.inset(dy) + 15) >> 4;
        let (a, b) = ((r.x + i).max(0), (r.x + r.w - i).min(WI));
        (b - a > 64).then_some((a, b))
    }

    /// Draw the part of the row within x in [c0, c1).
    fn row(&self, y: i32, out: &mut [u32], tmp: &mut [u32], smooth: bool, c0: i32, c1: i32) {
        let r = self.r;
        let dy = y - r.y;
        if dy < 0 || dy >= r.h {
            return;
        }
        let ins = self.inset(dy);
        let (whole, part) = (ins >> 4, ins & 15);
        let x0 = (r.x + whole).max(c0);
        let x1 = (r.x + r.w - whole).min(c1);
        if x0 >= x1 {
            return;
        }
        let step = (self.sw << 16) / r.w;
        let mut u = (x0 - r.x) * step + step / 2;
        let sy = (dy as i64 * self.sh as i64 / r.h as i64) as i32;
        let ends = [r.x + whole, r.x + r.w - whole - 1];
        let keep = ends.map(|x| if part > 0 && x >= c0 && x < c1 { Some(out[x as usize]) } else { None });
        let row = &mut out[x0 as usize..x1 as usize];
        let n = row.len();
        match self.pic {
            Pic::Px(px) => {
                let o = sy as usize * W;
                let src = &px[o..o + W];
                let s: &[u32] = if step == 1 << 16 {
                    let s = (x0 - r.x) as usize;
                    &src[s..s + n]
                } else {
                    let t = &mut tmp[..n];
                    if smooth && step > 1 << 16 {
                        // at rest: average 2x2 so that small text stays readable
                        let o2 = ((sy + 1).min(self.sh - 1)) as usize * W;
                        let s2 = &px[o2..o2 + W];
                        for d in t.iter_mut() {
                            let i = ((u >> 16) as usize).min(W - 2);
                            let c = [src[i], src[i + 1], s2[i], s2[i + 1]];
                            let rb: u32 = c.iter().map(|c| (c & 0xff00ff) >> 2 & 0x3f003f).sum();
                            let g: u32 = c.iter().map(|c| (c & 0xff00) >> 2 & 0x3f00).sum();
                            *d = 0xff00_0000 | rb | g;
                            u += step;
                        }
                    } else {
                        for d in t.iter_mut() {
                            *d = src[((u >> 16) as usize).min(W - 1)];
                            u += step;
                        }
                    }
                    t
                };
                match (self.a >= 255, self.dim) {
                    (true, 0) => rows::copy(row, s),
                    (true, d) => rows::dim(row, s, d),
                    (false, 0) => rows::blend(row, s, self.a),
                    (false, k) => {
                        for (d, s) in row.iter_mut().zip(s) {
                            *d = mix(*d, dimmed(*s, k), self.a);
                        }
                    }
                }
            }
            Pic::Icon(i) => {
                for d in row {
                    let p = icon_px(i, (u >> 16).min(ICON - 1), sy);
                    let a = (p >> 24) * self.a / 255;
                    if a > 0 {
                        *d = mix(*d, dimmed(p | 0xff00_0000, self.dim), a);
                    }
                    u += step;
                }
            }
        }
        for (x, k) in ends.iter().zip(keep) {
            if let Some(k) = k {
                let p = &mut out[*x as usize];
                *p = mix(*p, k, part as u32 * 16);
            }
        }
    }
}

#[inline(always)]
pub fn dimmed(c: u32, dim: u32) -> u32 {
    if dim == 0 {
        return c;
    }
    let k = 256 - dim;
    0xff00_0000 | ((c & 0xff00ff) * k >> 8 & 0xff00ff) | ((c & 0xff00) * k >> 8 & 0xff00)
}

// ---------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Home,
    App(usize),
    Switch,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Own {
    None,
    App,  // the visible window gets the fingers
    Skip, // nobody
    Lock,
    CcPull,
    Cc,
    Nav,
    Cards,
}

#[derive(Clone, Copy)]
struct Card {
    open: bool,
    ready: bool, // has drawn something
    vis: bool,
    cx: Sp,
    cy: Sp,
    w: Sp,
    sq: Sp, // 1 = square like the icon
    a: Sp,  // window over icon
}

const CARD: Card = Card { open: false, ready: false, vis: false, cx: sp(0.0), cy: sp(0.0), w: sp(176.0), sq: sp(1.0), a: sp(0.0) };

const STEP: f32 = 730.0;
const CARD_W: f32 = 670.0;
const BN_H: usize = 230;
const LBL_H: usize = 88;

// control centre
const CC_L: Rect = rect(60, 300, 465, 465);
const CC_R: Rect = rect(555, 300, 465, 465);
const CC_APPS: Rect = rect(60, 795, 960, 250);
const CC_LOCK: Rect = rect(60, 1075, 960, 150);
const CC_BOOT: Rect = rect(60, 1255, 465, 150);
const CC_OFF: Rect = rect(555, 1255, 465, 150);
const CC_LAUNCH: [usize; 4] = [16, 17, 15, 11];

pub struct Bb {
    mode: Mode,
    asleep: bool,
    panel: bool,
    card: [Card; NAPPS],
    order: [usize; NAPPS], // most recent first
    norder: usize,
    cover: Sp, // 0 home in front, 1 behind something
    lock: Sp,  // 0 covers the screen, 1 gone
    cc: Sp,
    scroll: Sp,
    lift: (usize, Sp), // card pulled up in the switcher
    banner: Sp,        // 0 hidden, 1 shown
    island: [Sp; 2],   // width and height; the app on screen may change them (M_ISLAND)
    told: bool,        // the kernel knows that the screen is off
    battery: i32,
    banner_until: u64,
    banner_app: usize,
    banner_kind: i32,
    // finger
    own: Own,
    prev: Touches,
    id: u8,
    x0: i32,
    y0: i32,
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    at: u64,
    grab: f32,
    moved: bool,
    cc_press: u8,
    cc_sure: u8,
    // pictures
    damage: Rect,
    full: bool,
    was_moving: bool,
    /// an app redrew a large part of its window: a page is scrolling
    scrolls: bool,
    /// the lock screen wants the passcode
    asking: bool,
    finished: bool,
    typed: u16,
    ntyped: u8,
    wrong: bool,
    wall_stale: bool,
    lock_stale: bool,
    lock_min: i64,
    home_ready: bool,
    notes: [(usize, i32); 3],
    nnotes: usize,
    prefs: Prefs,
    clock: i64,
    /// frame of the last step, frame of the last flip
    vs: u32,
    flipped: u32,
    shown: usize,
    stale: [Rect; 3], // what each picture still has to catch up on
    want_shot: bool,
    input: u64,
    pub slow_us: u32,
    pub frames: u32,
    /// drawing time of all moving frames, frames of the panel without a new picture
    pub sum_us: u32,
    pub nmove: u32,
    pub missed: u32,
}

static LOW: SmallPic = SmallPic(core::cell::UnsafeCell::new([[0; LW * LH]; 2]));
const LW: usize = W / 8;
const LH: usize = H / 8;
struct SmallPic(core::cell::UnsafeCell<[[u32; LW * LH]; 2]>);
unsafe impl Sync for SmallPic {}

impl Bb {
    pub const fn new() -> Self {
        Self {
            mode: Mode::Home,
            asleep: false,
            panel: true,
            card: [CARD; NAPPS],
            order: [0; NAPPS],
            norder: 0,
            cover: sp(0.0),
            lock: sp(1.0),
            cc: sp(0.0),
            scroll: sp(0.0),
            lift: (0, sp(0.0)),
            banner: sp(0.0),
            island: [sp(ISLAND.0 as f32), sp(ISLAND.1 as f32)],
            told: false,
            battery: -1,
            banner_until: 0,
            banner_app: 0,
            banner_kind: 0,
            own: Own::None,
            prev: Touches::NONE,
            id: 0,
            x0: 0,
            y0: 0,
            x: 0,
            y: 0,
            vx: 0,
            vy: 0,
            at: 0,
            grab: 0.0,
            moved: false,
            cc_press: 0,
            cc_sure: 0,
            damage: rect(0, 0, 0, 0),
            full: true,
            was_moving: false,
            scrolls: false,
            asking: false,
            finished: false,
            typed: 0,
            ntyped: 0,
            wrong: false,
            wall_stale: true,
            lock_stale: true,
            lock_min: -1,
            home_ready: false,
            notes: [(0, 0); 3],
            nnotes: 0,
            prefs: PREFS0,
            clock: 0,
            vs: 0,
            flipped: u32::MAX,
            shown: 0,
            stale: [Rect::ALL; 3],
            want_shot: false,
            input: 0,
            slow_us: 0,
            frames: 0,
            sum_us: 0,
            nmove: 0,
            missed: 0,
        }
    }

    pub fn start_locked(&mut self) {
        self.lock.set(0.0);
    }

    pub fn set_prefs(&mut self, p: &Prefs) {
        if p[0] == PREFS_MAGIC {
            // the first-start assistant has just been finished
            self.finished |= self.prefs[0] == PREFS_MAGIC && self.prefs[5] & 4 == 0 && p[5] & 4 != 0;
            self.wall_stale |= p[3] != self.prefs[3];
            self.prefs = *p;
        }
        self.lock_stale = true;
        self.full = true;
    }

    pub fn set_clock(&mut self, c: i64) {
        self.clock = c;
        self.lock_stale = true;
    }

    fn acc(&self) -> u32 {
        crate::ui::accent(self.prefs[2] as usize, true)
    }

    fn wall(&self) -> usize {
        (self.prefs[3] as usize).min(WALLS.len() - 1)
    }

    fn locked(&self) -> bool {
        self.lock.to < 0.5
    }

    // ------------------------------------------------------------ windows

    fn front(&mut self, i: usize) {
        let n = self.order[..self.norder].iter().position(|&k| k == i);
        let end = n.unwrap_or_else(|| {
            self.norder += 1;
            self.norder - 1
        });
        self.order.copy_within(0..end, 1);
        self.order[0] = i;
    }

    fn activate(&mut self, sys: &mut dyn Sys) {
        let shown = !self.asleep && !self.locked();
        sys.send(SB, &msg(M_ACTIVE, &[(shown && self.mode == Mode::Home) as i32]));
        for i in 0..NAPPS {
            if self.card[i].open {
                sys.send(APP0 + i, &msg(M_ACTIVE, &[(shown && self.mode == Mode::App(i)) as i32]));
            }
        }
    }

    fn open(&mut self, i: usize, sys: &mut dyn Sys) {
        let i = match pkg::of(i) {
            // the App Store asks for its rights first
            Some(p) if p.asks() => STORE,
            None if i >= NBUILT => return,
            _ => i,
        };
        let r = self.icon_rect(i);
        let c = &mut self.card[i];
        if !c.open {
            c.open = true;
            c.ready = false;
            c.vis = false;
            sys.send(LAUNCHD, &msg(M_OPEN, &[(APP0 + i) as i32]));
        }
        if !c.vis {
            c.vis = true;
            c.cx.set(r.cx() as f32);
            c.cy.set(r.cy() as f32);
            c.w.set(ICON as f32);
            c.sq.set(1.0);
            c.a.set(0.0);
        }
        self.front(i);
        self.mode = Mode::App(i);
        self.aim();
        self.activate(sys);
    }

    fn home(&mut self, sys: &mut dyn Sys) {
        self.set_island(0, 0);
        self.mode = Mode::Home;
        self.aim();
        self.activate(sys);
    }

    fn switcher(&mut self, sys: &mut dyn Sys) {
        self.scroll.set(0.0);
        for k in 0..self.norder {
            let c = &mut self.card[self.order[k]];
            if !c.vis {
                c.vis = true;
                c.cx.set(-(k as f32) * STEP - 300.0);
                c.cy.set(HI as f32 * 0.46);
                c.w.set(CARD_W);
                c.sq.set(0.0);
                c.a.set(1.0);
            }
        }
        self.mode = Mode::Switch;
        sys.haptic(HAP_CLICK);
        self.aim();
        self.activate(sys);
    }

    /// Where a window starts and ends: its icon, or the middle if it has none.
    fn icon_rect(&self, i: usize) -> Rect {
        Ui::app_rect(i, self.prefs[6]).unwrap_or(rect(WI / 2 - ICON / 2, HI / 2 - ICON / 2, ICON, ICON))
    }

    /// Where every card should end up in the current mode.
    fn aim(&mut self) {
        let calm = self.calm();
        self.cover.to = if self.mode == Mode::Home { 0.0 } else { 1.0 };
        if calm {
            self.cover.set(self.cover.to);
        }
        for k in 0..self.norder {
            let i = self.order[k];
            let icon = self.icon_rect(i);
            let c = &mut self.card[i];
            let (cx, cy, w, sq, a) = match self.mode {
                Mode::App(j) if j == i => (WI as f32 / 2.0, HI as f32 / 2.0, WI as f32, 0.0, 1.0),
                Mode::App(_) => (c.cx.v - if k > 0 { 900.0 } else { 0.0 }, c.cy.v, c.w.v, c.sq.to, c.a.to),
                Mode::Home => (icon.cx() as f32, icon.cy() as f32, ICON as f32, 1.0, 0.0),
                Mode::Switch => (WI as f32 / 2.0 - k as f32 * STEP, HI as f32 * 0.46, CARD_W, 0.0, 1.0),
            };
            if c.vis && calm && self.mode == Mode::Home {
                c.a.to = 0.0;
                continue;
            }
            if c.vis && calm {
                c.cx.set(cx);
                c.cy.set(cy);
                c.w.set(w);
                c.sq.set(sq);
                c.a.to = a;
                continue;
            }
            if c.vis {
                c.cx.to = cx;
                c.cy.to = cy;
                c.w.to = w;
                c.sq.to = sq;
                c.a.to = a;
            }
        }
    }

    /// "Reduce motion": things fade where they are instead of flying.
    fn calm(&self) -> bool {
        self.prefs[5] & 1 != 0
    }

    fn close(&mut self, i: usize) {
        self.card[i] = CARD;
        if let Some(p) = self.order[..self.norder].iter().position(|&k| k == i) {
            self.order.copy_within(p + 1..self.norder, p);
            self.norder -= 1;
        }
    }

    fn card_rect(&self, k: usize) -> Rect {
        let i = self.order[k];
        let c = &self.card[i];
        let w = c.w.v;
        let h = w * (HI as f32 / WI as f32) * (1.0 - c.sq.v) + w * c.sq.v;
        let sx = if self.mode == Mode::Switch { self.scroll.v } else { 0.0 };
        let up = if self.lift.0 == i && self.mode == Mode::Switch { self.lift.1.v } else { 0.0 };
        let (w2, h2) = ((w * 0.5 + 0.5) as i32, (h * 0.5 + 0.5) as i32);
        let f = |v: f32| if v < 0.0 { (v - 0.5) as i32 } else { (v + 0.5) as i32 };
        rect(f(c.cx.v + sx) - w2, f(c.cy.v + up) - h2, (2 * w2).max(8), (2 * h2).max(8))
    }

    // ------------------------------------------------------------ messages

    pub fn message(&mut self, m: &Msg, b: &mut Bufs, sys: &mut dyn Sys) {
        let from = m[1] as usize;
        match m[0] {
            M_TOUCH => self.touch(&Touches::from_msg(m), b, sys),
            M_KEY => self.key(m[2], sys),
            M_DAMAGE => {
                let r = rect(m[2], m[3], m[4], m[5]).and(Rect::ALL);
                self.scrolls |= r.w > 900 && r.h > 200;
                if from == SB {
                    self.home_ready = true;
                } else if from >= APP0 && from < NJOBS {
                    let c = &mut self.card[from - APP0];
                    if !c.ready {
                        c.ready = true;
                        c.a.to = if self.mode == Mode::Home { 0.0 } else { 1.0 };
                        self.full = true;
                    }
                }
                let front = match self.mode {
                    Mode::App(i) => APP0 + i,
                    _ => SB,
                };
                if front == from || self.mode == Mode::Switch {
                    self.damage = self.damage.or(r);
                }
            }
            // also: the app on screen opens another one
            M_OPEN if from == SB || from == 0 || from >= APP0 && self.mode == Mode::App(from - APP0) && !self.locked() => {
                if self.locked() {
                    self.unlock(sys);
                }
                self.open((m[2] as usize).min(NAPPS - 1), sys)
            }
            M_HOME if from == 0 => {
                if self.locked() {
                    self.unlock(sys);
                }
                self.home(sys)
            }
            M_STARTED => {
                let j = m[2] as usize;
                if j >= APP0 && j < NJOBS && !self.card[j - APP0].open {
                    // backboardd itself was restarted: adopt what is running
                    let c = &mut self.card[j - APP0];
                    c.open = true;
                    c.ready = true;
                    self.front(j - APP0);
                }
                self.activate(sys);
            }
            M_DIED => {
                let j = m[2] as usize;
                if j >= APP0 && j < NJOBS {
                    let i = j - APP0;
                    let shown = self.mode == Mode::App(i);
                    self.close(i);
                    if shown {
                        self.home(sys);
                    }
                    self.full = true;
                    if m[3] == 2 {
                        self.note(i, 2, sys);
                    }
                }
            }
            M_ISLAND if from == 0 || from >= APP0 && self.mode == Mode::App(from - APP0) => self.set_island(m[2], m[3]),
            M_NOTIFY if from >= APP0 => self.note(from - APP0, m[2], sys),
            M_PANEL => {
                self.panel = m[2] != 0;
                self.shown = 0;
                self.stale = [Rect::ALL; 3];
                self.full = true;
            }
            _ => {}
        }
    }

    fn key(&mut self, k: i32, sys: &mut dyn Sys) {
        self.input = sys.now();
        if k == Key::Ok as i32 {
            if self.asleep {
                self.wake(sys);
            } else {
                self.sleep(sys);
            }
        } else if self.asleep {
            self.wake(sys);
        } else if k == Key::Back as i32 {
            self.home(sys);
        } else if let Mode::App(i) = self.mode {
            if !self.locked() {
                sys.send(APP0 + i, &msg(M_KEY, &[k]));
            }
        }
    }

    fn sleep(&mut self, sys: &mut dyn Sys) {
        self.asleep = true;
        (self.asking, self.wrong, self.ntyped, self.lock_stale) = (false, false, 0, true);
        self.lock.set(0.0);
        self.cc.set(0.0);
        self.own = if self.prev.n > 0 { Own::Skip } else { Own::None };
        self.full = true;
        self.activate(sys);
    }

    fn wake(&mut self, sys: &mut dyn Sys) {
        self.asleep = false;
        self.lock_stale = true;
        self.full = true;
        // ignore only a finger that is already down
        self.own = if self.prev.n > 0 { Own::Skip } else { Own::None };
        self.input = sys.now();
    }

    fn unlock(&mut self, sys: &mut dyn Sys) {
        self.asleep = false;
        if self.prefs[5] >> 8 != 0 && self.locked() && !self.asking {
            // stays locked until the code was typed
            (self.asking, self.wrong, self.ntyped, self.lock_stale, self.full) = (true, false, 0, true, true);
            return;
        }
        self.asking = false;
        self.lock.to = 1.0;
        sys.haptic(HAP_LIGHT);
        self.nnotes = 0;
        self.activate(sys);
        if self.prefs[0] == PREFS_MAGIC && self.prefs[5] & 4 == 0 {
            self.open(SETTINGS, sys);
        }
    }

    fn code_key(&mut self, p: Pt, sys: &mut dyn Sys) {
        let Some(k) = (0..12).find(|&k| code_at(k).has(p.x, p.y)) else { return };
        sys.haptic(HAP_LIGHT);
        self.wrong = false;
        match k {
            9 => self.asking = false,
            11 => {
                self.typed /= 10;
                self.ntyped = self.ntyped.saturating_sub(1);
            }
            _ => {
                let d = if k == 10 { 0 } else { k as u16 + 1 };
                self.typed = if self.ntyped == 0 { 0 } else { self.typed } * 10 + d;
                self.ntyped += 1;
                if self.ntyped == 4 {
                    self.ntyped = 0;
                    if self.typed as i32 + 1 == self.prefs[5] >> 8 {
                        self.unlock(sys);
                    } else {
                        sys.haptic(HAP_HEAVY);
                        self.wrong = true;
                    }
                }
            }
        }
        (self.lock_stale, self.full) = (true, true);
    }

    /// 0 0: back to rest.
    fn set_island(&mut self, w: i32, h: i32) {
        self.island[0].to = w.clamp(ISLAND.0, WI - 60) as f32;
        self.island[1].to = h.clamp(ISLAND.1, 500) as f32;
    }

    /// Above everything, around the camera.
    fn draw_island(&self, fb: &mut [u32], clip: Rect) {
        let (w, h) = (self.island[0].v as i32, self.island[1].v as i32);
        let r = rect((WI - w) / 2, ISLAND_Y, w, h);
        if !clip.and(r).empty() {
            Canvas { px: fb, clip }.rrect(r, (h / 2).min(120), 0xff00_0000, 255);
        }
    }

    fn note(&mut self, app: usize, kind: i32, sys: &mut dyn Sys) {
        sys.haptic(HAP_HEAVY);
        self.notes.copy_within(0..2, 1);
        self.notes[0] = (app, kind);
        self.nnotes = (self.nnotes + 1).min(3);
        self.lock_stale = true;
        if self.asleep {
            self.wake(sys);
        }
        if self.locked() {
            self.full = true;
            return;
        }
        self.nnotes = 0;
        self.banner_app = app;
        self.banner_kind = kind;
        self.banner.to = 1.0;
        self.banner_until = sys.now() + 5000;
    }

    // ------------------------------------------------------------ touch

    fn touch(&mut self, t: &Touches, b: &mut Bufs, sys: &mut dyn Sys) {
        let now = sys.now();
        self.input = now;
        if self.own == Own::None {
            if let Some(&p) = t.list().first() {
                self.id = p.id;
                (self.x0, self.y0, self.x, self.y) = (p.x, p.y, p.x, p.y);
                (self.vx, self.vy) = (0, 0);
                self.at = now;
                self.moved = false;
                self.own = self.down(p, b, sys);
            }
        }
        if self.own == Own::App {
            let to = if let Mode::App(i) = self.mode { APP0 + i } else { SB };
            let mut m = t.msg();
            m[1] = 0;
            sys.send(to, &m);
        } else if self.own != Own::None && self.own != Own::Skip {
            match t.find(self.id) {
                Some(p) => {
                    let dt = now.saturating_sub(self.at).max(1) as i32;
                    self.vx = (self.vx + (p.x - self.x) * 1000 / dt) / 2;
                    self.vy = (self.vy + (p.y - self.y) * 1000 / dt) / 2;
                    self.x = p.x;
                    self.y = p.y;
                    self.at = now;
                    let (dx, dy) = (p.x - self.x0, p.y - self.y0);
                    self.moved |= dx * dx + dy * dy > 26 * 26;
                    self.drag(dx, dy);
                }
                None => {
                    if now.saturating_sub(self.at) > 80 {
                        (self.vx, self.vy) = (0, 0); // rested before it left
                    }
                    let (dx, dy) = (self.x - self.x0, self.y - self.y0);
                    self.up(dx, dy, b, sys);
                    self.own = Own::Skip;
                }
            }
        }
        if t.n == 0 {
            self.own = Own::None;
        }
        self.prev = *t;
    }

    fn down(&mut self, p: Pt, b: &mut Bufs, sys: &mut dyn Sys) -> Own {
        if self.asleep {
            self.wake(sys);
            return Own::Skip;
        }
        if self.locked() {
            if self.asking {
                self.code_key(p, sys);
                return Own::Skip;
            }
            return Own::Lock;
        }
        if self.banner.to > 0.5 && p.y < 60 + BN_H as i32 {
            self.banner.to = 0.0;
            if p.y > 60 {
                self.open(self.banner_app, sys);
            }
            return Own::Skip;
        }
        if self.cc.to > 0.5 {
            self.cc_press = cc_hit(p.x, p.y);
            self.draw_cc(b, sys, false);
            return Own::Cc;
        }
        if p.y < 110 {
            self.cc_sure = 0;
            self.cc_press = 0;
            self.draw_cc(b, sys, true);
            return Own::CcPull;
        }
        if self.mode == Mode::Switch {
            self.grab = self.scroll.v;
            self.scroll.set(self.grab);
            self.lift.1.set(0.0);
            if let Some(k) = self.card_at(p.x, p.y) {
                self.lift.0 = self.order[k];
            } else {
                self.lift.0 = NAPPS;
            }
            return Own::Cards;
        }
        if p.y > HI - if matches!(self.mode, Mode::App(_)) { 76 } else { 44 } {
            return Own::Nav;
        }
        Own::App
    }

    fn card_at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.norder).find(|&k| self.card_rect(k).has(x, y))
    }

    fn drag(&mut self, dx: i32, dy: i32) {
        match self.own {
            Own::Lock => self.lock.v = (-dy).max(0) as f32 / HI as f32,
            Own::CcPull => self.cc.v = (dy.clamp(0, 700) as f32) / 700.0,
            Own::Cc if dy < 0 && self.moved => self.cc.v = 1.0 - (-dy).min(700) as f32 / 700.0,
            Own::Nav => {
                let p = (-dy).max(0) as f32;
                if let Mode::App(i) = self.mode {
                    let k = if p < 1500.0 { p / 1500.0 } else { 1.0 };
                    let w = WI as f32 * (1.0 - 0.52 * k);
                    let c = &mut self.card[i];
                    c.w.set(w);
                    c.cx.set(WI as f32 / 2.0 + dx as f32);
                    c.cy.set(HI as f32 / 2.0 - p * 0.42);
                    c.sq.set(0.0);
                    c.a.set(1.0);
                    self.cover.v = 1.0 - k * 0.6;
                    self.cover.d = 0.0;
                    // the previous app comes along from the left
                    if self.norder > 1 {
                        let c = &mut self.card[self.order[1]];
                        c.vis = true;
                        c.w.set(w);
                        c.cx.set(WI as f32 / 2.0 + dx as f32 - w - 60.0);
                        c.cy.set(HI as f32 / 2.0 - p * 0.42);
                        c.sq.set(0.0);
                        c.a.set(1.0);
                    }
                }
            }
            Own::Cards if self.moved => {
                let (ax, ay) = (dx.abs(), dy.abs());
                if self.lift.0 < NAPPS && (self.lift.1.v != 0.0 || ay > ax) {
                    let v = if dy > 0 { dy as f32 * 0.25 } else { dy as f32 };
                    self.lift.1.set(v);
                } else {
                    self.scroll.set(self.grab + dx as f32);
                }
            }
            _ => {}
        }
        self.full = true;
    }

    fn up(&mut self, dx: i32, dy: i32, b: &mut Bufs, sys: &mut dyn Sys) {
        self.full = true;
        match self.own {
            Own::Lock => {
                if dy < -500 || self.vy < -900 && dy < -60 {
                    self.lock.d = -self.vy as f32 / HI as f32;
                    self.unlock(sys);
                }
            }
            Own::CcPull => self.cc.to = if self.vy > 500 || self.vy > -500 && dy > 260 { 1.0 } else { 0.0 },
            Own::Cc => {
                let id = core::mem::take(&mut self.cc_press);
                if self.moved {
                    self.cc.to = if self.vy < -400 || dy < -300 { 0.0 } else { 1.0 };
                } else if id == 0 {
                    self.cc.to = 0.0;
                } else {
                    self.cc_click(id, sys);
                }
                if self.cc.to > 0.5 {
                    self.draw_cc(b, sys, false);
                }
            }
            Own::Nav => self.nav_up(dx, dy, sys),
            Own::Cards => {
                let i = self.lift.0;
                if i < NAPPS && self.lift.1.v < 0.0 && self.moved {
                    if self.lift.1.v < -480.0 || self.vy < -900 {
                        self.close(i);
                        self.lift.1.set(0.0);
                        sys.send(LAUNCHD, &msg(M_KILL, &[(APP0 + i) as i32]));
                        if self.norder == 0 {
                            self.home(sys);
                        } else {
                            self.aim();
                            let max = (self.norder - 1) as f32 * STEP;
                            if self.scroll.v > max {
                                self.scroll.to = max;
                            }
                        }
                    } else {
                        self.lift.1.to = 0.0;
                    }
                } else if self.moved {
                    self.lift.1.to = 0.0;
                    let end = self.scroll.v + self.vx as f32 * 0.22;
                    let n = ((end / STEP + 0.5) as i32).clamp(0, self.norder as i32 - 1);
                    self.scroll.d = self.vx as f32;
                    self.scroll.to = n as f32 * STEP;
                } else {
                    // tap: keep what is seen, then fly
                    let s = self.scroll.v;
                    for k in 0..self.norder {
                        let c = &mut self.card[self.order[k]];
                        c.cx.v += s;
                    }
                    self.scroll.set(0.0);
                    if i < NAPPS { self.open(i, sys) } else { self.home(sys) }
                }
            }
            _ => {}
        }
    }

    fn nav_up(&mut self, dx: i32, dy: i32, sys: &mut dyn Sys) {
        let p = -dy;
        if !matches!(self.mode, Mode::App(_)) {
            if p > 200 && self.vy > -1200 && self.norder > 0 {
                self.switcher(sys);
            }
            return;
        }
        let Mode::App(i) = self.mode else { return };
        let side = dx.abs() > p && (dx > 200 || self.vx > 900 && dx > 50);
        if side && self.norder > 1 {
            // like iOS: a swipe along the bottom goes to the previous app
            let j = self.order[1];
            self.open(j, sys);
            self.card[i].cx.to = WI as f32 * 1.6;
            return;
        }
        let v = self.vy;
        if p > 60 && (v < -500 || p > 900) {
            let c = &mut self.card[i];
            c.cx.d = self.vx as f32;
            c.cy.d = v as f32 * 0.5;
            self.home(sys);
            for k in 1..self.norder {
                self.card[self.order[k]].vis = false;
            }
        } else if p > 220 {
            self.switcher(sys);
        } else {
            self.aim();
        }
    }

    // ------------------------------------------------------------ control centre

    fn cc_click(&mut self, id: u8, sys: &mut dyn Sys) {
        let sure = core::mem::take(&mut self.cc_sure);
        sys.haptic(HAP_CLICK);
        match id {
            1 => self.prefs[1] ^= 1,
            2 => self.prefs[2] = (self.prefs[2] + 1) % crate::ui::SYSTEM.len() as i32,
            3 => {
                self.prefs[3] = (self.prefs[3] + 1) % WALLS.len() as i32;
                self.wall_stale = true;
            }
            4 => {
                self.want_shot = true;
                self.cc.to = 0.0;
                return;
            }
            5 if self.prefs[6] >> 9 & 1 != 0 => return self.cc_open(9, sys),
            10..=13 => return self.cc_open(CC_LAUNCH[id as usize - 10], sys),
            20 => return self.sleep(sys),
            21 | 22 if sure == id => sys.power(id == 22),
            21 | 22 => self.cc_sure = id,
            _ => {}
        }
        if id <= 3 {
            let p = self.prefs;
            self.lock_stale = true;
            sys.save_prefs(&p);
        }
    }

    fn cc_open(&mut self, i: usize, sys: &mut dyn Sys) {
        self.cc.to = 0.0;
        self.open(i, sys);
    }

    fn draw_cc(&mut self, b: &mut Bufs, sys: &mut dyn Sys, fresh: bool) {
        self.full = true;
        let src = match self.mode {
            Mode::App(i) if self.card[i].ready => b.win[APP0 + i],
            _ => b.win[SB],
        };
        if fresh || self.cc_press == 0 {
            glass(src, b.back);
        }
        b.cc.copy_from_slice(b.back);
        let st = sys.stat();
        let acc = self.acc();
        let press = self.cc_press;
        let cv = &mut Canvas { px: &mut *b.cc, clip: Rect::ALL };
        let tile = |cv: &mut Canvas, r: Rect, id: u8| {
            // the glass lies on the sharp picture, only the space around it is blurred
            let mut g = Glass::new(r, if press == id && id != 0 { 0xff80808c } else { 0xff22222c }, 118);
            (g.rad, g.rim, g.soft) = (110, 60, true);
            cv.glass(Below { px: src, dy: 0 }, &g);
        };
        cv.text(Font::Bold, 84, 170, "Пункт управления", WHITE);
        tile(cv, CC_L, 0);
        let names = ["Тема", "Цвет", "Обои", "Снимок"];
        for k in 0..4 {
            let (cx, cy) = (CC_L.x + 122 + k % 2 * 220, CC_L.y + 105 + k / 2 * 215);
            let id = k as u8 + 1;
            let on = match k {
                0 => if self.prefs[1] != 0 { 0xff5e5ce6 } else { 0xffffb020 },
                1 => acc,
                2 => 0xff32ade6,
                _ => 0xff8e8e98,
            };
            cv.disc(cx, cy, 72, if press == id { mix(on, WHITE, 90) } else { on }, 255);
            match k {
                0 => {
                    cv.disc(cx, cy, 30, WHITE, 255);
                    if self.prefs[1] != 0 {
                        cv.disc(cx + 14, cy - 12, 26, on, 255); // moon
                    }
                }
                1 => cv.wheel(cx, cy, 34),
                2 => cv.wall_thumb(self.wall(), rect(cx - 28, cy - 38, 56, 76), 12),
                _ => {
                    cv.rrect(rect(cx - 26, cy - 38, 52, 76), 12, WHITE, 255);
                    cv.rrect(rect(cx - 19, cy - 31, 38, 62), 7, on, 255);
                    cv.disc(cx, cy, 9, WHITE, 255);
                }
            }
            cv.text_c(Font::Small, cx, cy + 78, names[k as usize], WHITE);
        }
        tile(cv, CC_R, 5);
        cv.ring(CC_R.cx(), CC_R.y + 180, 120, 26, (st[ST_BUSY].clamp(0, 1000) * 65535 / 1000) as u32, acc, 0xff60606c);
        let s = sfmt!(8, "{}%", st[ST_BUSY] / 10);
        cv.text_in(Font::Title, rect(CC_R.x, CC_R.y + 120, CC_R.w, 120), s.as_str(), WHITE);
        let s = sfmt!(60, "Ядро {} · {} МГц", st[ST_CPU], st[ST_MHZ]);
        cv.text_c(Font::Small, CC_R.cx(), CC_R.y + 332, s.as_str(), WHITE);
        let s = sfmt!(60, "Процессов: {}", st[ST_PROCS]);
        cv.text_c(Font::Small, CC_R.cx(), CC_R.y + 384, s.as_str(), 0xffd0d0da);
        tile(cv, CC_APPS, 0);
        for (k, &i) in CC_LAUNCH.iter().enumerate() {
            let r = cc_app(k);
            cv.icon(i, r.x, r.y, press == 10 + k as u8);
        }
        tile(cv, CC_LOCK, 20);
        cv.text_in(Font::Bold, CC_LOCK, "Заблокировать", WHITE);
        for (r, id, t) in [(CC_BOOT, 21, "Перезагрузить"), (CC_OFF, 22, "Выключить")] {
            tile(cv, r, id);
            let ask = self.cc_sure == id;
            cv.text_in(Font::Bold, r, if ask { "Точно?" } else { t }, if ask || id == 22 { 0xffff6a60 } else { WHITE });
        }
        cv.rrect(rect(WI / 2 - 190, HI - 30, 380, 10), 5, WHITE, 170);
    }

    // ------------------------------------------------------------ frames

    fn draw_lock(&mut self, b: &mut Bufs, now: u64) {
        let w = self.wall();
        if core::mem::take(&mut self.wall_stale) {
            wallpaper(w, b.wall);
        }
        b.lock.copy_from_slice(b.wall);
        let ink = if WALLS[w].light { 0xff15151a } else { WHITE };
        let cv = &mut Canvas { px: &mut *b.lock, clip: Rect::ALL };
        let (d, t) = if self.clock != 0 {
            let l = time::from_unix((self.clock + now as i64).div_euclid(1000) + self.prefs[4] as i64 * 60);
            (
                sfmt!(80, "{}, {} {}", time::WDAYS[l.wday as usize], l.day, time::MONTHS_GEN[l.month as usize - 1]),
                sfmt!(8, "{}:{:02}", l.hour, l.min),
            )
        } else {
            (sfmt!(80, "время не задано"), sfmt!(8, "--:--"))
        };
        // Compact status-bar time above the island, plus the large lock-screen clock below.
        bar::draw(cv, ink, t.as_str(), self.battery);
        if self.asking {
            let head = if self.wrong { "Неверный код" } else { "Введите код-пароль" };
            cv.text_c(Font::Title, WI / 2, 460, head, ink);
            for i in 0..4 {
                cv.disc(WI / 2 - 120 + i * 80, 640, 22, ink, if i < self.ntyped as i32 { 255 } else { 70 });
            }
            const KEYS: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "Отмена", "0", "←"];
            for (k, name) in KEYS.iter().enumerate() {
                let r = code_at(k);
                if k != 9 && k != 11 {
                    let mut g = Glass::new(r, WHITE, 46);
                    g.frost = false;
                    cv.glass(Below { px: b.wall, dy: 0 }, &g);
                }
                cv.text_in(if k == 9 { Font::Body } else { Font::Title }, r, name, ink);
            }
            self.lock_stale = false;
            self.lock_min = self.minute(now);
            return;
        }
        cv.text_c(Font::Bold, WI / 2, 240, d.as_str(), ink);
        let light = WALLS[w].light;
        cv.glass_text(Below { px: b.wall, dy: 0 }, Font::Clock, WI / 2, 290, t.as_str(), if light { ink } else { WHITE }, if light { 165 } else { 150 });
        for k in 0..self.nnotes {
            let r = rect(48, 1500 - k as i32 * 0 + k as i32 * 250, WI - 96, BN_H as i32);
            let (app, kind) = self.notes[k];
            let mut g = Glass::new(r, WHITE, 46);
            (g.rad, g.frost) = (80, false);
            cv.glass(Below { px: b.wall, dy: 0 }, &g);
            note_text(cv, r, app, kind, ink);
        }
        cv.text_c(Font::Body, WI / 2, HI - 150, "Смахните вверх", ink);
        cv.rrect(rect(WI / 2 - 190, HI - 30, 380, 10), 5, ink, 220);
        self.lock_stale = false;
        self.lock_min = self.minute(now);
    }

    fn minute(&self, now: u64) -> i64 {
        (self.clock + now as i64) / 60_000
    }

    fn step(&mut self, ms: u32) -> bool {
        let mut on = false;
        // a window that has not drawn yet stays an icon: no empty picture is ever shown
        let wait = matches!(self.mode, Mode::App(i) if !self.card[i].ready);
        let held = |o: Own, me: &[Own]| me.contains(&o);
        let own = self.own;
        for i in 0..NAPPS {
            let c = &mut self.card[i];
            if !c.vis {
                continue;
            }
            if !c.ready {
                continue;
            }
            let (resp, damp) = if self.mode == Mode::Home { (0.42, 0.9) } else { (0.38, 0.92) };
            c.cx.step(ms, resp, damp);
            c.cy.step(ms, resp, damp);
            c.w.step(ms, resp, 1.0);
            c.sq.step(ms, resp, 1.0);
            c.a.step(ms, if self.mode == Mode::Home { 0.3 } else { 0.18 }, 1.0);
            for s in [&mut c.cx, &mut c.cy, &mut c.w] {
                s.rest(0.5);
                on |= s.on();
            }
            for s in [&mut c.sq, &mut c.a] {
                s.rest(0.004);
                on |= s.on();
            }
        }
        if !held(own, &[Own::Lock]) {
            self.lock.step(ms, 0.4, 1.0);
        }
        if !held(own, &[Own::CcPull, Own::Cc]) {
            self.cc.step(ms, 0.32, 1.0);
        }
        if !held(own, &[Own::Nav]) && !wait {
            self.cover.step(ms, 0.4, 1.0);
        }
        if !held(own, &[Own::Cards]) {
            self.scroll.step(ms, 0.45, 1.0);
            self.lift.1.step(ms, 0.35, 0.9);
        }
        self.banner.step(ms, 0.45, 0.8);
        for s in &mut self.island {
            s.step(ms, 0.45, 0.78);
            s.rest(0.5);
            on |= s.on();
        }
        self.scroll.rest(0.5);
        self.lift.1.rest(0.5);
        for s in [&mut self.lock, &mut self.cc, &mut self.cover, &mut self.banner] {
            s.rest(0.0005);
            on |= s.on() && !(wait && s.v == 0.0);
        }
        on |= self.scroll.on() || self.lift.1.on();
        if !on && !wait {
            // hide cards that have landed on their icon or behind the front app
            for i in 0..NAPPS {
                let c = &mut self.card[i];
                match self.mode {
                    Mode::Home if own != Own::Nav => c.vis = false,
                    Mode::App(j) if j != i && own != Own::Nav => c.vis = false,
                    _ => {}
                }
            }
        }
        on
    }

    /// One round. Returns how long to wait for the next message (ms).
    pub fn frame(&mut self, b: &mut Bufs, sys: &mut dyn Sys, us: &dyn Fn() -> u64) -> u64 {
        let now = sys.now();
        let (vs, nb) = sys.vsync();
        if vs == self.flipped && self.panel {
            return 1; // the last picture is not on the panel yet
        }
        if core::mem::take(&mut self.finished) {
            self.home(sys);
        }
        // motion is counted in frames of the panel, not in time: no jitter
        if self.was_moving {
            self.missed += vs.wrapping_sub(self.vs).saturating_sub(1).min(60);
        }
        let n = if self.was_moving { vs.wrapping_sub(self.vs).clamp(1, 4) } else { 1 };
        self.vs = vs;
        if self.input == 0 {
            self.input = now;
        }
        if self.told != self.asleep {
            self.told = self.asleep;
            sys.idle(self.asleep);
        }
        if !self.panel {
            return 500;
        }
        if self.asleep {
            if core::mem::take(&mut self.full) {
                let i = (self.shown + 1) % nb;
                b.fb[i].fill(0xff00_0000);
                self.stale = [Rect::ALL; 3];
                self.show(i, sys);
            }
            return 60_000;
        }
        if self.banner.to > 0.5 && now > self.banner_until {
            self.banner.to = 0.0;
        }
        if self.locked() && self.minute(now) != self.lock_min {
            self.lock_stale = true;
        }
        if now.saturating_sub(self.input) > if self.locked() { 30_000 } else { 180_000 } && self.own == Own::None {
            self.input = now;
            // a running game or stopwatch keeps nobody awake: same as on a phone
            self.sleep(sys);
            return 1;
        }
        let moving = self.step(n);
        let held = !matches!(self.own, Own::None | Own::App | Own::Skip);
        if (self.lock.v < 1.0 || self.wall_stale) && (self.lock_stale || self.wall_stale) {
            self.battery = sys.stat()[ST_BATTERY];
            self.draw_lock(b, now);
            self.full = true;
        }
        let settled = self.was_moving && !moving;
        self.was_moving = moving;
        let t0 = us();
        let clean = !moving && !held && self.cc.v == 0.0 && self.lock.v >= 1.0 && self.banner.v == 0.0;
        if moving || held && self.full || self.full || settled {
            self.whole(b, sys, nb, !moving && !held);
        } else if !self.damage.empty() {
            let d = self.damage;
            let front = match self.mode {
                Mode::App(i) => Some(APP0 + i),
                Mode::Home => Some(SB),
                Mode::Switch => None,
            };
            match front {
                Some(j) if clean => {
                    let i = (self.shown + 1) % nb;
                    for s in &mut self.stale {
                        *s = s.or(d);
                    }
                    let d = core::mem::replace(&mut self.stale[i], rect(0, 0, 0, 0));
                    for y in d.y..d.y + d.h {
                        let o = y as usize * W + d.x as usize;
                        rows::copy(&mut b.fb[i][o..o + d.w as usize], &b.win[j][o..o + d.w as usize]);
                    }
                    self.draw_island(b.fb[i], d);
                    self.show(i, sys);
                }
                _ => self.whole(b, sys, nb, true),
            }
        } else if self.want_shot && clean {
            self.want_shot = false;
            self.shoot(b, sys);
            return 1;
        } else {
            let left = if self.locked() { 60_000 - (self.clock + now as i64).rem_euclid(60_000) as u64 } else { 60_000 };
            return if self.banner.to > 0.5 { 200 } else { left.min(5_000) };
        }
        self.damage = rect(0, 0, 0, 0);
        self.full = false;
        let us = (us() - t0) as u32;
        self.slow_us = self.slow_us.max(us);
        self.frames += 1;
        if moving {
            self.sum_us += us;
            self.nmove += 1;
        }
        if moving || held || self.want_shot { 1 } else { 5_000 }
    }

    fn show(&mut self, i: usize, sys: &mut dyn Sys) {
        self.shown = i;
        self.flipped = sys.flip(i, self.was_moving || core::mem::take(&mut self.scrolls));
    }

    fn whole(&mut self, b: &mut Bufs, sys: &mut dyn Sys, nb: usize, smooth: bool) {
        let i = (self.shown + 1) % nb;
        let fb = core::mem::take(&mut b.fb[i]);
        if self.banner.v > 0.0 && self.cc.v == 0.0 && self.lock.v >= 1.0 {
            // live glass: needs the finished picture below it, in memory that is quick to read
            let cc = core::mem::take(&mut b.cc);
            self.compose(b, cc, smooth);
            rows::copy(fb, cc);
            let y = (self.banner.v * 400.0) as i32 - 262;
            let r = rect(36, y, WI - 72, BN_H as i32 - 6);
            let cv = &mut Canvas { px: &mut *fb, clip: Rect::ALL };
            let mut g = Glass::new(r, 0xff22222a, 120);
            (g.rad, g.rim) = (100, 66);
            cv.glass(Below { px: cc, dy: 0 }, &g);
            note_text(cv, r, self.banner_app, self.banner_kind, WHITE);
            b.cc = cc;
        } else {
            self.compose(b, fb, smooth);
        }
        self.draw_island(fb, Rect::ALL);
        b.fb[i] = fb;
        self.stale = [Rect::ALL; 3];
        self.stale[i] = rect(0, 0, 0, 0);
        self.show(i, sys);
    }

    /// Screenshot at half size; the Photos app shows it.
    fn shoot(&mut self, b: &mut Bufs, sys: &mut dyn Sys) {
        let cc = core::mem::take(&mut b.cc); // free while the control centre is closed
        self.compose(b, cc, true);
        let k = self.prefs[7].max(0) as usize % NSHOTS * SHOT_W * SHOT_H;
        for y in 0..SHOT_H {
            for x in 0..SHOT_W {
                let o = y * 2 * W + x * 2;
                let q = [cc[o], cc[o + 1], cc[o + W], cc[o + W + 1]];
                let rb: u32 = q.iter().map(|c| (c & 0xff00ff) >> 2 & 0x3f003f).sum();
                let g: u32 = q.iter().map(|c| (c & 0xff00) >> 2 & 0x3f00).sum();
                b.shots[k + y * SHOT_W + x] = 0xff00_0000 | rb | g;
            }
        }
        b.cc = cc;
        self.prefs[7] = self.prefs[7].max(0) + 1;
        let p = self.prefs;
        sys.save_prefs(&p);
        self.note(17, 3, sys);
    }

    fn compose(&self, b: &Bufs, out: &mut [u32], smooth: bool) {
        let mut s = Scene { l: [EMPTY; 32], n: 0 };
        let lock_y = -((self.lock.v * HI as f32) as i32);
        if self.lock.v > 0.0 || self.lock.to > 0.0 {
            // home: grows and darkens a little behind an app
            let cv = if self.cover.v < 0.0 { 0.0 } else { self.cover.v };
            let g = if self.calm() { 0 } else { (cv * 60.0) as i32 };
            let dim = (cv * 130.0) as u32;
            if self.home_ready {
                s.px(b.win[SB], HI, rect(-g, -g * HI / WI, WI + 2 * g, HI + 2 * g * HI / WI), 0, 255, dim.min(200));
            }
            for k in (0..self.norder).rev() {
                let i = self.order[k];
                let c = &self.card[i];
                if !c.vis {
                    continue;
                }
                let r = self.card_rect(k);
                if r.x >= WI || r.x + r.w <= 0 {
                    continue;
                }
                let a = (c.a.v * 255.0) as i32;
                let a = a.clamp(0, 255) as u32;
                // corners: icon-like when small, the glass's own when full
                let edge = (WI - r.w).clamp(0, 60);
                let rad = (40 + (r.w - ICON).max(0) * 90 / (WI - ICON)) * edge / 60;
                let sh = (r.h as i64 * WI as i64 / r.w as i64).min(HI as i64) as i32;
                let calm = self.calm();
                if c.ready && a > 5 {
                    // solid from the start, the icon melts away on top of it: what a solid
                    // window hides need not be drawn
                    s.px(b.win[APP0 + i], sh, r, rad, if calm { a } else { 255 }, 0);
                }
                if a < 250 && !calm {
                    let q = r.w.min(r.h);
                    s.add(Layer { pic: Pic::Icon(i), sw: ICON, sh: ICON, r: rect(r.cx() - q / 2, r.cy() - q / 2, q, q), rad: 0, a: 255 - a, dim: 0 });
                }
                if self.mode == Mode::Switch && c.a.v > 0.5 && r.w < 760 {
                    let o = (BN_H + i * LBL_H) * W;
                    let w = label_w(i);
                    let p = &b.aux[o..o + LBL_H * W];
                    s.add(Layer { pic: Pic::Px(p), sw: w, sh: LBL_H as i32, r: rect(r.cx() - w / 2, r.y - LBL_H as i32 - 26, w, LBL_H as i32), rad: 44, a: 255, dim: 0 });
                }
            }
        }
        if self.cc.v > 0.0 {
            s.px(b.cc, HI, Rect::ALL, 0, (self.cc.v * 255.0).clamp(0.0, 255.0) as u32, 0);
        }
        if self.lock.v < 1.0 {
            s.px(b.lock, HI, rect(0, lock_y, WI, HI), 0, 255, 0);
        }
        let mut line = [0u32; W];
        let mut tmp = [0u32; W];
        for y in 0..H {
            // built in cached memory: the panel's is slow to read
            s.row(y as i32, &mut line, &mut tmp, smooth);
            rows::copy(&mut out[y * W..(y + 1) * W], &line);
        }
    }
}

// ---------------------------------------------------------------- pictures

fn cc_app(k: usize) -> Rect {
    rect(CC_APPS.x + 38 + k as i32 * 236, CC_APPS.y + 37, ICON, ICON)
}

fn cc_hit(x: i32, y: i32) -> u8 {
    if CC_L.has(x, y) {
        return 1 + (x >= CC_L.cx()) as u8 + 2 * (y >= CC_L.cy()) as u8;
    }
    if let Some(k) = (0..4).find(|&k| cc_app(k).grow(20).has(x, y)) {
        return 10 + k as u8;
    }
    [(CC_R, 5), (CC_LOCK, 20), (CC_BOOT, 21), (CC_OFF, 22)].iter().find(|r| r.0.has(x, y)).map_or(0, |r| r.1)
}

fn label_w(i: usize) -> i32 {
    gfx::text_w(Font::Bold, app_name(i)) + 150
}

/// Name plates for the app switcher, once per start.
pub fn draw_labels(aux: &mut [u32]) {
    for i in 0..NAPPS {
        let y = (BN_H + i * LBL_H) as i32;
        let r = rect(0, y, label_w(i), LBL_H as i32);
        let cv = &mut Canvas { px: &mut *aux, clip: r };
        cv.fill(r, 0xff26262e);
        cv.icon_at(i, rect(20, y + 14, 60, 60));
        cv.text(Font::Bold, 100, y + 13, app_name(i), WHITE);
    }
}

fn note_text(cv: &mut Canvas, r: Rect, app: usize, kind: i32, ink: u32) {
    cv.icon_at(app, rect(r.x + 40, r.y + 45, 140, 140));
    cv.text(Font::Bold, r.x + 220, r.y + 50, app_name(app), ink);
    let t = match kind {
        1 => "Время вышло",
        2 => "Программа закрылась из-за ошибки",
        3 => "Снимок экрана сохранён",
        4 => "Напоминание",
        _ => "Уведомление",
    };
    cv.text(Font::Body, r.x + 220, r.y + 118, t, ink);
}

/// Blurred, darkened copy of a picture (system glass).
fn glass(src: &[u32], out: &mut [u32]) {
    let [a, t] = unsafe { &mut *LOW.0.get() };
    for y in 0..LH {
        for x in 0..LW {
            let at = |dx: usize, dy: usize| src[(y * 8 + dy) * W + x * 8 + dx];
            let q = [at(1, 1), at(5, 2), at(2, 5), at(6, 6)];
            let rb: u32 = q.iter().map(|c| (c & 0xff00ff) >> 2 & 0x3f003f).sum();
            let g: u32 = q.iter().map(|c| (c & 0xff00) >> 2 & 0x3f00).sum();
            a[y * LW + x] = rb | g;
        }
    }
    for _ in 0..2 {
        blur(a, t, LW, LH);
        blur(t, a, LH, LW);
    }
    glass_again(out);
}

/// Box blur over 9 along the rows; the result is transposed.
fn blur(a: &[u32], out: &mut [u32], w: usize, h: usize) {
    const R: i32 = 4;
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        let at = |x: i32| row[x.clamp(0, w as i32 - 1) as usize];
        let (mut r, mut g, mut b) = (0, 0, 0);
        for x in -R..=R {
            let c = at(x);
            r += c >> 16 & 255;
            g += c >> 8 & 255;
            b += c & 255;
        }
        for x in 0..w as i32 {
            out[x as usize * h + y] = (r / 9) << 16 | (g / 9) << 8 | b / 9;
            let (i, o) = (at(x + R + 1), at(x - R));
            r = r + (i >> 16 & 255) - (o >> 16 & 255);
            g = g + (i >> 8 & 255) - (o >> 8 & 255);
            b = b + (i & 255) - (o & 255);
        }
    }
}

/// Enlarge the small blurred picture again.
fn glass_again(out: &mut [u32]) {
    let a = unsafe { &(*LOW.0.get())[0] };
    for y in 0..H {
        let (y0, fy) = (y / 8, (y % 8) as u32);
        let y1 = (y0 + 1).min(LH - 1);
        let row = &mut out[y * W..(y + 1) * W];
        let col = |x: usize| {
            let (p, q) = (a[y0 * LW + x], a[y1 * LW + x]);
            [16, 8, 0].map(|s| (p >> s & 255) * (8 - fy) + (q >> s & 255) * fy)
        };
        let mut c0 = col(0);
        for x in 0..LW {
            let c1 = col((x + 1).min(LW - 1));
            for k in 0..8u32 {
                // 0.62 of the brightness
                let v = |i: usize| (c0[i] * (8 - k) + c1[i] * k) * 159 / 64;
                row[x * 8 + k as usize] = gfx::dither((x * 8) as i32 + k as i32, y as i32, v(0), v(1), v(2));
            }
            c0 = c1;
        }
    }
}

/// The settings app, which also holds the first-start assistant.
const SETTINGS: usize = 11;
const STORE: usize = 15;

/// Passcode keys on the lock screen: 1..9, cancel, 0, delete.
fn code_at(k: usize) -> Rect {
    rect(150 + (k as i32 % 3) * 290, 800 + (k as i32 / 3) * 260, 200, 200)
}
