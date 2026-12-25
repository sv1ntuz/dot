//! All user processes of Dot in one binary, like a shared cache: the kernel starts it
//! once per job and passes the job number. launchd, backboardd, springboard, apps.
#![no_std]
#![no_main]
#![allow(static_mut_refs)]

#[path = "../../src/bb.rs"]
mod bb;
#[path = "../../src/proto.rs"]
mod proto;
#[path = "../../src/rows.rs"]
mod rows;
#[path = "../../src/sync.rs"]
#[allow(dead_code)]
mod sync;
#[path = "../../src/ui/mod.rs"]
#[allow(dead_code)]
mod ui;

use core::arch::{asm, global_asm};
use proto::*;
use ui::gfx::wallpaper;
use ui::{Host, Scr, Ui};

global_asm!(".section .text.start, \"ax\"", ".global _start", "_start: bl umain", "1: b 1b");

fn sys(nr: u64, a: u64, b: u64, c: u64) -> u64 {
    let r;
    unsafe { asm!("svc #0", in("x8") nr, inlateout("x0") a => r, in("x1") b, in("x2") c, options(nostack)) };
    r
}

fn now_us() -> u64 {
    let (t, f): (u64, u64);
    unsafe { asm!("isb", "mrs {}, cntvct_el0", "mrs {}, cntfrq_el0", out(reg) t, out(reg) f, options(nostack)) };
    // f is 19.2 MHz: exact in two steps without 128-bit arithmetic
    t / f * 1_000_000 + t % f * 1_000_000 / f
}

fn send(job: usize, m: &Msg) -> bool {
    sys(SYS_SEND, job as u64, m.as_ptr() as u64, 0) == 0
}

fn poll() -> Option<Msg> {
    let mut m: Msg = [0; 32];
    (sys(SYS_POLL, m.as_mut_ptr() as u64, 0, 0) == 1).then_some(m)
}

fn wait(ms: u64) {
    sys(SYS_WAIT, ms, 0, 0);
}

macro_rules! log {
    ($($a:tt)*) => {{
        let s = sfmt!(200, $($a)*);
        // the kernel only reads our private memory, so the text must be on the stack
        sys(SYS_LOG, s.as_str().as_ptr() as u64, s.as_str().len() as u64, 0);
    }};
}

fn read<const N: usize>(which: u64) -> Option<[i32; N]> {
    let mut v = [0i32; N];
    (sys(SYS_READ, v.as_mut_ptr() as u64, N as u64 * 4, which) == N as u64 * 4).then_some(v)
}

fn stat() -> [i32; 16] {
    let mut s = [0; 16];
    sys(SYS_STAT, s.as_mut_ptr() as u64, 0, 0);
    s
}

fn pixels(va: usize) -> &'static mut [u32] {
    unsafe { core::slice::from_raw_parts_mut(va as *mut u32, PIXELS) }
}

fn crash() {
    log!("test: writing to the kernel's memory");
    unsafe { (0xA800_0000usize as *mut u32).write_volatile(0xdead) };
}

#[unsafe(no_mangle)]
extern "C" fn umain(job: usize, generation: u64) -> ! {
    match job {
        LAUNCHD => launchd(),
        BB => backboardd(generation),
        SB => app(Scr::Home),
        _ => app(ui::APPS[job - APP0].1),
    }
}

// ---------------------------------------------------------------- launchd

fn launchd() -> ! {
    let mut due = [0u64; NJOBS]; // when to start it, 0 = not at all
    let mut fails = [0u32; NJOBS];
    let mut started = [0u64; NJOBS];
    let alive = sys(SYS_ALIVE, 0, 0, 0);
    log!("starting the system");
    for (j, job) in JOBS.iter().enumerate().skip(1) {
        if job.keep && alive >> j & 1 == 0 {
            due[j] = 1;
        }
    }
    loop {
        let now = now_us() / 1000;
        let mut next = 60_000;
        for j in 1..NJOBS {
            if due[j] == 0 {
                continue;
            }
            if due[j] > now {
                next = next.min(due[j] - now);
                continue;
            }
            due[j] = 0;
            started[j] = now;
            sys(SYS_SPAWN, j as u64, 0, 0);
            if j == BB {
                // a new display server has to learn what is running
                let a = sys(SYS_ALIVE, 0, 0, 0);
                for k in (SB..NJOBS).filter(|k| a >> k & 1 != 0) {
                    send(BB, &msg(M_STARTED, &[k as i32]));
                }
            } else {
                send(BB, &msg(M_STARTED, &[j as i32]));
            }
        }
        wait(next);
        while let Some(m) = poll() {
            let j = m[2] as usize;
            match m[0] {
                M_OPEN if m[1] as usize == BB && j < NJOBS => due[j] = 1,
                M_KILL if m[1] as usize == BB && j >= APP0 && j < NJOBS => {
                    sys(SYS_KILL, j as u64, 0, 0);
                }
                M_DIED if m[1] == 0 && j < NJOBS => {
                    if j != BB {
                        send(BB, &m);
                    }
                    if JOBS[j].keep {
                        let now = now_us() / 1000;
                        fails[j] = if now - started[j] > 10_000 { 0 } else { fails[j] + 1 };
                        let d = 100 << fails[j].min(6);
                        due[j] = now + d;
                        log!("{} died, starting it again in {} ms", JOBS[j].name, d);
                    }
                }
                M_CRASH => crash(),
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------- backboardd

struct Server;

impl bb::Sys for Server {
    fn now(&self) -> u64 {
        now_us() / 1000
    }
    fn send(&mut self, job: usize, m: &Msg) -> bool {
        send(job, m)
    }
    fn stat(&self) -> [i32; 16] {
        stat()
    }
    fn save_prefs(&mut self, p: &Prefs) {
        let p = *p;
        sys(SYS_WRITE, p.as_ptr() as u64, 32, F_PREFS);
    }
    fn power(&mut self, off: bool) {
        sys(SYS_POWER, off as u64, 0, 0);
    }
    fn haptic(&mut self, kind: usize) {
        haptic(kind);
    }
    fn vsync(&self) -> (u32, usize) {
        let v = sys(SYS_FRAME, 0, 0, 0);
        (v as u32, (v >> 32) as usize)
    }
    fn flip(&mut self, i: usize, moving: bool) -> u32 {
        sys(SYS_FLIP, i as u64, moving as u64, 0) as u32
    }
    fn idle(&mut self, on: bool) {
        sys(SYS_ASLEEP, on as u64, 0, 0);
    }
}

static mut QUIET: bool = false; // "Вибрация" is off

fn haptic(kind: usize) {
    if unsafe { !QUIET } {
        sys(SYS_HAPTIC, kind as u64, 0, 0);
    }
}

fn load_prefs() -> Option<Prefs> {
    static mut B: [u8; 64 * NEXT] = [0; 64 * NEXT];
    let b = unsafe { &mut *(&raw mut B) };
    sys(SYS_PKGS, b.as_mut_ptr() as u64, b.len() as u64, 0);
    ui::pkg::set(b);
    let p: Prefs = read(F_PREFS)?;
    unsafe { QUIET = p[5] & 2 != 0 };
    Some(p)
}

fn backboardd(generation: u64) -> ! {
    static mut S: bb::Bb = bb::Bb::new();
    let s = unsafe { &mut S };
    let (_, fbo) = (0, 0xE394_0000usize & (BLOCK - 1));
    let mut b = bb::Bufs {
        fb: core::array::from_fn(|i| pixels(UFB + fbo + i * FB_STEP)),
        wall: pixels(UBUFS),
        lock: pixels(UBUFS + PIXELS * 4),
        cc: pixels(UBUFS + PIXELS * 8),
        aux: pixels(UBUFS + PIXELS * 12),
        back: pixels(UBUFS + PIXELS * 16),
        shots: unsafe { core::slice::from_raw_parts_mut(USHOTS as *mut u32, NSHOTS * SHOT_W * SHOT_H) },
        win: core::array::from_fn(|j| &*pixels(UALL + j.max(SB) * USTEP)),
    };
    bb::draw_labels(b.aux);
    if let Some(p) = load_prefs() {
        s.set_prefs(&p);
    }
    s.set_clock(sys(SYS_CLOCK, 0, 0, 0) as i64);
    // the marker file tells a first start from a restart after a crash
    let mark = [generation as i32];
    if generation == 1 && read::<1>(F_OWN) != Some(mark) {
        s.start_locked();
    }
    sys(SYS_WRITE, mark.as_ptr() as u64, 4, F_OWN);
    log!("display server up");
    let mut report = now_us();
    loop {
        while let Some(m) = poll() {
            match m[0] {
                M_PREFS => {
                    if let Some(p) = load_prefs() {
                        s.set_prefs(&p);
                    }
                    bb::draw_labels(b.aux);
                    s.set_clock(sys(SYS_CLOCK, 0, 0, 0) as i64);
                }
                M_CRASH => crash(),
                _ => s.message(&m, &mut b, &mut Server),
            }
        }
        let t = s.frame(&mut b, &mut Server, &now_us);
        if now_us() - report > 5_000_000 && s.frames > 60 {
            log!("{} frames, slowest {} us; moving {}: {} us each, {} missed", s.frames, s.slow_us, s.nmove, s.sum_us / s.nmove.max(1), s.missed);
            (s.sum_us, s.nmove, s.missed) = (0, 0, 0);
            s.frames = 0;
            s.slow_us = 0;
            report = now_us();
        }
        wait(t);
    }
}

// ---------------------------------------------------------------- apps

const TEXT: usize = 32 * 1024;
static mut TXT: [u8; TEXT] = [0; TEXT];
static mut TXT_N: usize = 0;
static mut TXT_AT: u64 = 0;

/// Text from the kernel, asked for at most twice a second.
fn text(nr: u64) -> &'static str {
    unsafe {
        let now = now_us() / 1000;
        if TXT_N == 0 || now - TXT_AT > 450 {
            let n = sys(nr, TXT.as_mut_ptr() as u64, TEXT as u64, 0);
            TXT_N = if n as usize <= TEXT { n as usize } else { 0 };
            TXT_AT = now;
        }
        core::str::from_utf8(&TXT[..TXT_N]).unwrap_or("")
    }
}

struct App {
    st: [i32; 16],
}

impl Host for App {
    fn now_ms(&self) -> u64 {
        now_us() / 1000
    }
    fn frame(&self) -> u32 {
        sys(SYS_FRAME, 0, 0, 0) as u32
    }
    fn usb(&self) -> (bool, &'static str) {
        let s = self.st[ST_USB];
        (s >= 2, ["USB выключен", "USB: ждём компьютер", "USB: подключён", "USB: консоль открыта"][s.clamp(0, 3) as usize])
    }
    fn log_tail(&self, n: usize, f: &mut dyn FnMut(&str)) {
        let t = text(SYS_LOGTAIL);
        let lines = || t.split('\n').map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty() && !l.starts_with("R "));
        let all = lines().count();
        lines().skip(all.saturating_sub(n)).for_each(f);
    }
    fn about(&self, f: &mut dyn FnMut(&str, &str)) {
        for l in text(SYS_ABOUT).lines() {
            if let Some((k, v)) = l.split_once('\t') {
                f(k, v);
            }
        }
    }
    fn tasks(&self, f: &mut dyn FnMut(&str, &str, u32, u64)) {
        for l in text(SYS_TASKS).lines() {
            let mut p = l.split('\t');
            if let (Some(n), Some(s), Some(a), Some(b)) = (p.next(), p.next(), p.next(), p.next()) {
                f(n, s, a.parse().unwrap_or(0), b.parse().unwrap_or(0));
            }
        }
    }
    fn touch(&self) -> (bool, u32, u32, u32) {
        let s = &self.st;
        (s[ST_TOUCH] != 0, s[ST_TOUCHES] as u32, s[ST_BAD] as u32, s[ST_READ_US] as u32)
    }
    fn open(&mut self, app: usize) {
        send(BB, &msg(M_OPEN, &[app as i32]));
    }
    fn save_prefs(&mut self, p: Prefs) {
        sys(SYS_WRITE, p.as_ptr() as u64, 32, F_PREFS);
    }
    fn set_clock(&mut self, at_boot: i64) {
        sys(SYS_SETCLOCK, at_boot as u64, 0, 0);
    }
    fn notify(&mut self, kind: i32) {
        send(BB, &msg(M_NOTIFY, &[kind]));
    }
    fn save(&mut self, v: [i32; 8]) {
        sys(SYS_WRITE, v.as_ptr() as u64, 32, F_OWN);
    }
    fn reboot(&mut self) {
        sys(SYS_POWER, 0, 0, 0);
    }
    fn battery(&self) -> i32 {
        self.st[ST_BATTERY]
    }
    fn grant(&mut self, slot: usize, rights: u32) {
        sys(SYS_GRANT, slot as u64, rights as u64, 0);
    }
    fn uninstall(&mut self, slot: usize) {
        sys(SYS_UNINSTALL, slot as u64, 0, 0);
    }
    fn factory_reset(&mut self) {
        sys(SYS_POWER, 2, 0, 0);
    }
    fn power_off(&mut self) {
        sys(SYS_POWER, 1, 0, 0);
    }
    fn haptic(&mut self, kind: usize) {
        haptic(kind);
    }
    fn shot(&self, i: usize, f: &mut dyn FnMut(&[u32])) {
        // mapped for the Photos app only
        f(unsafe { core::slice::from_raw_parts((USHOTS + i % NSHOTS * SHOT_W * SHOT_H * 4) as *const u32, SHOT_W * SHOT_H) });
    }
}

fn app(scr: Scr) -> ! {
    static mut U: Ui = Ui::new(Scr::Home);
    let u = unsafe { &mut U };
    *u = Ui::new(scr);
    let win = pixels(UWIN);
    let job = if scr == Scr::Home { SB } else { APP0 + ui::APPS.iter().position(|a| a.1 == scr).unwrap_or(0) };
    let paint = scr == Scr::Paint;
    // wallpaper (home), sheet (paint) or a long page, and last the draft (ui/view.rs)
    let buf = unsafe { core::slice::from_raw_parts_mut(UBUFS as *mut u32, JOBS[job].bufs * PIXELS) };
    let mut h = App { st: stat() };
    let prefs = |u: &mut Ui| {
        if let Some(p) = load_prefs() {
            u.set_prefs(&p);
        }
        u.set_clock(sys(SYS_CLOCK, 0, 0, 0) as i64);
    };
    prefs(u);
    if paint {
        let n = sys(SYS_READ, buf.as_mut_ptr() as u64, PIXELS as u64 * 4, F_OWN);
        if n == PIXELS as u64 * 4 {
            u.keep_paper();
        }
    } else if let Some(v) = read(F_OWN) {
        u.load(v);
    }
    let mut unsent = ui::gfx::rect(0, 0, 0, 0);
    let mut sec = 0;
    let mut drawn = 0;
    // scrolling: frames, time in all, slowest, missed, when last
    let mut fly = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut on_air = false;
    loop {
        while let Some(m) = poll() {
            match m[0] {
                M_TOUCH => u.touch(Touches::from_msg(&m), buf, &mut h),
                M_KEY => u.key(if m[2] == Key::Up as i32 { Key::Up } else { Key::Down }, &mut h),
                M_ACTIVE => {
                    let on = m[2] != 0;
                    if on != u.active() {
                        u.set_active(on, h.now_ms());
                        if paint && !on && u.paper_used() {
                            sys(SYS_WRITE, buf.as_ptr() as u64, PIXELS as u64 * 4, F_OWN);
                        }
                    }
                }
                M_PREFS => prefs(u),
                M_CRASH => crash(),
                _ => {}
            }
        }
        let f = h.frame();
        if !u.flying() && fly.0 > 60 {
            log!("scrolling: {} frames, {} us each, slowest {} us, {} missed", fly.0, fly.1 / fly.0, fly.2, fly.3);
            fly = (0, 0, 0, 0, 0);
        }
        if u.flying() && f == drawn {
            wait(1); // one picture per frame of the panel is enough
            continue;
        }
        if u.flying() {
            if on_air {
                fly.3 += f.wrapping_sub(drawn).saturating_sub(1) as u64;
            }
            fly.0 += 1;
        }
        on_air = u.flying();
        let t0 = now_us();
        drawn = f;
        let now = h.now_ms();
        if now / 1000 != sec || scr == Scr::Test {
            sec = now / 1000;
            h.st = stat();
        }
        u.tick(&mut h);
        if let Some(w) = u.take_wall() {
            if scr == Scr::Home {
                wallpaper(w, &mut buf[..PIXELS]);
            }
        }
        unsent = unsent.or(ui::view::render(u, buf, win, &h));
        if on_air {
            fly.4 = now_us();
            fly.1 += fly.4 - t0;
            fly.2 = fly.2.max(fly.4 - t0);
        }
        let mut t = u.pace(h.now_ms());
        if !unsent.empty() {
            if send(BB, &msg(M_DAMAGE, &[unsent.x, unsent.y, unsent.w, unsent.h])) {
                unsent = ui::gfx::rect(0, 0, 0, 0);
            } else {
                t = 4; // display server busy or restarting: tell it later
            }
        }
        wait(t);
    }
}

#[panic_handler]
fn panic(i: &core::panic::PanicInfo) -> ! {
    log!("!!! panic: {}", i);
    // a fault, so that launchd and the user hear about it
    unsafe { asm!("brk #1", options(noreturn)) }
}
