//! Example program: counts taps, keeps the number, reminds after ten seconds.
#![no_std]
#![no_main]

use dot_sdk::gfx::{rect, Canvas, Font, Rect};
use dot_sdk::proto::{HAP_CLICK, HAP_LIGHT};
use dot_sdk::{dot_app, sfmt, App, Event, Sys};

struct Counter {
    n: u32,
    press: Option<usize>,
}

const BTN: [(Rect, &str); 3] = [
    (rect(90, 1200, 900, 300), "+1"),
    (rect(90, 1560, 900, 170), "Напомнить через 10 секунд"),
    (rect(90, 1770, 900, 170), "Обнулить"),
];

fn hit(x: i32, y: i32) -> Option<usize> {
    BTN.iter().position(|b| b.0.has(x, y))
}

impl App for Counter {
    fn start(&mut self, sys: &mut Sys) {
        let mut b = [0; 4];
        if sys.load(&mut b) == 4 {
            self.n = u32::from_le_bytes(b);
        }
    }

    fn event(&mut self, e: Event, sys: &mut Sys) {
        match e {
            Event::Down(x, y) => self.press = hit(x, y),
            Event::Up(x, y) => match self.press.take().filter(|&b| hit(x, y) == Some(b)) {
                Some(1) => {
                    sys.haptic(HAP_CLICK);
                    sys.wake_at = Some(sys.now() + 10_000);
                }
                Some(b) => {
                    sys.haptic(HAP_LIGHT);
                    self.n = if b == 0 { self.n + 1 } else { 0 };
                    sys.save(&mut self.n.to_le_bytes());
                }
                None => {}
            },
            _ => return,
        }
        sys.redraw_all();
    }

    fn timer(&mut self, sys: &mut Sys) {
        sys.notify();
        sys.redraw_all();
    }

    fn draw(&mut self, cv: &mut Canvas, sys: &Sys) {
        let (bg, card, on, fg) =
            if sys.dark { (0xff000000, 0xff1c1c1e, 0xff3a3a3c, 0xffffffff) } else { (0xfff2f2f7, 0xffffffff, 0xffd8d8de, 0xff000000) };
        cv.fill(cv.clip, bg);
        cv.text(Font::Large, 48, 158, "Счётчик", fg);
        cv.text_c(Font::Clock, 540, 620, sfmt!(16, "{}", self.n).as_str(), fg);
        for (i, (r, t)) in BTN.iter().enumerate() {
            cv.rrect(*r, 60, if self.press == Some(i) { on } else { card }, 255);
            cv.text_in(Font::Bold, *r, t, fg);
        }
        if sys.wake_at.is_some() {
            cv.text_c(Font::Body, 540, 2000, "Можно выйти: напомню", 0xff8e8e93);
        }
    }
}

dot_app!(Counter, Counter { n: 0, press: None });
