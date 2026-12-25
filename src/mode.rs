//! Boot modes. Normal starts the whole system. Recovery and diagnostics are the kernel
//! alone with a menu on the text console: they work even when the user programs do not.
//! Vol+ held at start: recovery, Vol-: diagnostics. Or `recovery` / `diag` in the shell.
//! (DFU is Qualcomm's ROM mode, not something an OS provides.)

use crate::proto::Key;
use crate::sync::Global;
use crate::board::{FB_BASE, FB_HEIGHT, FB_STRIDE, FB_WIDTH};
use crate::{arch, display, fb, haptic, kprintln, proc, screen, storage, touch};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Normal,
    Recovery,
    Diagnostics,
    Erasing,
}

struct State {
    mode: Mode,
    pick: usize,
    sure: bool,
    buzz: usize,
    started: bool,
}

static S: Global<State> = Global::new(State { mode: Mode::Normal, pick: 0, sure: false, buzz: 0, started: false });

const RECOVERY: [&str; 4] = ["Start Dot", "Erase settings and files", "Restart", "Power off"];

/// Pictures of tools/mkrec.py: 0 cable, 1..4 menu, 5 "sure?", 6 "erasing", 7 and 8 hints.
static PICS: &[u8] = include_bytes!("recovery.bin");

/// Picture `n` centred at (540, y + h/2); on a white pill if `lit`. Into the console's buffer.
fn pic(n: usize, y: usize, lit: bool) {
    let g = |o: usize| u16::from_le_bytes([PICS[o], PICS[o + 1]]) as usize;
    let e = 4 + n * 8;
    let (w, h, mut at) = (g(e), g(e + 2), g(e + 4) | g(e + 6) << 16);
    let row = |y: usize| (FB_BASE + y * FB_STRIDE) as *mut u32;
    if lit {
        let (x0, x1, y0, y1) = (90i32, 990i32, y as i32 - 28, (y + h) as i32 + 22);
        let r = (y1 - y0) / 2;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let dx = (x0 + r - xx).max(xx - x1 + r + 1).max(0);
                let dy = yy - y0 - r;
                if dx * dx + dy * dy <= r * r {
                    unsafe { row(yy as usize).add(xx as usize).write_volatile(0xffff_ffff) };
                }
            }
        }
    }
    let x0 = (FB_WIDTH - w) / 2;
    let mut i = 0;
    while i < w * h {
        let (n, v) = (PICS[at] as usize, PICS[at + 1] as u32);
        at += 2;
        if v > 0 {
            let v = if lit { 255 - v } else { v };
            for k in i..i + n {
                unsafe { row(y + k / w).add(x0 + k % w).write_volatile(0xff00_0000 | v * 0x10101) };
            }
        }
        i += n;
    }
}

fn black() {
    screen::set(false);
    fb::hide(true); // the log stays off the picture
    let p = FB_BASE as *mut u32;
    for i in 0..FB_HEIGHT * FB_STRIDE / 4 {
        unsafe { p.add(i).write_volatile(0xff00_0000) };
    }
}

fn picture() {
    let s = S.get();
    black();
    pic(0, 330, false);
    pic(7, 1330, false);
    for i in 0..RECOVERY.len() {
        pic(if i == s.pick && s.sure { 5 } else { i + 1 }, 1580 + i * 130, i == s.pick);
    }
    pic(8, 2200, false);
}

/// While the storage thread overwrites everything.
pub fn erasing() {
    arch::critical(|| {
        S.get().mode = Mode::Erasing;
        black();
        pic(6, 1160, false);
    });
}

/// The UI may have shown one more of its pictures after we took the panel.
pub fn poll() {
    if matches!(S.get().mode, Mode::Recovery | Mode::Erasing) && display::front() != FB_BASE {
        display::show(0);
    }
}
const DIAG: [&str; 6] = ["Start Dot", "Vibration", "Touch report", "Storage", "Tasks and load", "Power off"];

fn items() -> &'static [&'static str] {
    if S.get().mode == Mode::Recovery { &RECOVERY } else { &DIAG }
}

fn show() {
    let s = S.get();
    if s.mode == Mode::Recovery {
        return picture();
    }
    fb::clear();
    kprintln!("\n\n=== Dot DIAGNOSTICS ===\n");
    for (i, t) in items().iter().enumerate() {
        kprintln!(" {} {}{}", if i == s.pick { ">" } else { " " }, t, if i == s.pick && s.sure { "  - press Power again" } else { "" });
    }
    kprintln!("\n Vol+ / Vol- choose, Power select\n");
}

/// The text console and a menu.
pub fn enter(m: Mode) {
    let s = S.get();
    (s.mode, s.pick, s.sure) = (m, 0, false);
    screen::set(false);
    show();
}

/// The system was started (or is about to be).
pub fn started() {
    S.get().started = true;
}

fn leave() {
    let s = S.get();
    s.mode = Mode::Normal;
    if !core::mem::replace(&mut s.started, true) {
        proc::init();
    }
    screen::set(true);
}

/// True if the key was for a menu.
pub fn key(k: Key) -> bool {
    let s = S.get();
    if s.mode == Mode::Normal {
        return false;
    }
    if s.mode == Mode::Erasing {
        return true;
    }
    let n = items().len();
    match k {
        Key::Up => (s.pick, s.sure) = ((s.pick + n - 1) % n, false),
        Key::Down => (s.pick, s.sure) = ((s.pick + 1) % n, false),
        Key::Back => return true,
        Key::Ok => match (s.mode, items()[s.pick]) {
            (_, "Start Dot") => {
                leave();
                return true;
            }
            (_, "Erase settings and files") if !s.sure => s.sure = true,
            (_, "Erase settings and files") => {
                s.sure = false;
                storage::ask(storage::ERASE);
                return true;
            }
            (_, "Restart") => storage::ask(storage::REBOOT),
            (_, "Power off") => storage::ask(storage::OFF),
            (_, "Vibration") => {
                haptic::play(s.buzz % 4);
                s.buzz += 1;
                return true;
            }
            (_, "Touch report") => {
                let t = touch::stats();
                kprintln!("touch {}: reports {}, with fingers {}, crc errors {}", if t.ok { "ok" } else { "OFF" }, t.reads, t.active, t.crc_err);
                return true;
            }
            (_, "Storage") => {
                storage::ask(storage::LIST);
                return true;
            }
            _ => {
                crate::sched::ps();
                return true;
            }
        },
    }
    show();
    true
}
