//! Calculator logic.

use super::gfx::Str;
use core::fmt::Write;

pub const KEYS: [&str; 20] = [
    "C", "±", "%", "÷", "7", "8", "9", "×", "4", "5", "6", "−", "1", "2", "3", "+", "0", ".", "←", "=",
];

pub struct Calc {
    pub disp: Str<24>,
    pub acc: Option<f64>,
    pub op: Option<char>,
    fresh: bool,
    pub err: bool,
}

pub fn fmt(v: f64) -> Str<32> {
    let mut s = Str::<32>::new();
    if (v as i64) as f64 == v {
        let _ = write!(s, "{}", v as i64);
    } else {
        let mut t = Str::<32>::new();
        let _ = write!(t, "{:.8}", v);
        let u = t.as_str().trim_end_matches('0').trim_end_matches('.');
        let _ = s.write_str(&u[..u.len().min(14)]);
    }
    s
}

impl Calc {
    pub const fn new() -> Self {
        Self { disp: Str::new(), acc: None, op: None, fresh: true, err: false }
    }

    fn set(&mut self, t: &str) {
        self.disp.clear();
        let _ = self.disp.write_str(t);
    }

    fn cur(&self) -> f64 {
        self.disp.as_str().parse().unwrap_or(0.0)
    }

    fn show(&mut self, v: f64) {
        if v.is_nan() || v > 1e14 || v < -1e14 {
            self.err = true;
            self.set("0");
        } else {
            self.set(fmt(v).as_str());
        }
    }

    pub fn press(&mut self, k: &str) {
        if self.err && k != "C" {
            return;
        }
        if self.disp.as_str().is_empty() {
            self.set("0");
        }
        match k {
            "C" => {
                *self = Self::new();
                self.set("0");
            }
            "←" => {
                if !self.fresh {
                    self.disp.pop();
                    if matches!(self.disp.as_str(), "" | "-") {
                        self.set("0");
                    }
                }
            }
            "±" => self.show(-self.cur()),
            "%" => self.show(self.cur() / 100.0),
            "." => {
                if self.fresh {
                    self.set("0");
                    self.fresh = false;
                }
                if !self.disp.as_str().contains('.') {
                    self.disp.push('.');
                }
            }
            "+" | "−" | "×" | "÷" | "=" => {
                let b = self.cur();
                let r = match (self.acc, self.op) {
                    (Some(a), Some(op)) if !self.fresh => match op {
                        '+' => Some(a + b),
                        '−' => Some(a - b),
                        '×' => Some(a * b),
                        _ if b == 0.0 => None,
                        _ => Some(a / b),
                    },
                    (Some(a), Some(_)) => Some(a),
                    _ => Some(b),
                };
                self.acc = None;
                self.op = None;
                match r {
                    None => self.err = true,
                    Some(v) => {
                        self.show(v);
                        if k != "=" {
                            self.acc = Some(v);
                            self.op = k.chars().next();
                        }
                    }
                }
                self.fresh = true;
            }
            d => {
                if self.fresh || self.disp.as_str() == "0" {
                    self.disp.clear();
                    self.fresh = false;
                }
                if self.disp.as_str().len() < 12 {
                    let _ = self.disp.write_str(d);
                }
            }
        }
    }
}
