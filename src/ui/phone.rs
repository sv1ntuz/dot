//! The apps a phone comes with: Phone, Messages, Safari, App Store, Camera, Photos.
//! Modem, Wi-Fi and camera have no drivers yet; those screens say so instead of pretending.

use super::gfx::{self, rect, Canvas, Font, Rect};
use super::{app_name, pkg, NAPPS, NBUILT, accent, button, Host, Scr, Ui, BLACK, BOT, CW, FIXED, HI, M, TOP, WHITE, WI};
use crate::proto::{P_BACKGROUND, P_HAPTIC, P_INFO, P_LOG, P_NOTIFY};
use crate::proto::{NSHOTS, SHOT_H, SHOT_W, HAP_CLICK, HAP_LIGHT};

const KEYS: [(&str, &str); 12] = [
    ("1", ""), ("2", "АБВГ"), ("3", "ДЕЖЗ"), ("4", "ИЙКЛ"), ("5", "МНОП"), ("6", "РСТУ"),
    ("7", "ФХЦЧ"), ("8", "ШЩЪЫ"), ("9", "ЬЭЮЯ"), ("*", ""), ("0", "+"), ("#", ""),
];

pub struct Phone {
    num: [u8; 15],
    n: usize,
    tried: bool,
    view: Option<usize>,
}

impl Phone {
    pub const fn new() -> Self {
        Self { num: [0; 15], n: 0, tried: false, view: None }
    }
}

fn key(i: usize) -> Rect {
    rect(WI / 2 - 432 + (i as i32 % 3) * 304, 720 + (i as i32 / 3) * 288, 256, 256)
}
const CALL: Rect = rect(WI / 2 - 128, 1900, 256, 256);
const ERASE: Rect = rect(WI / 2 + 196, 1950, 220, 156);

/// Apps that can be added to the home screen.
fn extra(k: usize) -> Option<usize> {
    // installed programs first
    (NBUILT..NAPPS).filter(|&i| pkg::of(i).is_some()).chain((0..NBUILT).filter(|i| FIXED >> i & 1 == 0)).nth(k)
}
pub(super) fn store_height() -> i32 {
    let n = (0..).take_while(|&k| extra(k).is_some()).count();
    (store_row(n).y + 100).max(HI)
}
const ALLOW: Rect = rect(M, HI - 520, CW, 170);
const DENY: Rect = rect(M, HI - 320, CW, 170);
const RIGHTS: [(u32, &str); 5] = [
    (P_HAPTIC, "Вибрация"),
    (P_NOTIFY, "Уведомления"),
    (P_BACKGROUND, "Работа в фоне"),
    (P_LOG, "Чтение системного журнала"),
    (P_INFO, "Список процессов и сведения о телефоне"),
];
fn store_row(k: usize) -> Rect {
    rect(M, TOP + 90 + k as i32 * 172, CW, 160)
}
fn store_btn(k: usize) -> Rect {
    let r = store_row(k);
    rect(r.x + r.w - 300, r.y + 14, 276, 132)
}
fn thumb(k: usize) -> Rect {
    rect(M + (k as i32 % 3) * 332, TOP + 20 + (k as i32 / 3) * 640, 320, 620)
}

impl Ui {
    fn nshots(&self) -> usize {
        (self.shots.max(0) as usize).min(NSHOTS)
    }

    /// The program whose rights are waiting for an answer (App Store only).
    pub(super) fn asked(&self) -> Option<usize> {
        if self.scr != Scr::Store {
            return None;
        }
        (0..NAPPS - NBUILT).find(|&i| pkg::get(i).is_some_and(|p| p.asks()))
    }

    pub(super) fn phone_layout(&self, f: &mut dyn FnMut(u16, Rect)) {
        if self.asked().is_some() {
            f(1, ALLOW);
            f(2, DENY);
            return;
        }
        match self.scr {
            Scr::Phone => {
                for i in 0..12 {
                    f(10 + i as u16, key(i));
                }
                f(1, CALL);
                if self.p.n > 0 {
                    f(2, ERASE);
                }
            }
            Scr::Store => {
                let mut k = 0;
                let view = rect(0, 180, WI, HI - 180);
                let up = |r: Rect| rect(r.x, r.y - self.sc.px(), r.w, r.h).and(view);
                while let Some(i) = extra(k) {
                    if self.apps >> i & 1 != 0 || i >= NBUILT {
                        f(40 + k as u16, up(store_row(k)));
                    }
                    f(10 + k as u16, up(store_btn(k)));
                    k += 1;
                }
            }
            Scr::Photos if self.p.view.is_some() => f(1, rect(0, TOP, WI, BOT - TOP)),
            Scr::Photos => {
                for k in 0..self.nshots() {
                    f(10 + k as u16, thumb(k));
                }
            }
            _ => {}
        }
    }

    pub(super) fn phone_click(&mut self, id: u16, host: &mut dyn Host) {
        let id = id as usize;
        match self.scr {
            Scr::Phone => {
                host.haptic(HAP_LIGHT);
                let p = &mut self.p;
                match id {
                    1 => p.tried = p.n > 0,
                    2 => {
                        p.n -= 1;
                        p.tried = false;
                    }
                    _ if p.n < p.num.len() => {
                        p.num[p.n] = KEYS[id - 10].0.as_bytes()[0];
                        p.n += 1;
                        p.tried = false;
                    }
                    _ => {}
                }
            }
            Scr::Store if self.asked().is_some() => {
                let slot = self.asked().unwrap_or(0);
                let want = pkg::get(slot).map_or(0, |p| p.want);
                host.haptic(HAP_CLICK);
                host.grant(slot, if id == 1 { want } else { 0 });
                host.open(NBUILT + slot);
            }
            Scr::Store => {
                self.all();
                let Some(i) = extra(id % 10 + if id >= 40 { id / 10 * 10 - 40 } else { id / 10 * 10 - 10 }) else { return };
                if id >= 40 {
                    host.open(i);
                } else if i >= NBUILT {
                    // removing wants a second tap
                    if core::mem::replace(&mut self.confirm, id as u16) == id as u16 {
                        self.confirm = 0;
                        host.haptic(HAP_CLICK);
                        host.uninstall(i - NBUILT);
                    }
                } else {
                    self.apps ^= 1 << i;
                    self.prefs_dirty = true;
                    host.haptic(HAP_CLICK);
                }
            }
            Scr::Photos => self.p.view = if self.p.view.is_some() { None } else { Some(id - 10) },
            _ => {}
        }
    }

    /// k = 0: the newest.
    fn shot_slot(&self, k: usize) -> usize {
        (self.shots as usize - 1 - k) % NSHOTS
    }

    pub(super) fn phone_draw(&self, cv: &mut Canvas, host: &dyn Host) {
        let th = self.th();
        let on = |id: u16| self.press == Some(id);
        let note = |cv: &mut Canvas, y: i32, a: &str, b: &str| {
            cv.text_c(Font::Title, WI / 2, y, a, th.fg);
            cv.text_c(Font::Body, WI / 2, y + 110, b, th.dim);
        };
        match self.scr {
            Scr::Phone => {
                let p = &self.p;
                let s = core::str::from_utf8(&p.num[..p.n]).unwrap_or("");
                cv.text_c(if p.n > 10 { Font::Title } else { Font::Num }, WI / 2, if p.n > 10 { 440 } else { 400 }, s, th.fg);
                if p.tried {
                    cv.text_c(Font::Body, WI / 2, 610, "Нет сети: модем не работает", self.red_ink());
                }
                for (i, (a, b)) in KEYS.iter().enumerate() {
                    let r = key(i);
                    let bg = if on(10 + i as u16) { gfx::mix(th.card2, th.fg, 60) } else if self.dark { th.card2 } else { th.card };
                    cv.disc(r.cx(), r.cy(), 128, bg, 255);
                    if b.is_empty() {
                        cv.text_in(Font::Large, r, a, th.fg);
                    } else {
                        cv.text_in(Font::Large, rect(r.x, r.y - 26, r.w, r.h), a, th.fg);
                        cv.text_c(Font::Small, r.cx(), r.y + 168, b, th.dim);
                    }
                }
                let g = accent(2, self.dark);
                cv.disc(CALL.cx(), CALL.cy(), 128, if on(1) { gfx::mix(g, BLACK, 60) } else { g }, 255);
                cv.glyph_icon(12, CALL, WHITE);
                if p.n > 0 {
                    button(cv, ERASE, "←", th.card, th.fg, on(2));
                }
            }
            Scr::Messages => note(cv, 1080, "Нет сообщений", "Модем пока не поддерживается"),
            Scr::Safari => {
                note(cv, 980, "Нет интернета", "Wi-Fi пока не поддерживается");
                let r = rect(M, BOT - 190, CW, 150);
                cv.rrect(r, 75, th.card, 255);
                cv.text_in(Font::Body, r, "Поиск или адрес сайта", th.dim);
            }
            Scr::Store if self.asked().is_some() => {
                let slot = self.asked().unwrap_or(0);
                let Some(p) = pkg::get(slot) else { return };
                cv.icon(NBUILT + slot, WI / 2 - super::gfx::ICON / 2, 420, false);
                cv.text_c(Font::Title, WI / 2, 660, p.name(), th.fg);
                cv.text_c(Font::Body, WI / 2, 770, "просит разрешить:", th.dim);
                let mut y = 900;
                for (_, t) in RIGHTS.iter().filter(|r| p.want & r.0 != 0) {
                    let r = rect(M, y, CW, 130);
                    cv.rrect(r, 44, th.card, 255);
                    cv.text(Font::Body, M + 44, y + 38, t, th.fg);
                    y += 146;
                }
                button(cv, ALLOW, "Разрешить", self.acc(), WHITE, on(1));
                button(cv, DENY, "Не разрешать", th.card, self.acc_ink(), on(2));
            }
            Scr::Store => {
                cv.text(Font::Body, M, TOP + 6, "Программы, которые уже есть в Dot", th.dim);
                let mut k = 0;
                while let Some(i) = extra(k) {
                    let r = store_row(k);
                    let own = i >= NBUILT;
                    let have = own || self.apps >> i & 1 != 0;
                    cv.rrect(r, 44, if on(40 + k as u16) { th.card2 } else { th.card }, 255);
                    cv.icon_at(i, rect(r.x + 22, r.y + 18, 124, 124));
                    cv.text(Font::Bold, r.x + 176, r.y + if have { 24 } else { 50 }, app_name(i), th.fg);
                    if have {
                        cv.text(Font::Small, r.x + 176, r.y + 90, if own { "Установлена с компьютера" } else { "На экране «Домой»" }, th.dim);
                    }
                    let b = store_btn(k);
                    let (t, ink) = if own {
                        (if self.confirm == 10 + k as u16 { "Точно?" } else { "Удалить" }, self.red_ink())
                    } else if have { ("Убрать", self.red_ink()) } else { ("Добавить", self.acc_ink()) };
                    button(cv, rect(b.x, b.y + 18, b.w, 96), t, if self.dark { th.card2 } else { th.bg }, ink, on(10 + k as u16));
                    k += 1;
                }
            }
            Scr::Camera => {
                let v = rect(0, TOP, WI, 1440);
                cv.fill(v, if self.dark { 0xff101012 } else { 0xff2c2c2e });
                cv.text_c(Font::Title, WI / 2, 900, "Камера не работает", WHITE);
                cv.text_c(Font::Body, WI / 2, 1010, "Драйвера камеры пока нет", 0xffaeaeb2);
                cv.ring(WI / 2, 1960, 120, 12, 65536, th.dim, th.dim);
                cv.disc(WI / 2, 1960, 98, th.card2, 255);
            }
            Scr::Photos => {
                let n = self.nshots();
                if n == 0 {
                    note(cv, 980, "Нет фото", "Снимок экрана: Пункт управления");
                } else if let Some(k) = self.p.view {
                    let h = BOT - TOP - 20;
                    let w = h * WI / HI;
                    host.shot(self.shot_slot(k.min(n - 1)), &mut |p| cv.picture(p, SHOT_W as i32, SHOT_H as i32, rect((WI - w) / 2, TOP, w, h), 60));
                } else {
                    for k in 0..n {
                        let r = thumb(k);
                        host.shot(self.shot_slot(k), &mut |p| cv.picture(p, SHOT_W as i32, SHOT_W as i32 * r.h / r.w, r, 36));
                        if on(10 + k as u16) {
                            cv.rrect(r, 36, BLACK, 90);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
