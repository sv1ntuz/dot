//! Drawing and logic of the apps and the home screen, at the panel's own 1080x2392
//! (3x, 360x797 pt). Each process holds one `Ui` showing one screen.
//!
//! Hardware-free: the phone (user/) and the PC simulator (sim/) both drive it with
//! `touch()`/`key()` and `tick()`; `draw()` repaints what the canvas clip covers.
//! Follows Apple's "Designing for iOS": large titles, 44 pt targets, controls within
//! reach of the thumb, system gestures instead of buttons, light and dark appearance.

pub mod gfx;
mod apps;
mod calc;
mod games;
pub mod glass;
mod phone;
mod scroll;
pub mod view;
pub mod pkg;
pub mod bar;
mod setup;
pub mod time;

use crate::sfmt;
use glass::{Below, Glass};
use gfx::{rect, Canvas, Font, Rect, ICON, WALLS};

use crate::proto::{HAP_CLICK, HAP_LIGHT, HAP_LONG};
pub use crate::proto::{Key, NAPPS, NBUILT, Prefs, Pt, Touches, H, PREFS_MAGIC, W};
const WI: i32 = W as i32;
const HI: i32 = H as i32;

const M: i32 = 48; // side margin
const BAR: i32 = 120; // status bar: clears the camera hole
const TOP: i32 = 300; // app content starts
const BOT: i32 = HI - 60; // home indicator below
const CW: i32 = WI - 2 * M;

pub trait Host {
    fn now_ms(&self) -> u64;
    /// Frame the 120 Hz panel is at
    fn frame(&self) -> u32;
    /// (host connected, short state text)
    fn usb(&self) -> (bool, &'static str);
    /// Call `f` with the last `n` log lines, oldest first.
    fn log_tail(&self, n: usize, f: &mut dyn FnMut(&str));
    /// "About" rows: (label, value).
    fn about(&self, f: &mut dyn FnMut(&str, &str));
    /// Threads: (name, state, load per mille, run ms)
    fn tasks(&self, f: &mut dyn FnMut(&str, &str, u32, u64));
    /// Touch controller: (working, reports with fingers, bad frames, read time us)
    fn touch(&self) -> (bool, u32, u32, u32);
    fn open(&mut self, app: usize);
    fn save_prefs(&mut self, p: Prefs);
    /// Unix time in ms at uptime 0
    fn set_clock(&mut self, at_boot: i64);
    fn notify(&mut self, kind: i32);
    /// The app's own small file: best scores and the like.
    fn save(&mut self, v: [i32; 8]);
    fn reboot(&mut self);
    fn power_off(&mut self);
    /// Percent, below 0 = unknown.
    fn battery(&self) -> i32;
    /// Rights of an installed program; remove it.
    fn grant(&mut self, slot: usize, rights: u32);
    fn uninstall(&mut self, slot: usize);
    /// Erase settings and files, then restart into the first-start assistant.
    fn factory_reset(&mut self);
    fn haptic(&mut self, kind: usize);
    /// Screenshot in slot `i`, SHOT_W * SHOT_H
    fn shot(&self, i: usize, f: &mut dyn FnMut(&[u32]));
}

#[derive(Clone, Copy)]
struct Theme {
    bg: u32,
    card: u32,
    card2: u32,
    fg: u32,
    dim: u32,
}

const DARK: Theme = Theme { bg: 0xff000000, card: 0xff1c1c1e, card2: 0xff3a3a3c, fg: 0xffffffff, dim: 0xffaeaeb2 };
const LIGHT: Theme = Theme { bg: 0xfff2f2f7, card: 0xffffffff, card2: 0xffe5e5ea, fg: 0xff000000, dim: 0xff6c6c70 };
const WHITE: u32 = 0xffffffff;
const BLACK: u32 = 0xff000000;
const RED: u32 = 0xffff4245;

/// Apple's system colours: red, orange, green, blue, purple, pink.
/// (light, dark, light with increased contrast: for text)
pub const SYSTEM: [(u32, u32, u32); 6] = [
    (0xffff383c, 0xffff4245, 0xffe9152d),
    (0xffff8d28, 0xffff9230, 0xffc55300),
    (0xff34c759, 0xff30d158, 0xff008932),
    (0xff0088ff, 0xff0091ff, 0xff1e6ef4),
    (0xffcb30e0, 0xffdb34f2, 0xffb02fc2),
    (0xffff2d55, 0xffff375f, 0xffe7124d),
];

pub fn accent(i: usize, dark: bool) -> u32 {
    let c = SYSTEM[i.min(5)];
    if dark { c.1 } else { c.0 }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scr {
    Home,
    Calendar,
    Timer,
    Stopwatch,
    Calc,
    Paint,
    Snake,
    Bricks,
    Test,
    Log,
    Tasks,
    About,
    Settings,
    Phone,
    Messages,
    Safari,
    Store,
    Camera,
    Photos,
}

/// All apps; the order is the order of src/ui/icons.bin.
pub const APPS: [(&str, Scr); 18] = [
    ("Календарь", Scr::Calendar),
    ("Таймер", Scr::Timer),
    ("Секундомер", Scr::Stopwatch),
    ("Калькулятор", Scr::Calc),
    ("Рисование", Scr::Paint),
    ("Змейка", Scr::Snake),
    ("Кирпичи", Scr::Bricks),
    ("Сервис", Scr::Test),
    ("Журнал", Scr::Log),
    ("Задачи", Scr::Tasks),
    ("О системе", Scr::About),
    ("Настройки", Scr::Settings),
    ("Телефон", Scr::Phone),
    ("Сообщения", Scr::Messages),
    ("Safari", Scr::Safari),
    ("App Store", Scr::Store),
    ("Камера", Scr::Camera),
    ("Фото", Scr::Photos),
];

pub fn app_name(i: usize) -> &'static str {
    match pkg::of(i) {
        Some(p) => p.name(),
        None => APPS.get(i).map_or("Программа", |a| a.0),
    }
}

/// Always on the home screen; the others are added in the App Store (Prefs[6]).
pub const FIXED: i32 = 0x3f << 12 | 1 << 11;

struct Gesture {
    on: bool,
    id: u8,
    x0: i32,
    y0: i32,
    x: i32,
    y: i32,
    at: u64,
    moved: bool,
}

pub struct Ui {
    scr: Scr,
    damage: Rect,
    wall_stale: bool,
    prefs_dirty: bool,
    clock_dirty: bool,
    active: bool,
    press: Option<u16>,
    g: Gesture,
    prev: Touches,
    pg: Rect, // damage of a scrolling page, in its own coordinates
    page_h: i32,
    sc: scroll::Scroll,
    tabs: scroll::Tabs,
    frame: u32,
    last_tick: u64,
    last_sec: u64,
    last_min: i64,
    dark: bool,
    reduce: bool, // less motion
    buzz: bool,
    apps: i32,  // added to the home screen
    set: bool,  // the first-start assistant was finished
    code: u16,  // passcode + 1, 0 = none
    step: u8,
    typed: u16,
    ntyped: u8,
    shots: i32, // screenshots taken
    accent: usize,
    wall: usize,
    /// (unix ms at `mono`, mono ms) once the time is known
    clock: Option<(i64, u64)>,
    tz_min: i32,
    confirm: u16,
    alarm: bool,
    saved: [u32; 2],
    rng: u32,
    a: apps::Apps,
    p: phone::Phone,
    c: calc::Calc,
    snake: games::Snake,
    br: games::Bricks,
}

impl Ui {
    pub const fn new(scr: Scr) -> Self {
        Self {
            scr,
            damage: Rect::ALL,
            wall_stale: true,
            prefs_dirty: false,
            clock_dirty: false,
            active: false,
            press: None,
            g: Gesture { on: false, id: 0, x0: 0, y0: 0, x: 0, y: 0, at: 0, moved: false },
            prev: Touches::NONE,
            pg: rect(0, 0, 0, 0),
            page_h: if matches!(scr, Scr::Settings) { apps::PAGE_H } else { HI },
            sc: scroll::Scroll::new(),
            tabs: scroll::Tabs::new(),
            frame: 0,
            last_tick: 0,
            last_sec: 0,
            last_min: -1,
            dark: true,
            reduce: false,
            buzz: true,
            apps: 0,
            set: false,
            code: 0,
            step: 0,
            typed: 0,
            ntyped: 0,
            shots: 0,
            accent: 3,
            wall: 0,
            clock: None,
            tz_min: 240, // Tbilisi
            confirm: 0,
            alarm: false,
            saved: [0; 2],
            rng: 0x2545_f491,
            a: apps::Apps::new(),
            p: phone::Phone::new(),
            c: calc::Calc::new(),
            snake: games::Snake::new(),
            br: games::Bricks::new(),
        }
    }

    // ------------------------------------------------------------ for the driver

    pub fn take_damage(&mut self) -> Rect {
        core::mem::replace(&mut self.damage, rect(0, 0, 0, 0)).and(Rect::ALL)
    }

    /// Draw everything again.
    pub fn redraw(&mut self) {
        self.all();
    }

    fn take_page(&mut self) -> Rect {
        core::mem::replace(&mut self.pg, rect(0, 0, 0, 0))
    }

    /// Moving by itself or under a finger: draw once per frame of the panel.
    pub fn flying(&self) -> bool {
        self.scrolls() && (self.sc.busy() || self.sc.px() < 0 || self.sc.px() > self.scroll_max() || self.tabs.busy() || self.g.on && self.g.moved)
    }

    fn scroll_max(&self) -> i32 {
        self.page_h - HI
    }

    /// Wallpaper to render into the background buffer, if it changed.
    pub fn take_wall(&mut self) -> Option<usize> {
        core::mem::take(&mut self.wall_stale).then_some(self.wall)
    }

    /// How long until something changes by itself (ms).
    pub fn pace(&self, now: u64) -> u64 {
        if self.alarm && self.active {
            return 16;
        }
        if !self.active {
            return self.a.timer_left_ms(now).unwrap_or(60_000).min(60_000);
        }
        let sec = 1001 - now % 1000;
        match self.scr {
            _ if self.flying() => 1,
            Scr::Bricks if self.br.moving() => 6,
            Scr::Snake => 12,
            Scr::Stopwatch if self.a.sw_running() => 16,
            Scr::Timer if self.a.timer_running() => 33,
            _ => sec,
        }
    }

    /// On screen (true) or in the background.
    pub fn set_active(&mut self, on: bool, now: u64) {
        self.active = on;
        self.g.on = false;
        self.press = None;
        self.sc.stop();
        self.sc.settle(self.scroll_max());
        self.tabs.held = None;
        self.prev = Touches::NONE;
        if on {
            self.confirm = 0;
            let seed = self.rand();
            match self.scr {
                Scr::Calendar => self.a.cal_reset(self.local(now)),
                Scr::Snake => self.snake.open(seed, now),
                Scr::Bricks => self.br.open(seed, now),
                _ => {}
            }
        } else {
            self.snake.paused |= self.snake.alive;
            self.br.rest();
        }
        self.all();
    }

    pub fn set_prefs(&mut self, p: &Prefs) {
        if p[0] != PREFS_MAGIC {
            return;
        }
        self.dark = p[1] != 0;
        self.accent = (p[2] as usize).min(SYSTEM.len() - 1);
        let w = (p[3] as usize).min(WALLS.len() - 1);
        self.wall_stale |= w != self.wall;
        self.wall = w;
        self.tz_min = p[4].clamp(-720, 840);
        self.reduce = p[5] & 1 != 0;
        self.buzz = p[5] & 2 == 0;
        self.set = p[5] & 4 != 0;
        self.code = (p[5] >> 8 & 0x3fff) as u16;
        self.apps = p[6];
        if self.scr == Scr::Store {
            self.page_h = phone::store_height();
            self.sc.settle(self.scroll_max());
        }
        self.shots = p[7];
        self.last_min = -1;
        self.all();
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// The drawing from last time was loaded.
    pub fn keep_paper(&mut self) {
        self.a.fresh_paper = false;
    }

    pub fn paper_used(&self) -> bool {
        !self.a.fresh_paper
    }

    pub fn prefs(&self) -> Prefs {
        [PREFS_MAGIC, self.dark as i32, self.accent as i32, self.wall as i32, self.tz_min, self.reduce as i32 | (!self.buzz as i32) << 1 | (self.set as i32) << 2 | (self.code as i32) << 8, self.apps, self.shots]
    }

    pub fn set_clock(&mut self, at_boot: i64) {
        self.clock = (at_boot != 0).then_some((at_boot, 0));
        self.last_min = -1;
        self.all();
    }

    pub fn load(&mut self, v: [i32; 8]) {
        self.snake.best = v[0] as u32;
        self.br.best = v[1] as u32;
        self.saved = [self.snake.best, self.br.best];
    }

    pub fn where_(&self) -> &'static str {
        APPS.iter().find(|a| a.1 == self.scr).map_or("home", |a| a.0)
    }

    // ------------------------------------------------------------ helpers

    fn hurt(&mut self, r: Rect) {
        self.damage = self.damage.or(r);
        if self.scrolls() {
            self.pg = self.pg.or(rect(r.x, r.y + self.sc.px(), r.w, r.h));
        }
    }

    /// Something above the page changed, or the page only moved.
    fn hurt_over(&mut self, r: Rect) {
        self.damage = self.damage.or(r);
    }

    fn all(&mut self) {
        self.damage = Rect::ALL;
        self.pg = rect(0, 0, WI, self.page_h);
    }

    fn body(&mut self) {
        if self.scrolls() {
            return self.all();
        }
        self.hurt(rect(0, TOP - 20, WI, HI - TOP + 20));
    }

    fn th(&self) -> Theme {
        if self.dark { DARK } else { LIGHT }
    }

    fn acc(&self) -> u32 {
        accent(self.accent, self.dark)
    }

    /// Accent colour for text and thin lines.
    fn acc_ink(&self) -> u32 {
        if self.dark { self.acc() } else { SYSTEM[self.accent].2 }
    }

    fn red_ink(&self) -> u32 {
        if self.dark { SYSTEM[0].1 } else { SYSTEM[0].2 }
    }

    fn unix(&self, now: u64) -> Option<i64> {
        let (base, at) = self.clock?;
        Some((base + now.saturating_sub(at) as i64).div_euclid(1000))
    }

    fn local(&self, now: u64) -> Option<time::Dt> {
        Some(time::from_unix(self.unix(now)? + self.tz_min as i64 * 60))
    }

    fn rand(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    // ------------------------------------------------------------ input

    pub fn key(&mut self, k: Key, _host: &mut dyn Host) {
        if self.alarm {
            self.alarm = false;
            self.all();
            return;
        }
        match k {
            Key::Ok | Key::Back => {}
            Key::Up | Key::Down => {
                let d = if k == Key::Up { -1 } else { 1 };
                if self.scroll_max() > 0 {
                    self.sc.fling(d as f32 * 2600.0);
                }
            }
        }
    }

    pub fn touch(&mut self, t: Touches, paint: &mut [u32], host: &mut dyn Host) {
        let now = host.now_ms();
        self.rng ^= (now as u32).wrapping_mul(0x9e37_79b9) | 1;
        if self.rng == 0 {
            self.rng = 1;
        }
        if self.alarm {
            if self.prev.n == 0 && t.n > 0 {
                self.alarm = false;
                self.all();
            }
            self.prev = t;
            return;
        }
        if let Some(id) = self.tabs.held {
            match t.find(id) {
                Some(p) => self.tab_drag(p.x, host),
                None => {
                    self.tabs.held = None;
                    self.tabs.to = self.tabs.at() as f32;
                    let to = apps::SECTIONS[self.tabs.at()].min(self.scroll_max());
                    self.sc.jump(to as f32);
                }
            }
        } else if self.scr == Scr::Settings && self.set && self.prev.n == 0 && t.n > 0 && view::TABS.has(t.p[0].x, t.p[0].y) {
            self.sc.stop();
            self.tabs.held = Some(t.p[0].id);
            self.tab_drag(t.p[0].x, host);
        } else if self.g.on {
            match t.find(self.g.id) {
                Some(p) => self.moved(p, now),
                None => self.up(now, host),
            }
        } else if let Some(&p) = t.list().first() {
            if self.prev.n == 0 {
                self.down(p, now);
            }
        }
        match self.scr {
            Scr::Paint => self.paint_touch(&t, paint, now),
            Scr::Test => self.test_touch(&t),
            _ => {}
        }
        self.prev = t;
    }

    fn tab_drag(&mut self, x: i32, host: &mut dyn Host) {
        let was = self.tabs.at();
        let x = (x - view::TABS.x - 12) as f32 / view::TAB_W as f32 - 0.5;
        self.tabs.to = x.clamp(-0.1, 3.1);
        if self.tabs.at() != was {
            host.haptic(HAP_LIGHT);
        }
    }

    fn down(&mut self, p: Pt, now: u64) {
        self.g = Gesture { on: true, id: p.id, x0: p.x, y0: p.y, x: p.x, y: p.y, at: now, moved: false };
        let coasting = self.sc.busy();
        if self.scrolls() {
            self.sc.stop();
        }
        if !coasting {
            self.press = self.hit(p.x, p.y);
            self.hurt_press();
            if self.scr == Scr::Bricks {
                self.br.steer(p.x);
            }
        }
    }

    fn moved(&mut self, p: Pt, now: u64) {
        let (dx, dy) = (p.x - self.g.x, p.y - self.g.y);
        if dx == 0 && dy == 0 {
            return;
        }
        let (tx, ty) = (p.x - self.g.x0, p.y - self.g.y0);
        let was = self.g.moved;
        if tx * tx + ty * ty > 26 * 26 {
            self.g.moved = true;
        }
        self.g.x = p.x;
        self.g.y = p.y;
        self.g.at = now;
        if self.g.moved && !was && self.press.is_some() {
            self.hurt_press();
            self.press = None;
        }
        match self.scr {
            Scr::Snake if tx.abs().max(ty.abs()) > 55 => {
                let d = if tx.abs() > ty.abs() { if tx > 0 { 0 } else { 2 } } else if ty > 0 { 1 } else { 3 };
                self.snake.turn(d);
                self.g.x0 = p.x;
                self.g.y0 = p.y;
            }
            Scr::Bricks => self.br.steer(p.x),
            Scr::Log | Scr::Settings | Scr::Store if self.g.moved && self.scrolls() => {
                let max = self.scroll_max();
                if !was {
                    self.sc.grab(now, p.y, max);
                }
                self.sc.pull(now, p.y, max);
                self.hurt_over(Rect::ALL);
            }
            _ => {}
        }
    }

    fn up(&mut self, now: u64, host: &mut dyn Host) {
        self.g.on = false;
        let (tx, ty) = (self.g.x - self.g.x0, self.g.y - self.g.y0);
        if self.scrolls() {
            if self.g.moved {
                self.sc.release(now);
            } else {
                self.sc.fling(0.0); // springs back if it was caught beyond an end
            }
        }
        if self.scr == Scr::Calendar && self.g.moved && tx.abs() > 150 && tx.abs() > ty.abs() {
            self.a.cal_step(if tx > 0 { -1 } else { 1 });
            self.body();
        }
        self.hurt_press();
        if let Some(id) = self.press.take() {
            self.click(id, now, host);
        }
    }

    fn hurt_press(&mut self) {
        if let Some(id) = self.press {
            let mut r = rect(0, 0, 0, 0);
            self.layout(&mut |i, q| {
                if i == id {
                    r = q
                }
            });
            self.hurt(r.grow(8));
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<u16> {
        let mut found = None;
        self.layout(&mut |i, r| {
            if r.has(x, y) {
                found = Some(i)
            }
        });
        found
    }

    // ------------------------------------------------------------ widgets of each screen

    /// More than three rows of icons: they take the place of the widgets.
    fn crowded(apps: i32) -> bool {
        let grid = (FIXED | apps | pkg::mask()) & ((1 << NAPPS) - 1);
        DOCK_APPS.iter().fold(grid, |g, &d| g & !(1 << d)).count_ones() > 12
    }

    /// Where an app's icon is: four in the dock, the rest in the grid. `apps`: Prefs[6].
    pub fn app_rect(i: usize, apps: i32) -> Option<Rect> {
        let cw = CW / 4;
        let apps = apps | pkg::mask();
        let (c, y) = match DOCK_APPS.iter().position(|&d| d == i) {
            Some(k) => (k as i32, DOCK.y + (DOCK.h - ICON) / 2),
            None => {
                let grid = |k: &usize| (FIXED | apps) >> k & 1 != 0 && !DOCK_APPS.contains(k);
                if !grid(&i) {
                    return None;
                }
                // the phone's own apps first
                let first = |k: usize| if FIXED >> k & 1 != 0 { k } else { k + 100 };
                let k = (0..NAPPS).filter(|&k| grid(&k) && first(k) < first(i)).count() as i32;
                (k % 4, if Self::crowded(apps) { HOME_L.y } else { 1150 } + k / 4 * 270)
            }
        };
        Some(rect(M + c * cw + (cw - ICON) / 2, y, ICON, ICON))
    }

    fn layout(&self, f: &mut dyn FnMut(u16, Rect)) {
        if self.scr == Scr::Home {
            for i in 0..NAPPS {
                if let Some(r) = Self::app_rect(i, self.apps) {
                    f(100 + i as u16, r.grow(24));
                }
            }
            if Self::crowded(self.apps) {
                return;
            }
            if self.apps & 1 != 0 {
                f(90, HOME_L);
            }
            if self.apps >> 9 & 1 != 0 {
                f(91, HOME_R);
            }
            return;
        }
        if self.in_setup() {
            return self.setup_layout(f);
        }
        self.app_layout(f);
        self.phone_layout(f);
    }

    fn click(&mut self, id: u16, now: u64, host: &mut dyn Host) {
        if self.scr == Scr::Home {
            self.all();
            host.open(match id {
                90 => 0,
                91 => 9,
                _ => (id - 100) as usize,
            });
        } else if self.in_setup() {
            self.setup_click(id, now, host);
        } else {
            self.app_click(id, now, host);
            self.phone_click(id, host);
        }
    }

    // ------------------------------------------------------------ time

    pub fn tick(&mut self, host: &mut dyn Host) {
        let now = host.now_ms();
        let dt = now.saturating_sub(self.last_tick).min(50) as i32;
        self.last_tick = now;
        let n = host.frame().wrapping_sub(self.frame).clamp(1, 4);
        if self.scrolls() && host.frame() != self.frame {
            let (y, x, l) = (self.sc.px(), self.tabs.x, self.tabs.lift);
            let max = self.scroll_max();
            if self.sc.step(if self.active { n } else { 0 }, max) {
                host.haptic(HAP_LIGHT);
            }
            if self.scr == Scr::Settings {
                if self.tabs.held.is_none() && !self.sc.jumping() {
                    let y = self.sc.px();
                    let k = if y >= max - 4 { 3 } else { (0..4).rev().find(|&k| y + 300 >= apps::SECTIONS[k]).unwrap_or(0) };
                    self.tabs.to = k as f32;
                }
                self.tabs.step(n);
                if x != self.tabs.x || l != self.tabs.lift {
                    self.hurt_over(view::TABS.grow(48));
                }
            }
            if y != self.sc.px() {
                self.hurt_over(Rect::ALL);
            }
        }
        self.frame = host.frame();
        if core::mem::take(&mut self.prefs_dirty) {
            host.save_prefs(self.prefs());
        }
        if core::mem::take(&mut self.clock_dirty) {
            host.set_clock(self.clock.map_or(0, |c| c.0 - c.1 as i64));
        }
        let best = [self.snake.best, self.br.best];
        if best != self.saved {
            self.saved = best;
            host.save([best[0] as i32, best[1] as i32, 0, 0, 0, 0, 0, 0]);
        }
        if self.a.timer_fired(now) {
            self.alarm = self.active;
            host.haptic(HAP_LONG);
            if !self.active {
                host.notify(1);
            }
            self.all();
        }
        if self.alarm {
            self.all();
            if now / 1000 != self.last_sec {
                host.haptic(HAP_LONG);
            }
        }
        let sec = now / 1000;
        if sec != self.last_sec {
            self.last_sec = sec;
            self.hurt_over(rect(0, 0, WI, BAR));
            let m = self.unix(now).map_or(-1, |u| u / 60);
            match self.scr {
                Scr::Home => {
                    self.hurt(HOME_R);
                    if m != self.last_min {
                        self.last_min = m;
                        self.all();
                    }
                }
                Scr::Tasks | Scr::About => self.body(),
                Scr::Settings if m != self.last_min => {
                    self.last_min = m;
                    self.body();
                }
                Scr::Log if !self.flying() => {
                    let end = self.sc.px() >= self.scroll_max();
                    self.page_h = self.log_height(host);
                    if end {
                        self.sc.pos = self.scroll_max() as f32;
                    }
                    self.body();
                }
                Scr::Test => self.hurt(rect(0, 1340, WI, HI - 1340)),
                _ => {}
            }
        }
        match self.scr {
            Scr::Timer if self.a.timer_running() => self.hurt(rect(100, 380, 880, 880)),
            Scr::Stopwatch if self.a.sw_running() => self.hurt(rect(0, 420, WI, 240)),
            Scr::Snake if self.active => {
                if self.snake.step(now) {
                    self.body()
                }
            }
            Scr::Bricks if self.active => {
                let r = self.br.step(now, dt);
                self.hurt(r)
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ drawing

    pub fn draw(&self, cv: &mut Canvas, wall: &[u32], paint: &[u32], host: &dyn Host) {
        let now = host.now_ms();
        let local = self.local(now);
        let th = self.th();
        if self.alarm {
            // the accent breathes: 0..255..0 every 1.2 s
            let p = (now % 1200) as i32;
            let k = (600 - (p - 600).abs()) as u32 * 255 / 600;
            cv.fill(cv.clip, gfx::mix(BLACK, self.acc(), 90 + k * 165 / 255));
            cv.text_c(Font::Title, WI / 2, 800, "Таймер", WHITE);
            cv.text_c(Font::Num, WI / 2, 920, "00:00", WHITE);
            cv.text_c(Font::Body, WI / 2, 1240, "Коснитесь экрана", WHITE);
            return;
        }
        if self.in_setup() {
            cv.fill(cv.clip, th.bg);
            self.setup_draw(cv, now);
        } else if self.scr == Scr::Home {
            cv.blit(wall);
            self.draw_home(cv, wall, local, host);
        } else {
            cv.fill(cv.clip, th.bg);
            let clip = cv.clip;
            cv.clip = clip.and(rect(0, TOP - 20, WI, HI));
            self.app_draw(cv, now, paint, host);
            self.phone_draw(cv, host);
            cv.clip = clip;
            cv.text(Font::Large, M, 158, self.where_(), th.fg);
            self.header_extra(cv);
        }
        let ink = if self.scr == Scr::Home && !WALLS[self.wall].light { WHITE } else if self.scr == Scr::Home { BLACK } else { th.fg };
        self.status(cv, ink, host);
    }

    fn draw_home(&self, cv: &mut Canvas, wall: &[u32], local: Option<time::Dt>, host: &dyn Host) {
        let light = WALLS[self.wall].light;
        let ink = if light { 0xff15151a } else { WHITE };
        let (t, d) = match local {
            Some(t) => (
                sfmt!(8, "{}:{:02}", t.hour, t.min),
                sfmt!(80, "{}, {} {}", time::WDAYS[t.wday as usize], t.day, time::MONTHS_GEN[t.month as usize - 1]),
            ),
            None => (sfmt!(8, "--:--"), sfmt!(80, "время не задано")),
        };
        let below = Below { px: wall, dy: 0 };
        cv.glass_text(below, Font::Clock, WI / 2, 180, t.as_str(), if light { ink } else { WHITE }, if light { 165 } else { 150 });
        cv.text_c(Font::Bold, WI / 2, 560, d.as_str(), ink);

        // Liquid Glass over the wallpaper
        let glass = |cv: &mut Canvas, r: Rect, p: bool| {
            let mut g = Glass::new(r, if light { WHITE } else { BLACK }, if p { 110 } else { 52 });
            (g.rad, g.frost) = (84, false);
            cv.glass(below, &g);
        };
        if !Self::crowded(self.apps) {
        glass(cv, HOME_L, self.press == Some(90));
        glass(cv, HOME_R, self.press == Some(91));
        let dim = gfx::mix(ink, if light { WHITE } else { BLACK }, 90);
        if let Some(t) = local {
            cv.text(Font::Bold, HOME_L.x + 44, HOME_L.y + 36, time::MONTHS[t.month as usize - 1], if light { SYSTEM[self.accent].2 } else { SYSTEM[self.accent].1 });
            let s = sfmt!(4, "{}", t.day);
            cv.text(Font::Num, HOME_L.x + 36, HOME_L.y + 84, s.as_str(), ink);
            let left = time::month_days(t.year, t.month) - t.day;
            let s = sfmt!(64, "до конца месяца {}", left);
            cv.text(Font::Small, HOME_L.x + 44, HOME_L.y + 274, s.as_str(), dim);
        } else {
            cv.text(Font::Bold, HOME_L.x + 44, HOME_L.y + 36, "Календарь", self.acc());
        }
        let mut idle = 1000;
        host.tasks(&mut |n, _, load, _| {
            if n == "idle" {
                idle = load.min(1000)
            }
        });
        let used = 1000 - idle;
        cv.ring(HOME_R.x + 120, HOME_R.y + 140, 84, 20, used * 65536 / 1000, self.acc(), if light { 0xffd8d8e0 } else { 0xff3a3a46 });
        let s = sfmt!(8, "{}%", used / 10);
        cv.text_c(Font::Bold, HOME_R.x + 120, HOME_R.y + 112, s.as_str(), ink);
        cv.text(Font::Small, HOME_R.x + 232, HOME_R.y + 92, "Процессор", ink);
        let up = host.now_ms() / 1000;
        let s = sfmt!(48, "{}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60);
        cv.text(Font::Small, HOME_R.x + 232, HOME_R.y + 146, s.as_str(), dim);
        cv.text(Font::Small, HOME_R.x + 44, HOME_R.y + 274, host.usb().1, dim);
        }

        let mut g = Glass::new(DOCK, WHITE, if light { 80 } else { 22 });
        (g.rad, g.frost) = (110, false);
        cv.glass(below, &g);
        for i in 0..NAPPS {
            let name = app_name(i);
            let Some(r) = Self::app_rect(i, self.apps) else { continue };
            cv.icon(i, r.x, r.y, self.press == Some(100 + i as u16));
            if DOCK_APPS.contains(&i) {
                continue;
            }
            cv.text_c(Font::Small, r.cx(), r.y + ICON + 14, name, ink);
        }
    }
}

/// The four most used apps, always under the thumb.
const DOCK_APPS: [usize; 4] = [12, 14, 13, 16];
const DOCK: Rect = rect(36, HI - 306, WI - 72, 256);
const HOME_L: Rect = rect(M, 730, 470, 340);
const HOME_R: Rect = rect(WI - M - 490, 730, 490, 340);

/// Filled button with a centred label.
fn button(cv: &mut Canvas, r: Rect, t: &str, bg: u32, fg: u32, pressed: bool) {
    cv.rrect(r, r.h.min(r.w) / 2, if pressed { gfx::mix(bg, gfx::ink_on(bg), 50) } else { bg }, 255);
    cv.text_in(Font::Bold, r, t, fg);
}
