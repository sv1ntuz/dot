//! SDK for programs that run on Dot. Implement `App`, name it in `dot_app!`, build and
//! install with `tools/app.sh apps/NAME`. See apps/counter.
#![no_std]
#![allow(dead_code)]

#[path = "../../src/ui/gfx.rs"]
pub mod gfx;
#[path = "../../src/ui/bar.rs"]
pub mod bar;
#[path = "../../src/ui/pkg.rs"]
mod pkg;
#[path = "../../src/proto.rs"]
pub mod proto;
#[path = "../../src/sync.rs"]
pub mod sync;

/// `sfmt!` looks for the text type here.
pub mod ui {
    pub use crate::gfx;
}

use core::arch::asm;
use core::fmt::Write;
use gfx::{Canvas, Rect};
use proto::*;
pub use proto::{H, W};

pub enum Event {
    Down(i32, i32),
    Move(i32, i32),
    Up(i32, i32),
    /// shown (true) or in the background
    Active(bool),
}

/// Everything a program can do besides drawing. Calls without the right do nothing.
pub struct Sys {
    dirty: Rect,
    pub dark: bool,
    /// next call of `App::timer`, ms of `now`
    pub wake_at: Option<u64>,
}

pub trait App {
    fn draw(&mut self, cv: &mut Canvas, sys: &Sys);
    fn event(&mut self, _e: Event, _sys: &mut Sys) {}
    /// `Sys::wake_at` has come. In the background only with the right P_BACKGROUND.
    fn timer(&mut self, _sys: &mut Sys) {}
    /// Once, before the first picture.
    fn start(&mut self, _sys: &mut Sys) {}
}

fn call(nr: u64, a: u64, b: u64, c: u64) -> u64 {
    let r;
    unsafe { asm!("svc #0", in("x8") nr, inlateout("x0") a => r, in("x1") b, in("x2") c, options(nostack)) };
    r
}

fn send(m: &Msg) -> bool {
    call(SYS_SEND, BB as u64, m.as_ptr() as u64, 0) == 0
}

impl Sys {
    /// Ms since the phone was started.
    pub fn now(&self) -> u64 {
        let (t, f): (u64, u64);
        unsafe { asm!("isb", "mrs {}, cntvct_el0", "mrs {}, cntfrq_el0", out(reg) t, out(reg) f, options(nostack)) };
        t / (f / 1000)
    }
    /// Unix time in ms, None while the clock is not set.
    pub fn unix(&self) -> Option<u64> {
        let c = call(SYS_CLOCK, 0, 0, 0);
        (c != 0).then(|| c.wrapping_add(self.now()))
    }
    pub fn redraw(&mut self, r: Rect) {
        self.dirty = self.dirty.or(r).and(Rect::ALL);
    }
    pub fn redraw_all(&mut self) {
        self.dirty = Rect::ALL;
    }
    /// HAP_LIGHT, HAP_CLICK, HAP_HEAVY, HAP_LONG
    pub fn haptic(&self, kind: usize) {
        call(SYS_HAPTIC, kind as u64, 0, 0);
    }
    pub fn notify(&self) {
        send(&msg(M_NOTIFY, &[4]));
    }
    /// Grow the island around the camera, only while this program is on screen. 0, 0: back to rest.
    pub fn island(&self, w: i32, h: i32) {
        send(&msg(M_ISLAND, &[w, h]));
    }
    /// Open another app by number, only while this one is on screen.
    pub fn open(&self, app: usize) {
        send(&msg(M_OPEN, &[app as i32]));
    }
    /// The program's own file (up to 64 KiB) and the clipboard, which all programs share.
    /// The buffers must be static or on the stack, not constants.
    pub fn load(&self, out: &mut [u8]) -> usize {
        self.read(out, F_OWN)
    }
    pub fn save(&self, data: &mut [u8]) -> bool {
        self.write(data, F_OWN)
    }
    pub fn paste(&self, out: &mut [u8]) -> usize {
        self.read(out, F_CLIP)
    }
    pub fn copy(&self, data: &mut [u8]) -> bool {
        self.write(data, F_CLIP)
    }
    fn read(&self, out: &mut [u8], f: u64) -> usize {
        let n = call(SYS_READ, out.as_mut_ptr() as u64, out.len() as u64, f);
        if n as usize <= out.len() { n as usize } else { 0 }
    }
    fn write(&self, data: &mut [u8], f: u64) -> bool {
        call(SYS_WRITE, data.as_mut_ptr() as u64, data.len() as u64, f) == data.len() as u64
    }
    pub fn log(&self, a: core::fmt::Arguments) {
        let mut s = gfx::Str::<200>::new();
        let _ = s.write_fmt(a);
        let mut b = [0u8; 200];
        let t = s.as_str().as_bytes();
        b[..t.len()].copy_from_slice(t);
        call(SYS_LOG, b.as_ptr() as u64, t.len() as u64, 0);
    }
}

/// Time and battery above the program, as in the system's own apps.
fn status(cv: &mut Canvas, s: &Sys) {
    let mut p = [0i32; 8];
    call(SYS_READ, p.as_mut_ptr() as u64, 32, F_PREFS);
    let mut st = [0i32; 16];
    call(SYS_STAT, st.as_mut_ptr() as u64, 0, 0);
    let t = match s.unix() {
        Some(u) => {
            let m = (u as i64 / 60_000 + if p[0] == PREFS_MAGIC { p[4] as i64 } else { 0 }).rem_euclid(1440);
            sfmt!(8, "{}:{:02}", m / 60, m % 60)
        }
        None => sfmt!(8, "--:--"),
    };
    bar::draw(cv, if s.dark { 0xffff_ffff } else { 0xff00_0000 }, t.as_str(), st[ST_BATTERY]);
}

fn dark() -> bool {
    let mut p = [0i32; 8];
    call(SYS_READ, p.as_mut_ptr() as u64, 32, F_PREFS);
    p[0] != PREFS_MAGIC || p[1] != 0
}

/// Called by `dot_app!`.
pub fn run(app: &mut dyn App, fonts: usize, len: usize) -> ! {
    unsafe { gfx::FONTS = core::slice::from_raw_parts(fonts as *const u8, len) };
    let draft = unsafe { core::slice::from_raw_parts_mut(UBUFS as *mut u32, PIXELS) };
    let win = unsafe { core::slice::from_raw_parts_mut(UWIN as *mut u32, PIXELS) };
    let mut s = Sys { dirty: Rect::ALL, dark: dark(), wake_at: None };
    app.start(&mut s);
    let mut finger = None;
    let (mut shown, mut minute) = (false, 0);
    let mut unsent = gfx::rect(0, 0, 0, 0);
    loop {
        let mut m: Msg = [0; 32];
        while call(SYS_POLL, m.as_mut_ptr() as u64, 0, 0) == 1 {
            match m[0] {
                M_TOUCH => {
                    let p = Touches::from_msg(&m).list().first().map(|p| (p.x, p.y));
                    match (finger, p) {
                        (None, Some((x, y))) => app.event(Event::Down(x, y), &mut s),
                        (Some(a), Some((x, y))) if a != (x, y) => app.event(Event::Move(x, y), &mut s),
                        (Some((x, y)), None) => app.event(Event::Up(x, y), &mut s),
                        _ => {}
                    }
                    finger = p;
                }
                M_ACTIVE => {
                    finger = None;
                    shown = m[2] != 0;
                    app.event(Event::Active(m[2] != 0), &mut s);
                }
                M_PREFS => {
                    s.dark = dark();
                    s.redraw_all();
                }
                _ => {}
            }
        }
        if s.wake_at.is_some_and(|t| s.now() >= t) {
            s.wake_at = None;
            app.timer(&mut s);
        }
        let now = s.unix().unwrap_or(0);
        if shown && now / 60_000 != minute {
            minute = now / 60_000;
            s.redraw(gfx::rect(0, 0, W as i32, bar::HEIGHT));
        }
        let r = core::mem::replace(&mut s.dirty, gfx::rect(0, 0, 0, 0));
        if !r.empty() {
            // drawn aside first: a half-finished picture is never seen
            let cv = &mut Canvas { px: &mut *draft, clip: r };
            app.draw(cv, &s);
            if r.y < bar::HEIGHT {
                cv.clip = r;
                status(cv, &s);
            }
            for y in r.y..r.y + r.h {
                let o = y as usize * W + r.x as usize;
                win[o..o + r.w as usize].copy_from_slice(&draft[o..o + r.w as usize]);
            }
            unsent = unsent.or(r);
        }
        let mut t = s.wake_at.map_or(60_000, |w| w.saturating_sub(s.now()).max(1)).min(60_001 - now % 60_000);
        if !unsent.empty() {
            if send(&msg(M_DAMAGE, &[unsent.x, unsent.y, unsent.w, unsent.h])) {
                unsent = gfx::rect(0, 0, 0, 0);
            } else {
                t = 4;
            }
        }
        call(SYS_WAIT, t, 0, 0);
    }
}

/// `dot_app!(MyApp, MyApp { .. });` with a constant initial state.
#[macro_export]
macro_rules! dot_app {
    ($t:ty, $init:expr) => {
        core::arch::global_asm!(".section .text.start, \"ax\"", ".global _start", "_start: bl dot_main", "1: b 1b");
        #[unsafe(no_mangle)]
        extern "C" fn dot_main(fonts: usize, len: usize) -> ! {
            static mut A: $t = $init;
            $crate::run(unsafe { &mut *(&raw mut A) }, fonts, len)
        }
        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo) -> ! {
            unsafe { core::arch::asm!("brk #1", options(noreturn)) }
        }
    };
}
