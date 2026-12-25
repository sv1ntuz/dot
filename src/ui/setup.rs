//! First start: time, look, wallpaper, passcode. Shown by Settings until it was finished.
//! Without storage it comes back after every restart of the phone.

use super::gfx::{rect, Canvas, Font, Rect};
use super::apps::ZONES;
use super::{button, time, Host, Ui, HI, M, SYSTEM, WALLS, WHITE, WI};
use crate::sfmt;

pub const STEPS: u8 = 6;
const NEXT: Rect = rect(M, HI - 320, W2, 170);
const W2: i32 = WI - 2 * M;
const BACK: Rect = rect(M, 130, 240, 120);
const SKIP: Rect = rect(M, HI - 500, W2, 150);

fn acc_at(i: usize) -> Rect {
    rect(M + 24 + i as i32 * 156, 1100, 150, 150)
}
fn wall_at(i: usize) -> Rect {
    rect(M + 40 + (i as i32 % 3) * 306, 640 + (i as i32 / 3) * 510, 292, 430)
}
fn step_at(i: usize) -> Rect {
    rect(if i % 2 == 0 { WI - M - 320 } else { WI - M - 160 }, 700 + (i as i32 / 2) * 200, 150, 150)
}
fn digit_at(i: usize) -> Rect {
    // 1..9, then 0 and delete in the last row
    let (c, r) = match i {
        0 => (1, 3),
        10 => (2, 3),
        _ => ((i as i32 - 1) % 3, (i as i32 - 1) / 3),
    };
    rect(M + 110 + c * 290, 820 + r * 250, 210, 210)
}

impl Ui {
    pub(super) fn in_setup(&self) -> bool {
        self.scr == super::Scr::Settings && !self.set
    }

    pub(super) fn setup_layout(&self, f: &mut dyn FnMut(u16, Rect)) {
        if self.step > 0 {
            f(201, BACK);
        }
        f(200, NEXT);
        match self.step {
            1 => (0..6).for_each(|i| f(50 + i as u16, step_at(i))),
            2 => {
                f(1, rect(M, 700, W2, 156));
                (0..SYSTEM.len()).for_each(|i| f(10 + i as u16, acc_at(i)));
            }
            3 => (0..WALLS.len()).for_each(|i| f(30 + i as u16, wall_at(i))),
            4 => {
                (0..11).for_each(|i| f(210 + i as u16, digit_at(i)));
                f(202, SKIP);
            }
            _ => {}
        }
    }

    pub(super) fn setup_click(&mut self, id: u16, now: u64, host: &mut dyn Host) {
        host.haptic(super::HAP_LIGHT);
        match id {
            200 if self.step + 1 >= STEPS => {
                self.set = true;
                self.prefs_dirty = true;
            }
            200 => self.step += 1,
            201 => self.step -= 1,
            202 => {
                self.code = 0;
                self.ntyped = 0;
                self.step += 1;
                self.prefs_dirty = true;
            }
            210..=219 if self.ntyped < 4 => {
                self.typed = if self.ntyped == 0 { 0 } else { self.typed } * 10 + (id - 210);
                self.ntyped += 1;
                if self.ntyped == 4 {
                    self.code = self.typed + 1;
                    self.prefs_dirty = true;
                }
            }
            220 if self.ntyped > 0 => {
                self.typed /= 10;
                self.ntyped -= 1;
                self.code = 0;
                self.prefs_dirty = true;
            }
            _ => self.setting(id, now, host),
        }
        self.all();
    }

    pub(super) fn setup_draw(&self, cv: &mut Canvas, now: u64) {
        let th = self.th();
        let on = |id: u16| self.press == Some(id);
        let title = |cv: &mut Canvas, t: &str, sub: &str| {
            cv.text_c(Font::Large, WI / 2, 330, t, th.fg);
            cv.text_c(Font::Body, WI / 2, 460, sub, th.dim);
        };
        if self.step > 0 {
            button(cv, BACK, "Назад", th.card, th.fg, on(201));
        }
        for i in 0..STEPS as i32 {
            cv.disc(WI / 2 - 100 + i * 40, HI - 380, 9, if i == self.step as i32 { self.acc() } else { th.card2 }, 255);
        }
        match self.step {
            0 => {
                cv.text_c(Font::Clock, WI / 2, 700, "Dot", th.fg);
                cv.text_c(Font::Title, WI / 2, 1080, "Здравствуйте", th.fg);
                cv.text_c(Font::Body, WI / 2, 1200, "Настроим телефон за минуту", th.dim);
            }
            1 => {
                title(cv, "Время", "Часовой пояс, часы и минуты");
                let t = self.local(now);
                let z = ZONES.iter().find(|z| z.0 >= self.tz_min).unwrap_or(&ZONES[0]);
                let h = t.map_or(sfmt!(16, "--"), |t: time::Dt| sfmt!(16, "{:02}", t.hour));
                let m = t.map_or(sfmt!(16, "--"), |t: time::Dt| sfmt!(16, "{:02}", t.min));
                for (i, (k, v)) in [("Пояс", z.1), ("Часы", h.as_str()), ("Минуты", m.as_str())].iter().enumerate() {
                    let y = 700 + i as i32 * 200;
                    cv.text(Font::Small, M + 20, y + 20, k, th.dim);
                    cv.text(Font::Bold, M + 20, y + 68, v, th.fg);
                    button(cv, step_at(i * 2), "−", th.card, th.fg, on(50 + i as u16 * 2));
                    button(cv, step_at(i * 2 + 1), "+", th.card, th.fg, on(51 + i as u16 * 2));
                }
            }
            2 => {
                title(cv, "Оформление", "Тема и цвет");
                button(cv, rect(M, 700, W2, 156), if self.dark { "Тёмная тема" } else { "Светлая тема" }, th.card, th.fg, on(1));
                for i in 0..SYSTEM.len() {
                    let r = acc_at(i);
                    if i == self.accent {
                        cv.disc(r.cx(), r.cy(), 66, th.fg, 255);
                        cv.disc(r.cx(), r.cy(), 58, th.bg, 255);
                    }
                    cv.disc(r.cx(), r.cy(), 50, super::accent(i, self.dark), 255);
                }
            }
            3 => {
                title(cv, "Обои", "Их видно и на экране блокировки");
                for i in 0..WALLS.len() {
                    let r = wall_at(i);
                    if i == self.wall {
                        cv.rrect(r.grow(10), 54, self.acc(), 255);
                    }
                    cv.wall_thumb(i, r, 44);
                }
            }
            4 => {
                title(cv, "Код-пароль", if self.code != 0 { "Код задан" } else { "Четыре цифры" });
                for i in 0..4 {
                    cv.disc(WI / 2 - 120 + i * 80, 660, 22, if i < self.ntyped as i32 { th.fg } else { th.card2 }, 255);
                }
                for i in 0..11 {
                    let r = digit_at(i);
                    let s = if i == 10 { sfmt!(8, "←") } else { sfmt!(8, "{}", i) };
                    button(cv, r, s.as_str(), th.card, th.fg, on(210 + i as u16));
                }
                button(cv, SKIP, "Без кода", th.bg, self.acc_ink(), on(202));
            }
            _ => {
                title(cv, "Готово", "Dot настроен");
                cv.text_c(Font::Body, WI / 2, 1000, "Настройки пока живут в памяти", th.dim);
                cv.text_c(Font::Body, WI / 2, 1080, "и пропадут после перезагрузки", th.dim);
            }
        }
        let next = match self.step {
            s if s + 1 >= STEPS => "Начать",
            4 if self.code == 0 => "Пропустить",
            _ => "Далее",
        };
        button(cv, NEXT, next, self.acc(), WHITE, on(200));
    }
}
