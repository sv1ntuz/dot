//! Snake (swipe to turn) and Bricks (the paddle follows the finger).

use super::gfx::{hsv, rect, Canvas, Font, Rect};
use super::{Theme, BOT, WHITE, WI};
use crate::sfmt;

// ---------------------------------------------------------------- snake

const CELL: i32 = 60;
const GW: i32 = WI / CELL; // 18
const GY: i32 = 400;
const GH: i32 = (BOT - 20 - GY) / CELL;
const MAX: usize = (GW * GH) as usize;

pub struct Snake {
    body: [(i8, i8); MAX],
    head: usize,
    len: usize,
    dir: u8, // 0 right, 1 down, 2 left, 3 up
    want: [u8; 2],
    nwant: usize,
    food: (i8, i8),
    pub alive: bool,
    pub paused: bool,
    score: u32,
    pub best: u32,
    next: u64,
    period: u64,
    seed: u32,
}

fn rnd(s: &mut u32) -> u32 {
    let mut x = *s | 1;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *s = x;
    x >> 3
}

impl Snake {
    pub const fn new() -> Self {
        Self {
            body: [(0, 0); MAX],
            head: 0,
            len: 0,
            dir: 0,
            want: [0; 2],
            nwant: 0,
            food: (0, 0),
            alive: false,
            paused: false,
            score: 0,
            best: 0,
            next: 0,
            period: 0,
            seed: 1,
        }
    }

    fn seg(&self, i: usize) -> (i8, i8) {
        self.body[(self.head + MAX - i) % MAX]
    }

    fn on(&self, p: (i8, i8)) -> bool {
        (0..self.len).any(|i| self.seg(i) == p)
    }

    fn feed(&mut self) {
        loop {
            let p = ((rnd(&mut self.seed) % GW as u32) as i8, (rnd(&mut self.seed) % GH as u32) as i8);
            if !self.on(p) {
                self.food = p;
                return;
            }
        }
    }

    /// Entering the app: carry on with a running game, paused.
    pub fn open(&mut self, seed: u32, now: u64) {
        if self.alive {
            self.paused = true;
        } else {
            self.start(seed, now);
        }
    }

    pub fn start(&mut self, seed: u32, now: u64) {
        self.seed = seed;
        self.len = 4;
        self.head = 3;
        for i in 0..4 {
            self.body[i] = (4 + i as i8, (GH / 2) as i8);
        }
        self.dir = 0;
        self.nwant = 0;
        self.alive = true;
        self.paused = false;
        self.score = 0;
        self.period = 190;
        self.next = now + 700;
        self.feed();
    }

    pub fn turn(&mut self, d: u8) {
        let last = if self.nwant > 0 { self.want[self.nwant - 1] } else { self.dir };
        if d % 2 != last % 2 && self.nwant < 2 {
            self.want[self.nwant] = d;
            self.nwant += 1;
        }
    }

    pub fn tap(&mut self, seed: u32, now: u64) {
        if self.alive {
            self.paused = !self.paused;
            self.next = now + 250;
        } else {
            self.start(seed, now);
        }
    }

    pub fn step(&mut self, now: u64) -> bool {
        if !self.alive || self.paused || now < self.next {
            return false;
        }
        self.next = now + self.period;
        if self.nwant > 0 {
            self.dir = self.want[0];
            self.want[0] = self.want[1];
            self.nwant -= 1;
        }
        let (x, y) = self.seg(0);
        let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][self.dir as usize];
        let n = (x + dx, y + dy);
        let bite = self.on(n) && n != self.seg(self.len - 1);
        if n.0 < 0 || n.1 < 0 || n.0 as i32 >= GW || n.1 as i32 >= GH || bite {
            self.alive = false;
            self.best = self.best.max(self.score);
            return true;
        }
        self.head = (self.head + 1) % MAX;
        self.body[self.head] = n;
        if n == self.food {
            self.len = (self.len + 1).min(MAX - 1);
            self.score += 1;
            self.period = (self.period - 4).max(80);
            self.feed();
        }
        true
    }

    pub fn draw(&self, cv: &mut Canvas, th: Theme) {
        score(cv, th, self.score, self.best);
        cv.grad(rect(0, GY, WI, GH * CELL), 0xff10301c, 0xff06180f, false);
        for y in 0..GH {
            for x in 0..GW {
                if (x + y) % 2 == 0 {
                    cv.fill_a(rect(x * CELL, GY + y * CELL, CELL, CELL), WHITE, 7);
                }
            }
        }
        let c = |p: (i8, i8)| (p.0 as i32 * CELL + CELL / 2, GY + p.1 as i32 * CELL + CELL / 2);
        let (fx, fy) = c(self.food);
        cv.disc(fx, fy, 24, 0xffff4a4a, 255);
        cv.disc(fx - 7, fy - 8, 6, WHITE, 150);
        for i in (0..self.len).rev() {
            let (x, y) = c(self.seg(i));
            let col = hsv(420 + i as u32 * 14, 190, 240);
            if i + 1 < self.len {
                let (px, py) = c(self.seg(i + 1));
                let r = rect(x.min(px) - 23, y.min(py) - 23, (x - px).abs() + 46, (y - py).abs() + 46);
                cv.rrect(r, 23, col, 255);
            } else {
                cv.disc(x, y, 23, col, 255);
            }
        }
        let (x, y) = c(self.seg(0));
        let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][self.dir as usize];
        for s in [-1, 1] {
            let (ex, ey) = (x + dx * 6 + dy * 10 * s, y + dy * 6 + dx * 10 * s);
            cv.disc(ex, ey, 7, WHITE, 255);
            cv.disc(ex + dx * 2, ey + dy * 2, 4, 0xff101010, 255);
        }
        if !self.alive {
            banner(cv, "Игра окончена", "Коснитесь, чтобы начать заново");
        } else if self.paused {
            banner(cv, "Пауза", "Коснитесь, чтобы продолжить");
        }
    }
}

fn score(cv: &mut Canvas, th: Theme, n: u32, best: u32) {
    let s = sfmt!(32, "Счёт: {}", n);
    cv.text(Font::Bold, 48, 318, s.as_str(), th.fg);
    let s = sfmt!(32, "Рекорд: {}", best.max(n));
    cv.text_r(Font::Body, WI - 48, 320, s.as_str(), th.dim);
}

fn banner(cv: &mut Canvas, a: &str, b: &str) {
    let r = rect(110, 1180, WI - 220, 260);
    cv.rrect(r, 60, 0xff000000, 200);
    cv.text_c(Font::Title, WI / 2, r.y + 44, a, WHITE);
    cv.text_c(Font::Body, WI / 2, r.y + 158, b, 0xffc8c8d0);
}

// ---------------------------------------------------------------- bricks

const COLS: i32 = 8;
const ROWS: i32 = 8;
const BX: i32 = 40; // field margin
const BW: i32 = (WI - 2 * BX) / COLS;
const BH: i32 = 64;
const BY: i32 = 470;
const PY: i32 = 2150;
const PW: i32 = 230;
const R: i32 = 20;

pub struct Bricks {
    on: [[bool; COLS as usize]; ROWS as usize],
    left: u32,
    pad: i32,
    x: i32, // 1/16 px
    y: i32,
    vx: i32, // px/s
    vy: i32,
    held: bool,
    pub alive: bool,
    pub paused: bool,
    lives: u32,
    score: u32,
    pub best: u32,
    level: i32,
    hurt: Rect,
    seed: u32,
}

const NONE: Rect = rect(0, 0, 0, 0);
const FIELD: Rect = rect(0, 280, WI, BOT - 280);

impl Bricks {
    pub const fn new() -> Self {
        Self {
            on: [[true; COLS as usize]; ROWS as usize],
            left: 0,
            pad: WI / 2,
            x: 0,
            y: 0,
            vx: 0,
            vy: 0,
            held: true,
            alive: false,
            paused: false,
            lives: 0,
            score: 0,
            best: 0,
            level: 1,
            hurt: NONE,
            seed: 1,
        }
    }

    pub fn open(&mut self, seed: u32, now: u64) {
        if self.alive {
            self.paused = !self.held;
        } else {
            self.tap(seed, now);
        }
    }

    pub fn moving(&self) -> bool {
        self.alive && !self.paused && !self.held
    }

    /// Into the background: stop the ball.
    pub fn rest(&mut self) {
        self.paused |= self.moving();
    }

    fn wall(&mut self) {
        self.on = [[true; COLS as usize]; ROWS as usize];
        self.left = (COLS * ROWS) as u32;
        self.held = true;
        self.hurt = FIELD;
    }

    pub fn tap(&mut self, seed: u32, _now: u64) {
        self.hurt = FIELD;
        if !self.alive {
            self.seed = seed;
            self.lives = 3;
            self.score = 0;
            self.level = 1;
            self.alive = true;
            self.paused = false;
            self.wall();
        } else if self.held {
            self.held = false;
            let s = 1000 + 120 * self.level.min(8);
            self.vx = (rnd(&mut self.seed) % 700) as i32 - 350;
            self.vy = -s;
        } else {
            self.paused = !self.paused;
        }
    }

    fn pad_rect(&self) -> Rect {
        rect(self.pad - PW / 2, PY, PW, 40)
    }

    fn ball_rect(&self) -> Rect {
        rect(self.x / 16 - R, self.y / 16 - R, 2 * R, 2 * R)
    }

    pub fn steer(&mut self, x: i32) {
        if self.alive && !self.paused {
            self.hurt = self.hurt.or(self.pad_rect().grow(4));
            self.pad = x.clamp(PW / 2 + 10, WI - PW / 2 - 10);
            self.hurt = self.hurt.or(self.pad_rect().grow(4));
        }
    }

    fn brick(c: i32, r: i32) -> Rect {
        rect(BX + c * BW + 5, BY + r * BH + 5, BW - 10, BH - 10)
    }

    /// Advance; returns what must be redrawn.
    pub fn step(&mut self, _now: u64, dt: i32) -> Rect {
        if self.alive && !self.paused && dt > 0 {
            let old = self.ball_rect().grow(4);
            if self.held {
                self.x = self.pad * 16;
                self.y = (PY - R - 4) * 16;
            } else {
                // small steps so the ball cannot jump through a brick
                let n = (dt + 3) / 4;
                for _ in 0..n {
                    self.sub(dt * 16 / n);
                    if self.held || !self.alive {
                        break;
                    }
                }
            }
            let new = self.ball_rect().grow(4);
            if old != new {
                self.hurt = self.hurt.or(old).or(new);
            }
        }
        core::mem::replace(&mut self.hurt, NONE)
    }

    /// `t` in 1/16 ms.
    fn sub(&mut self, t: i32) {
        self.x += self.vx * t / 1000;
        self.y += self.vy * t / 1000;
        let (px, py) = (self.x / 16, self.y / 16);
        if px < R && self.vx < 0 || px > WI - R && self.vx > 0 {
            self.vx = -self.vx;
        }
        if py < 400 + R && self.vy < 0 {
            self.vy = -self.vy;
        }
        let p = self.pad_rect();
        if self.vy > 0 && py + R >= PY && py < PY + 40 && px > p.x - R && px < p.x + PW + R {
            self.vy = -self.vy;
            self.vx = (self.vx / 4 + (px - self.pad) * 8).clamp(-1100, 1100);
        }
        if py > BOT {
            self.lives -= 1;
            self.held = true;
            self.hurt = FIELD;
            if self.lives == 0 {
                self.alive = false;
                self.best = self.best.max(self.score);
            }
            return;
        }
        let (c, r) = ((px - BX).div_euclid(BW), (py - BY + if self.vy < 0 { -R } else { R }).div_euclid(BH));
        let side = (px - BX + if self.vx < 0 { -R } else { R }).div_euclid(BW);
        let r0 = (py - BY).div_euclid(BH);
        if self.take(c, r) {
            self.vy = -self.vy;
        } else if self.take(side, r0) {
            self.vx = -self.vx;
        }
        if self.left == 0 {
            self.level += 1;
            self.wall();
        }
    }

    fn take(&mut self, c: i32, r: i32) -> bool {
        if c < 0 || r < 0 || c >= COLS || r >= ROWS || !self.on[r as usize][c as usize] {
            return false;
        }
        self.on[r as usize][c as usize] = false;
        self.left -= 1;
        self.score += (ROWS - r) as u32;
        self.hurt = self.hurt.or(Self::brick(c, r)).or(rect(0, 300, WI, 90));
        true
    }

    pub fn draw(&self, cv: &mut Canvas, th: Theme) {
        score(cv, th, self.score, self.best);
        cv.grad(rect(0, 400, WI, BOT - 400), 0xff1c1240, 0xff080614, false);
        for r in 0..ROWS {
            for c in 0..COLS {
                if self.on[r as usize][c as usize] {
                    let b = Self::brick(c, r);
                    cv.rrect(b, 14, hsv((r * 170 + c * 26) as u32, 185, 255), 255);
                    cv.rrect(rect(b.x + 8, b.y + 6, b.w - 16, 10), 5, WHITE, 70);
                }
            }
        }
        let p = self.pad_rect();
        cv.rrect(p, 20, 0xffe8e8f4, 255);
        cv.rrect(rect(p.x + 14, p.y + 7, p.w - 28, 8), 4, WHITE, 255);
        for i in 0..self.lives {
            cv.disc(60 + i as i32 * 50, BOT - 40, 14, 0xffff4a6a, 255);
        }
        if self.alive {
            cv.disc(self.x / 16, self.y / 16, R, WHITE, 255);
        }
        if !self.alive {
            banner(cv, "Игра окончена", "Коснитесь, чтобы начать заново");
        } else if self.paused {
            banner(cv, "Пауза", "Коснитесь, чтобы продолжить");
        } else if self.held {
            banner(cv, "Готовы?", "Коснитесь, чтобы начать");
        }
    }
}
