//! Scrolling like iOS: the page follows the finger, coasts with a loss of 0.2 % per ms,
//! gives way like rubber past its ends and springs back.

const FRAME: f32 = 1.0 / 120.0;
const VIEW: f32 = super::H as f32;

pub struct Scroll {
    pub pos: f32,
    v: f32, // px/s
    to: Option<f32>,
    held: bool,
    grab: f32,
    s: [(u64, i32); 8],
    n: usize,
}

fn round(v: f32) -> i32 {
    if v < 0.0 { (v - 0.5) as i32 } else { (v + 0.5) as i32 }
}

impl Scroll {
    pub const fn new() -> Self {
        Self { pos: 0.0, v: 0.0, to: None, held: false, grab: 0.0, s: [(0, 0); 8], n: 0 }
    }
    pub fn px(&self) -> i32 {
        round(self.pos)
    }
    /// Moving by itself.
    pub fn busy(&self) -> bool {
        !self.held && (self.v != 0.0 || self.to.is_some())
    }
    pub fn jumping(&self) -> bool {
        self.to.is_some()
    }
    pub fn stop(&mut self) {
        (self.v, self.to, self.held) = (0.0, None, false);
    }
    /// Left while pulled past an end: go back there at once.
    pub fn settle(&mut self, max: i32) {
        self.pos = self.pos.clamp(0.0, max.max(0) as f32);
    }
    pub fn jump(&mut self, to: f32) {
        self.held = false;
        self.to = Some(to);
    }
    pub fn fling(&mut self, v: f32) {
        (self.v, self.to) = (v, None);
    }
    /// The finger starts to pull at `y`.
    pub fn grab(&mut self, now: u64, y: i32, max: i32) {
        let over = if self.pos < 0.0 { self.pos } else { (self.pos - max as f32).max(0.0) };
        // undo the rubber, so that a page caught in mid-bounce does not jump
        let raw = |o: f32| o / (0.55 * (1.0 - o / VIEW));
        let raw = if over < 0.0 { -raw(-over) - over } else if over > 0.0 { raw(over) - over } else { 0.0 };
        self.grab = self.pos + raw + y as f32;
        self.v = 0.0;
        self.to = None;
        self.held = true;
        self.n = 0;
        self.sample(now, y);
    }
    fn sample(&mut self, now: u64, y: i32) {
        if self.n == self.s.len() {
            self.s.copy_within(1.., 0);
            self.n -= 1;
        }
        self.s[self.n] = (now, y);
        self.n += 1;
    }
    pub fn pull(&mut self, now: u64, y: i32, max: i32) {
        self.sample(now, y);
        let raw = self.grab - y as f32;
        let soft = |o: f32| (1.0 - 1.0 / (o * 0.55 / VIEW + 1.0)) * VIEW;
        let max = max as f32;
        self.pos = if raw < 0.0 { -soft(-raw) } else if raw > max { max + soft(raw - max) } else { raw };
    }
    pub fn release(&mut self, now: u64) {
        self.held = false;
        let l = self.s[self.n - 1];
        // speed over the last 60 ms: single steps are too coarse in time
        let f = self.s[..self.n].iter().find(|s| l.0 - s.0 <= 60).unwrap_or(&l);
        let dt = l.0 - f.0;
        self.v = if now - l.0 > 60 || dt < 4 { 0.0 } else { -((l.1 - f.1) as f32 * 1000.0 / dt as f32).clamp(-12000.0, 12000.0) };
        if self.v > -60.0 && self.v < 60.0 {
            self.v = 0.0;
        }
        self.to = None;
    }
    /// `n` frames later. True if the page reached an end with some speed.
    pub fn step(&mut self, n: u32, max: i32) -> bool {
        if self.held {
            return false;
        }
        let max = max as f32;
        let mut hit = false;
        for _ in 0..n {
            let end = if self.pos < 0.0 { Some(0.0) } else if self.pos > max { Some(max) } else { None };
            if let Some(t) = end.or(self.to) {
                // critically damped
                let w = if end.is_some() { 14.0 } else { 16.0 };
                for _ in 0..4 {
                    self.v += (w * w * (t - self.pos) - 2.0 * w * self.v) * FRAME / 4.0;
                    self.pos += self.v * FRAME / 4.0;
                }
                let (d, v) = (t - self.pos, self.v);
                if d < 0.5 && d > -0.5 && v < 20.0 && v > -20.0 {
                    (self.pos, self.v, self.to) = (t, 0.0, None);
                }
            } else if self.v != 0.0 {
                self.pos += self.v * FRAME;
                self.v *= 0.98346; // 0.998 per ms
                if self.v < 15.0 && self.v > -15.0 {
                    self.v = 0.0;
                }
                if self.pos < 0.0 || self.pos > max {
                    hit |= self.v > 200.0 || self.v < -200.0;
                }
            }
        }
        hit
    }
}

/// Selection of the tab bar: a drop of glass that glides, and follows the finger.
pub struct Tabs {
    pub x: f32,
    v: f32,
    pub to: f32,
    pub held: Option<u8>,
    /// 0 resting pill .. 1 lifted lens
    pub lift: f32,
}

impl Tabs {
    pub const fn new() -> Self {
        Self { x: 0.0, v: 0.0, to: 0.0, held: None, lift: 0.0 }
    }
    pub fn busy(&self) -> bool {
        self.x != self.to || self.v != 0.0 || self.lift != self.want()
    }
    fn want(&self) -> f32 {
        let d = self.x - self.to;
        if self.held.is_some() || d > 0.2 || d < -0.2 { 1.0 } else { 0.0 }
    }
    pub fn step(&mut self, n: u32) {
        for _ in 0..n * 4 {
            let w = if self.held.is_some() { 38.0 } else { 19.0 };
            self.v += (w * w * (self.to - self.x) - 1.6 * w * self.v) * FRAME / 4.0;
            self.x += self.v * FRAME / 4.0;
            self.lift += (self.want() - self.lift) * 0.045;
        }
        let small = |v: f32, e: f32| v < e && v > -e;
        if small(self.to - self.x, 0.002) && small(self.v, 0.05) {
            (self.x, self.v) = (self.to, 0.0);
        }
        if small(self.want() - self.lift, 0.01) {
            self.lift = self.want();
        }
    }
    pub fn at(&self) -> usize {
        round(self.to).clamp(0, 3) as usize
    }
}
