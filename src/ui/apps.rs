//! The apps: calendar, timer, stopwatch, calculator, paint, display test, log, tasks,
//! about, settings. Each screen has its widgets (`app_layout`), clicks and drawing.

use super::calc;
use super::gfx::{self, hsv, rect, Canvas, Font, Rect, WALLS};
use super::time::{self, Dt};
use super::{button, Host, Pt, Scr, Touches, Ui, BLACK, BOT, CW, HI, M, RED, SYSTEM, TOP, WHITE, WI};
use crate::sfmt;

const PRESETS: [u32; 6] = [1, 3, 5, 10, 15, 30];
const PAINT: Rect = rect(0, TOP, WI, 1740);
const COLORS: [u32; 9] = [
    0xff16161c, 0xffffffff, 0xffff3b30, 0xffff9500, 0xffffd60a, 0xff34c759, 0xff32ade6, 0xff5856d6, 0xffff2d92,
];
const PAPER: u32 = 0xfffaf8f4;
const LINE: i32 = 48; // log line

pub(super) const ZONES: [(i32, &str); 14] = [
    (-300, "Нью-Йорк"),
    (0, "Лондон"),
    (60, "Берлин, Варшава"),
    (120, "Киев, Рига"),
    (180, "Москва, Стамбул"),
    (210, "Тегеран"),
    (240, "Тбилиси, Ереван"),
    (300, "Ташкент"),
    (330, "Дели"),
    (360, "Омск"),
    (420, "Новосибирск"),
    (480, "Пекин"),
    (540, "Токио"),
    (600, "Сидней"),
];

pub struct Apps {
    cal: (i32, u32),
    timer_min: u32,
    timer_end: Option<u64>,
    timer_left: Option<u64>,
    sw_start: Option<u64>,
    sw_acc: u64,
    laps: [u64; 9],
    nlaps: usize,
    lap_no: usize,
    color: usize, // 9 = rainbow
    size: i32,
    pub fresh_paper: bool,
}

impl Apps {
    pub const fn new() -> Self {
        Self {
            cal: (2026, 12),
            timer_min: 5,
            timer_end: None,
            timer_left: None,
            sw_start: None,
            sw_acc: 0,
            laps: [0; 9],
            nlaps: 0,
            lap_no: 0,
            color: 9,
            size: 22,
            fresh_paper: true,
        }
    }

    pub fn cal_reset(&mut self, t: Option<Dt>) {
        if let Some(t) = t {
            self.cal = (t.year, t.month);
        }
    }

    pub fn cal_step(&mut self, d: i32) {
        let m = self.cal.0 * 12 + self.cal.1 as i32 - 1 + d;
        self.cal = (m.div_euclid(12), m.rem_euclid(12) as u32 + 1);
    }

    pub fn timer_running(&self) -> bool {
        self.timer_end.is_some()
    }

    fn timer_ms(&self, now: u64) -> u64 {
        self.timer_end.map(|e| e.saturating_sub(now)).or(self.timer_left).unwrap_or(self.timer_min as u64 * 60_000)
    }

    pub fn timer_fired(&mut self, now: u64) -> bool {
        if self.timer_end.is_some_and(|e| now >= e) {
            self.timer_end = None;
            return true;
        }
        false
    }

    pub fn timer_left_ms(&self, now: u64) -> Option<u64> {
        self.timer_end.map(|e| e.saturating_sub(now) + 1)
    }

    pub fn sw_running(&self) -> bool {
        self.sw_start.is_some()
    }

    fn sw_ms(&self, now: u64) -> u64 {
        self.sw_acc + self.sw_start.map_or(0, |s| now.saturating_sub(s))
    }
}

fn calc_key(i: usize) -> Rect {
    let (c, r) = (i as i32 % 4, i as i32 / 4);
    rect(M + c * (CW / 4) + 8, 930 + r * 274, CW / 4 - 16, 254)
}

fn chip(i: usize) -> Rect {
    rect(M + (i as i32 % 3) * (CW / 3) + 8, 1360 + (i as i32 / 3) * 150, CW / 3 - 16, 132)
}

fn swatch(i: usize) -> Rect {
    rect(M + i as i32 * (CW / 10), 2055, CW / 10, 126)
}

const T_MINUS: Rect = rect(M + 8, 1690, 200, 150);
const T_PLUS: Rect = rect(WI - M - 208, 1690, 200, 150);
const BTN_L: Rect = rect(M + 8, 1960, CW / 2 - 24, 180);
const BTN_R: Rect = rect(WI / 2 + 16, 1960, CW / 2 - 24, 180);
const SW_L: Rect = rect(M + 8, 760, CW / 2 - 24, 170);
const SW_R: Rect = rect(WI / 2 + 16, 760, CW / 2 - 24, 170);
const CAL_P: Rect = rect(M, TOP + 10, 130, 130);
const CAL_N: Rect = rect(WI - M - 130, TOP + 10, 130, 130);
const CAL_T: Rect = rect(WI / 2 - 220, 1560, 440, 140);
const P_CLEAR: Rect = rect(WI - M - 300, 146, 300, 132);
const P_LESS: Rect = rect(M, 2184, 150, 132);
const P_MORE: Rect = rect(WI - M - 150, 2184, 150, 132);
const AB_R: Rect = rect(M + 8, 1450, CW / 2 - 24, 170);
const AB_O: Rect = rect(WI / 2 + 16, 1450, CW / 2 - 24, 170);

// settings, in content coordinates (scrolled)
const S_THEME: Rect = rect(M, 0, CW, 468);
const S_ACC: Rect = rect(M, 498, CW, 270);
const S_WALL: Rect = rect(M, 798, CW, 1130);
const S_TIME: Rect = rect(M, 1958, CW, 480);
const S_POWER: Rect = rect(M, 2468, CW, 500);
const S_H: i32 = 2988;
pub const PAGE_H: i32 = TOP + 10 + S_H + 260;
/// Scroll position of each tab.
pub const SECTIONS: [i32; 4] = [0, S_WALL.y + TOP - 230, S_TIME.y + TOP - 230, S_POWER.y + TOP - 230];
const LOG_LINES: usize = 135;

fn buzz_at(i: usize) -> Rect {
    rect(M + i as i32 * (CW / 4) + 6, 1770, CW / 4 - 12, 130)
}

fn s_acc(i: usize) -> Rect {
    rect(M + 24 + i as i32 * 156, S_ACC.y + 104, 150, 150)
}
fn s_wall(i: usize) -> Rect {
    rect(M + 40 + (i as i32 % 3) * 306, S_WALL.y + 104 + (i as i32 / 3) * 510, 292, 430)
}
/// Steppers: 0/1 zone, 2/3 hours, 4/5 minutes
fn s_step(i: usize) -> Rect {
    rect(if i % 2 == 0 { WI - M - 300 } else { WI - M - 156 }, S_TIME.y + 21 + (i as i32 / 2) * 146, 132, 132)
}

impl Ui {
    fn sy(&self) -> i32 {
        TOP + 10 - self.sc.px()
    }

    pub(super) fn log_height(&self, host: &dyn Host) -> i32 {
        let mut n = 0;
        host.log_tail(LOG_LINES, &mut |_| n += 1);
        (TOP + n * LINE + 90).max(HI)
    }

    pub(super) fn app_layout(&self, f: &mut dyn FnMut(u16, Rect)) {
        match self.scr {
            Scr::Test => (0..4).for_each(|i| f(1 + i as u16, buzz_at(i))),
            Scr::Calendar => {
                f(1, CAL_P);
                f(2, CAL_N);
                f(3, CAL_T);
            }
            Scr::Timer => {
                for i in 0..PRESETS.len() {
                    f(10 + i as u16, chip(i));
                }
                f(1, T_MINUS);
                f(2, T_PLUS);
                f(3, BTN_L);
                f(4, BTN_R);
            }
            Scr::Stopwatch => {
                f(1, SW_L);
                f(2, SW_R);
            }
            Scr::Calc => {
                for i in 0..20 {
                    f(10 + i as u16, calc_key(i));
                }
            }
            Scr::Paint => {
                for i in 0..10 {
                    f(10 + i as u16, swatch(i));
                }
                f(1, P_CLEAR);
                f(2, P_LESS);
                f(3, P_MORE);
            }
            Scr::Snake | Scr::Bricks => f(1, rect(40, TOP, WI - 40, BOT - TOP)),
            Scr::About => {
                f(20, AB_R);
                f(21, AB_O);
            }
            Scr::Settings => {
                let o = self.sy();
                let view = rect(0, 180, WI, HI - 180);
                let mut g = |i: u16, r: Rect| f(i, rect(r.x, r.y + o, r.w, r.h).and(view));
                g(1, rect(M, 0, CW, 156));
                g(2, rect(M, 156, CW, 156));
                g(3, rect(M, 312, CW, 156));
                for i in 0..SYSTEM.len() {
                    g(10 + i as u16, s_acc(i));
                }
                for i in 0..WALLS.len() {
                    g(30 + i as u16, s_wall(i));
                }
                for i in 0..6 {
                    g(50 + i as u16, s_step(i));
                }
                g(20, rect(M + 24, S_POWER.y + 24, CW - 48, 130));
                g(21, rect(M + 24, S_POWER.y + 184, CW - 48, 130));
                g(22, rect(M + 24, S_POWER.y + 344, CW - 48, 130));
            }
            _ => {}
        }
    }

    pub(super) fn app_click(&mut self, id: u16, now: u64, host: &mut dyn Host) {
        self.body();
        let seed = self.rand();
        match self.scr {
            Scr::Calendar => match id {
                1 => self.a.cal_step(-1),
                2 => self.a.cal_step(1),
                _ => self.a.cal_reset(self.local(now)),
            },
            Scr::Timer => {
                let a = &mut self.a;
                let idle = a.timer_end.is_none() && a.timer_left.is_none();
                match id {
                    1 if idle => a.timer_min = a.timer_min.saturating_sub(1).max(1),
                    2 if idle => a.timer_min = (a.timer_min + 1).min(99),
                    3 => {
                        a.timer_end = None;
                        a.timer_left = None;
                    }
                    4 => {
                        if let Some(e) = a.timer_end.take() {
                            a.timer_left = Some(e.saturating_sub(now));
                        } else {
                            a.timer_end = Some(now + a.timer_ms(now));
                            a.timer_left = None;
                        }
                    }
                    10..=15 => {
                        a.timer_min = PRESETS[id as usize - 10];
                        a.timer_end = None;
                        a.timer_left = None;
                    }
                    _ => {}
                }
            }
            Scr::Stopwatch => {
                let a = &mut self.a;
                match (id, a.sw_start) {
                    (2, Some(s)) => {
                        a.sw_acc += now.saturating_sub(s);
                        a.sw_start = None;
                    }
                    (2, None) => a.sw_start = Some(now),
                    (_, Some(_)) => {
                        // newest lap first
                        let t = a.sw_ms(now);
                        a.laps.copy_within(..8, 1);
                        a.laps[0] = t;
                        a.nlaps = (a.nlaps + 1).min(9);
                        a.lap_no += 1;
                    }
                    _ => {
                        a.sw_acc = 0;
                        a.nlaps = 0;
                        a.lap_no = 0;
                    }
                }
            }
            Scr::Calc => {
              host.haptic(super::HAP_LIGHT);
              self.c.press(calc::KEYS[id as usize - 10])
            }
            Scr::Paint => match id {
                1 => {
                    self.a.fresh_paper = true;
                    self.all();
                }
                2 => self.a.size = (self.a.size * 3 / 4).max(4),
                3 => self.a.size = (self.a.size * 4 / 3 + 1).min(110),
                _ => self.a.color = id as usize - 10,
            },
            Scr::Snake => self.snake.tap(seed, now),
            Scr::Bricks => self.br.tap(seed, now),
            Scr::About => self.power(id, host),
            Scr::Settings => self.setting(id, now, host),
            Scr::Test => host.haptic(id as usize - 1),
            _ => {}
        }
    }

    /// One control of the settings, also used by the first-start assistant.
    pub(super) fn setting(&mut self, id: u16, now: u64, host: &mut dyn Host) {
              host.haptic(if id < 4 { super::HAP_CLICK } else { super::HAP_LIGHT });
              self.prefs_dirty |= matches!(id, 1..=15 | 30..=51);
              self.clock_dirty |= matches!(id, 52..=55);
              match id {
                1 => {
                    self.dark = !self.dark;
                    self.all();
                }
                2 => self.reduce = !self.reduce,
                3 => self.buzz = !self.buzz,
                10..=15 => self.accent = id as usize - 10,
                30..=35 => {
                    self.wall = id as usize - 30;
                }
                50 | 51 => {
                    let i = ZONES.iter().position(|z| z.0 >= self.tz_min).unwrap_or(0) as i32;
                    let n = ZONES.len() as i32;
                    self.tz_min = ZONES[(i + if id == 50 { -1 } else { 1 }).rem_euclid(n) as usize].0;
                }
                52..=55 => {
                    let d = [-3600, 3600, -60, 60][id as usize - 52];
                    let t = self.unix(now).unwrap_or(1798000000) + d;
                    self.clock = Some((t * 1000, now));
                }
                _ => self.power(id, host),
              }
    }

    /// Restart and power-off want a second tap.
    fn power(&mut self, id: u16, host: &mut dyn Host) {
        if self.confirm != id {
            self.confirm = id;
        } else if id == 22 {
            host.factory_reset()
        } else if id == 20 {
            host.reboot()
        } else {
            host.power_off()
        }
    }

    fn power_labels(&self) -> (&'static str, &'static str) {
        (
            if self.confirm == 20 { "Точно?" } else { "Перезагрузить" },
            if self.confirm == 21 { "Точно?" } else { "Выключить" },
        )
    }

    // ------------------------------------------------------------ live touch

    pub(super) fn paint_touch(&mut self, t: &Touches, buf: &mut [u32], now: u64) {
        self.paper(buf);
        let w = self.a.size;
        for p in t.list() {
            let q = self.prev.find(p.id).unwrap_or(*p);
            if !PAINT.has(q.x, q.y) {
                continue;
            }
            let c = match self.a.color {
                9 => hsv((now / 2) as u32 + p.id as u32 * 300, 220, 255),
                i => COLORS[i],
            };
            let mut cv = Canvas { px: &mut *buf, clip: PAINT };
            cv.line(q.x, q.y, p.x, p.y, w, c);
            let r = rect(q.x.min(p.x), q.y.min(p.y), (q.x - p.x).abs() + 1, (q.y - p.y).abs() + 1).grow(w);
            self.hurt(r.and(PAINT));
        }
    }

    /// Blank sheet on first use and after "Очистить".
    fn paper(&mut self, buf: &mut [u32]) {
        if core::mem::take(&mut self.a.fresh_paper) {
            Canvas { px: buf, clip: PAINT }.fill(PAINT, PAPER);
            self.hurt(PAINT);
        }
    }

    pub(super) fn test_touch(&mut self, t: &Touches) {
        for p in self.prev.p[..self.prev.n].iter().chain(t.list()) {
            self.damage = self.damage.or(rect(p.x, p.y, 1, 1).grow(130));
        }
        self.hurt(rect(0, 1340, WI, 420));
    }

    // ------------------------------------------------------------ drawing

    pub(super) fn app_draw(&self, cv: &mut Canvas, now: u64, paint: &[u32], host: &dyn Host) {
        let th = self.th();
        let acc = self.acc();
        let on = |id: u16| self.press == Some(id);
        let row = |i: i32| rect(M, TOP + 10 + i * 156, CW, 140);
        match self.scr {
            Scr::Calendar => {
                let (y, m) = self.a.cal;
                let s = sfmt!(40, "{} {}", time::MONTHS[m as usize - 1], y);
                cv.text_c(Font::Title, WI / 2, TOP + 30, s.as_str(), th.fg);
                for (r, id, d) in [(CAL_P, 1, -1), (CAL_N, 2, 1)] {
                    cv.disc(r.cx(), r.cy(), 58, if on(id) { th.card2 } else { th.card }, 255);
                    cv.line(r.cx() - 9 * d, r.cy() - 20, r.cx() + 11 * d, r.cy(), 8, th.fg);
                    cv.line(r.cx() + 11 * d, r.cy(), r.cx() - 9 * d, r.cy() + 20, 8, th.fg);
                }
                cv.rrect(rect(M, 480, CW, 1040), 56, th.card, 255);
                let cw = (CW - 40) / 7;
                for (i, d) in time::WDAYS_SHORT.iter().enumerate() {
                    cv.text_c(Font::Small, M + 20 + i as i32 * cw + cw / 2, 520, d, if i > 4 { self.red_ink() } else { th.dim });
                }
                let first = time::weekday(time::days_from_civil(y, m, 1)) as i32;
                let today = self.local(now).map(|t| (t.year, t.month, t.day));
                for d in 1..=time::month_days(y, m) as i32 {
                    let c = first + d - 1;
                    let (cx, cy) = (M + 20 + (c % 7) * cw + cw / 2, 660 + (c / 7) * 148);
                    let t = today == Some((y, m, d as u32));
                    if t {
                        cv.disc(cx, cy, 58, acc, 255);
                    }
                    let s = sfmt!(4, "{}", d);
                    let col = if t { gfx::ink_on(acc) } else if c % 7 > 4 { self.red_ink() } else { th.fg };
                    cv.text_in(Font::Bold, rect(cx - 60, cy - 60, 120, 120), s.as_str(), col);
                }
                button(cv, CAL_T, "Сегодня", th.card, self.acc_ink(), on(3));
            }
            Scr::Timer => {
                let a = &self.a;
                let ms = a.timer_ms(now);
                let total = a.timer_min as u64 * 60_000;
                let part = (ms * 65536 / total.max(1)).min(65536) as u32;
                cv.ring(WI / 2, 820, 400, 44, part, acc, th.card2);
                let up = ms.div_ceil(1000);
                let s = sfmt!(12, "{:02}:{:02}", up / 60, up % 60);
                cv.text_in(Font::Num, rect(200, 720, 680, 200), s.as_str(), th.fg);
                let st = if a.timer_end.is_some() { "идёт" } else if a.timer_left.is_some() { "пауза" } else { "готов" };
                cv.text_c(Font::Body, WI / 2, 940, st, th.dim);
                for (i, m) in PRESETS.iter().enumerate() {
                    let s = sfmt!(16, "{} мин", m);
                    let sel = *m == a.timer_min;
                    button(cv, chip(i), s.as_str(), if sel { th.card2 } else { th.card }, th.fg, on(10 + i as u16));
                }
                button(cv, T_MINUS, "−", th.card, th.fg, on(1));
                button(cv, T_PLUS, "+", th.card, th.fg, on(2));
                let s = sfmt!(16, "{} мин", a.timer_min);
                cv.text_in(Font::Title, rect(270, 1690, 540, 150), s.as_str(), th.fg);
                button(cv, BTN_L, "Сброс", th.card, th.fg, on(3));
                button(cv, BTN_R, if a.timer_end.is_some() { "Пауза" } else { "Старт" }, acc, gfx::ink_on(acc), on(4));
            }
            Scr::Stopwatch => {
                let a = &self.a;
                let f = |ms: u64| sfmt!(16, "{:02}:{:02}.{:02}", ms / 60_000, ms / 1000 % 60, ms / 10 % 100);
                cv.text_in(Font::Num, rect(0, 430, WI, 220), f(a.sw_ms(now)).as_str(), th.fg);
                let run = a.sw_running();
                button(cv, SW_L, if run { "Круг" } else { "Сброс" }, th.card, th.fg, on(1));
                button(cv, SW_R, if run { "Стоп" } else { "Старт" }, super::accent(if run { 0 } else { 2 }, self.dark), gfx::ink_on(super::accent(if run { 0 } else { 2 }, self.dark)), on(2));
                for i in 0..a.nlaps {
                    let r = rect(M, 1000 + i as i32 * 140, CW, 124);
                    cv.rrect(r, 36, th.card, 255);
                    let prev = if i + 1 < a.nlaps { a.laps[i + 1] } else { 0 };
                    let s = sfmt!(16, "Круг {}", a.lap_no - i);
                    cv.text(Font::Body, r.x + 40, r.y + 36, s.as_str(), th.dim);
                    cv.text_c(Font::Bold, WI / 2 + 40, r.y + 34, f(a.laps[i] - prev).as_str(), th.fg);
                    cv.text_r(Font::Body, r.x + r.w - 40, r.y + 36, f(a.laps[i]).as_str(), th.dim);
                }
            }
            Scr::Calc => {
                let c = &self.c;
                if let (Some(a), Some(op)) = (c.acc, c.op) {
                    let s = sfmt!(48, "{} {}", calc::fmt(a).as_str(), op);
                    cv.text_r(Font::Title, WI - M - 20, 440, s.as_str(), th.dim);
                }
                let d = c.disp.as_str();
                let d = if d.is_empty() { "0" } else { d };
                if c.err {
                    cv.text_r(Font::Title, WI - M - 20, 690, "На ноль делить нельзя", self.red_ink());
                } else if gfx::text_w(Font::Num, d) < CW {
                    cv.text_r(Font::Num, WI - M - 20, 640, d, th.fg);
                } else {
                    cv.text_r(Font::Title, WI - M - 20, 700, d, th.fg);
                }
                for (i, k) in calc::KEYS.iter().enumerate() {
                    let r = calc_key(i);
                    let (bg, fg) = match i {
                        19 => (acc, gfx::ink_on(acc)),
                        3 | 7 | 11 | 15 => (th.card2, self.acc_ink()),
                        0..=2 => (th.card2, th.fg),
                        _ => (th.card, th.fg),
                    };
                    cv.rrect(r, 70, if on(10 + i as u16) { gfx::mix(bg, gfx::ink_on(bg), 60) } else { bg }, 255);
                    cv.text_in(Font::Title, r, k, fg);
                }
            }
            Scr::Paint => {
                let full = cv.clip;
                cv.clip = full.and(PAINT);
                if self.a.fresh_paper {
                    cv.fill(PAINT, PAPER);
                    cv.text_c(Font::Title, WI / 2, 1000, "Рисуйте пальцами", 0xffb8b4ac);
                    cv.text_c(Font::Body, WI / 2, 1100, "Можно сразу несколькими", 0xffb8b4ac);
                } else {
                    cv.blit(paint);
                }
                cv.clip = full;
                for i in 0..10 {
                    let r = swatch(i);
                    let sel = i == self.a.color;
                    if sel {
                        cv.disc(r.cx(), r.cy(), 47, th.fg, 255);
                        cv.disc(r.cx(), r.cy(), 41, th.bg, 255);
                    }
                    if i == 9 {
                        cv.wheel(r.cx(), r.cy(), 36);
                    } else {
                        cv.disc(r.cx(), r.cy(), 36, th.dim, 255);
                        cv.disc(r.cx(), r.cy(), 34, COLORS[i], 255);
                    }
                }
                button(cv, P_LESS, "−", th.card, th.fg, on(2));
                button(cv, P_MORE, "+", th.card, th.fg, on(3));
                let c = if self.a.color == 9 { acc } else { COLORS[self.a.color] };
                let w = self.a.size.min(90);
                cv.rrect(rect(WI / 2 - 270, 2250 - w / 2 - 2, 540, w + 4), w / 2 + 2, th.dim, 255);
                cv.rrect(rect(WI / 2 - 268, 2250 - w / 2, 536, w), w / 2, c, 255);
            }
            Scr::Snake => self.snake.draw(cv, th),
            Scr::Bricks => self.br.draw(cv, th),
            Scr::Test => self.draw_test(cv, host),
            Scr::Log => {
                let mut y = TOP;
                host.log_tail(LOG_LINES, &mut |l| {
                    let c = if l.contains("!!!") { RED } else if l.starts_with('[') { 0xffb9d6ff } else { 0xffe2e2e8 };
                    cv.text(Font::Small, 36, y, l, c);
                    y += LINE;
                });
            }
            Scr::Tasks => {
                let mut i = 0;
                host.tasks(&mut |name, state, load, run| {
                    let r = row(i);
                    i += 1;
                    cv.rrect(r, 40, th.card, 255);
                    cv.text(Font::Bold, r.x + 40, r.y + 16, name, th.fg);
                    let s = sfmt!(48, "{}, {}.{} с", state, run / 1000, run / 100 % 10);
                    cv.text(Font::Small, r.x + 360, r.y + 26, s.as_str(), th.dim);
                    let s = sfmt!(16, "{}.{}%", load / 10, load % 10);
                    cv.text_r(Font::Bold, r.x + r.w - 40, r.y + 16, s.as_str(), th.fg);
                    let b = rect(r.x + 40, r.y + 98, r.w - 80, 16);
                    cv.rrect(b, 8, th.card2, 255);
                    let w = b.w * load.min(1000) as i32 / 1000;
                    if w > 8 {
                        cv.rrect(rect(b.x, b.y, w.max(16), 16), 8, if name == "idle" { th.dim } else { acc }, 255);
                    }
                });
            }
            Scr::About => {
                let mut y = TOP + 20;
                cv.rrect(rect(M, y, CW, 1080), 56, th.card, 255);
                y += 30;
                host.about(&mut |k, v| {
                    cv.text(Font::Small, M + 44, y, k, th.dim);
                    cv.text(Font::Bold, M + 44, y + 44, v, th.fg);
                    y += 130;
                });
                let (a, b) = self.power_labels();
                button(cv, AB_R, a, th.card, th.fg, on(20));
                button(cv, AB_O, b, th.card, self.red_ink(), on(21));
            }
            Scr::Settings => self.draw_settings(cv, now),
            _ => {}
        }
    }

    /// Header button of the paint app (drawn above the content clip).
    pub(super) fn header_extra(&self, cv: &mut Canvas) {
        if self.scr == Scr::Paint {
            let th = self.th();
            button(cv, P_CLEAR, "Очистить", th.card, th.fg, self.press == Some(1));
        }
    }

    fn draw_test(&self, cv: &mut Canvas, host: &dyn Host) {
        let th = self.th();
        // hue across, white -> colour -> black down
        let f = rect(0, TOP, WI, 560);
        let v = f.and(cv.clip);
        for y in v.y..v.y + v.h {
            let k = ((y - f.y) * 510 / (f.h - 1)) as u32;
            let (s, l) = if k < 255 { (k, 255) } else { (255, 510 - k) };
            for x in v.x..v.x + v.w {
                cv.dot(x, y, hsv((x * 1536 / WI) as u32, s, l), 255);
            }
        }
        for (i, c) in [0xffff0000, 0xff00ff00, 0xff0000ff, WHITE].iter().enumerate() {
            cv.grad(rect(0, TOP + 570 + i as i32 * 110, WI, 104), BLACK, *c, true);
        }
        cv.rrect(rect(M, 1350, CW, 390), 50, th.card, 255);
        let (ok, act, bad, us) = host.touch();
        let s = if ok {
            sfmt!(120, "Касаний: {}, ошибок: {}, чтение {} мкс", act, bad, us)
        } else {
            sfmt!(120, "Тачскрин не отвечает")
        };
        cv.text(Font::Small, M + 40, 1376, s.as_str(), th.dim);
        if self.prev.n == 0 {
            cv.text(Font::Body, M + 40, 1430, "Коснитесь экрана пальцами", th.fg);
        }
        for (i, p) in self.prev.list().iter().enumerate() {
            let s = sfmt!(40, "{}:  {}, {}", p.id + 1, p.x, p.y);
            let (c, r) = (i as i32 % 2, i as i32 / 2);
            cv.text(Font::Bold, M + 40 + c * 480, 1430 + r * 60, s.as_str(), finger(p));
        }
        for (i, name) in ["Слабо", "Щелчок", "Сильно", "Долго"].iter().enumerate() {
            button(cv, buzz_at(i), name, th.card, th.fg, self.press == Some(1 + i as u16));
        }
        let mut y = 1940;
        host.log_tail(8, &mut |l| {
            cv.text(Font::Small, M, y, l, if l.contains("!!!") { RED } else { th.dim });
            y += LINE;
        });
        for p in self.prev.list() {
            let c = finger(p);
            cv.disc(p.x, p.y, 120, c, 90);
            cv.ring(p.x, p.y, 122, 8, 65536, c, c);
            cv.disc(p.x, p.y, 14, WHITE, 255);
        }
    }

    fn draw_settings(&self, cv: &mut Canvas, now: u64) {
        let th = self.th();
        let acc = self.acc();
        let o = TOP + 10; // in the page's own coordinates
        let at = |r: Rect| rect(r.x, r.y + o, r.w, r.h);
        let on = |id: u16| self.press == Some(id);
        for r in [S_THEME, S_ACC, S_WALL, S_TIME, S_POWER] {
            cv.rrect(at(r), 50, th.card, 255);
        }
        let r = at(S_THEME);
        for (k, (name, v)) in [("Тёмная тема", self.dark), ("Уменьшить движение", self.reduce), ("Вибрация", self.buzz)].iter().enumerate() {
            let y = r.y + k as i32 * 156;
            if on(k as u16 + 1) {
                cv.rrect(rect(r.x + 8, y + 8, r.w - 16, 140), 44, th.card2, 255);
            }
            if k > 0 {
                cv.fill(rect(r.x + 44, y, r.w - 44, 1), th.card2);
            }
            cv.text(Font::Body, r.x + 44, y + 46, name, th.fg);
            let t = rect(r.x + r.w - 190, y + 38, 146, 80);
            cv.rrect(t, 40, if *v { super::accent(2, self.dark) } else { th.card2 }, 255);
            cv.disc(if *v { t.x + 106 } else { t.x + 40 }, t.cy(), 34, WHITE, 255);
        }

        cv.text(Font::Bold, M + 44, S_ACC.y + 28 + o, "Цвет", th.fg);
        for i in 0..SYSTEM.len() {
            let r = at(s_acc(i));
            if i == self.accent {
                cv.disc(r.cx(), r.cy(), 64, th.fg, 255);
                cv.disc(r.cx(), r.cy(), 57, th.card, 255);
            }
            cv.disc(r.cx(), r.cy(), 48, super::accent(i, self.dark), 255);
        }

        cv.text(Font::Bold, M + 44, S_WALL.y + 28 + o, "Обои", th.fg);
        for (i, w) in WALLS.iter().enumerate() {
            let r = at(s_wall(i));
            if i == self.wall {
                cv.rrect(r.grow(8), 48, acc, 255);
            }
            cv.wall_thumb(i, r, 40);
            cv.text_c(Font::Small, r.cx(), r.y + r.h + 14, w.name, th.dim);
        }

        let tz = ZONES.iter().find(|z| z.0 == self.tz_min).map_or("", |z| z.1);
        let sign = if self.tz_min < 0 { '−' } else { '+' };
        let z = self.tz_min.abs();
        let l = self.local(now);
        let texts = [
            (sfmt!(64, "{}", tz), sfmt!(32, "UTC{}{}:{:02}", sign, z / 60, z % 60)),
            (sfmt!(64, "Часы"), l.map_or(sfmt!(32, "--"), |t| sfmt!(32, "{:02}", t.hour))),
            (sfmt!(64, "Минуты"), l.map_or(sfmt!(32, "--"), |t| sfmt!(32, "{:02}", t.min))),
        ];
        for (i, (a, b)) in texts.iter().enumerate() {
            let y = S_TIME.y + 24 + i as i32 * 146 + o;
            cv.text(Font::Bold, M + 44, y + 8, a.as_str(), th.fg);
            cv.text(Font::Small, M + 44, y + 64, b.as_str(), th.dim);
            for k in 0..2 {
                let r = at(s_step(i * 2 + k));
                let id = 50 + (i * 2 + k) as u16;
                cv.disc(r.cx(), r.cy(), 60, if on(id) { gfx::mix(th.card2, th.fg, 60) } else { th.card2 }, 255);
                cv.text_in(Font::Title, r, if k == 0 { "−" } else { "+" }, th.fg);
            }
        }
        let (a, b) = self.power_labels();
        button(cv, at(rect(M + 24, S_POWER.y + 24, CW - 48, 130)), a, th.card2, th.fg, on(20));
        button(cv, at(rect(M + 24, S_POWER.y + 184, CW - 48, 130)), b, th.card2, self.red_ink(), on(21));
        let c = if self.confirm == 22 { "Всё сотрётся. Точно?" } else { "Сбросить до заводских" };
        button(cv, at(rect(M + 24, S_POWER.y + 344, CW - 48, 130)), c, th.card2, self.red_ink(), on(22));
    }
}

fn finger(p: &Pt) -> u32 {
    hsv(p.id as u32 * 330 + 60, 200, 255)
}

const _: () = assert!(HI > 2300);
