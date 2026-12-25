//! PC simulator: the real display server and the real app code, with a fake kernel in
//! between. Writes PNGs.
//!
//!   cargo run --release -- OUTDIR "tap:540,1300 wait:500 shot"
//! Words: tap:X,Y  swipe:X0,Y0,X1,Y1[,MS]  hold:X,Y / move:X,Y / up  key:ok|back
//! wait:MS  shot (half size)  full (1080x2392)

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

use proto::*;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use ui::gfx::wallpaper;
use ui::{Host, Scr, Ui};

struct Shared {
    now: u64,
    q: Vec<(usize, Msg)>,
    prefs: Prefs,
    clock: i64,
    shots: Vec<u32>,
    shown: usize,
    buzz: u32,
}
type Sh = Rc<RefCell<Shared>>;

fn stat() -> [i32; 16] {
    let mut s = [0; 16];
    s[..9].copy_from_slice(&[183, 2016, 6, 3, 1, 421, 0, 640, 7]);
    s
}

struct Fake(Sh, usize);

impl Fake {
    fn post(&self, to: usize, mut m: Msg) {
        m[1] = self.1 as i32;
        self.0.borrow_mut().q.push((to, m));
    }
}

impl Host for Fake {
    fn now_ms(&self) -> u64 {
        self.0.borrow().now
    }
    fn frame(&self) -> u32 {
        (self.0.borrow().now / 8) as u32
    }
    fn usb(&self) -> (bool, &'static str) {
        (true, "USB: консоль открыта")
    }
    fn log_tail(&self, n: usize, f: &mut dyn FnMut(&str)) {
        for i in 70 - n.min(70)..70 {
            f(&match i % 7 {
                0 => format!("[touch] ldob22 on, 3300 mV ({i})"),
                3 => format!("!!! [usb] example error line {i}"),
                _ => format!("[boot] base 0xa8000000 size 0x4000000 line {i}"),
            });
        }
    }
    fn about(&self, f: &mut dyn FnMut(&str, &str)) {
        for (k, v) in [
            ("Модель", "Nothing Phone (3a)"),
            ("Система", "Dot 0.6.0 (симулятор)"),
            ("Процессор", "Cortex-A720, 2016 МГц"),
            ("Процессы", "7 из 15, каждый в своей памяти"),
            ("Тачскрин", "FT3683G, прошивка 94"),
            ("Экран", "1080 x 2392, 16,7 млн цветов"),
            ("Работает", "0:12:34"),
            ("Загрузка", "только из RAM (fastboot boot)"),
        ] {
            f(k, v);
        }
    }
    fn tasks(&self, f: &mut dyn FnMut(&str, &str, u32, u64)) {
        for (i, j) in ["idle", "usb", "input", "shell", "touch", "launchd", "backboardd", "springboard", "timer", "tasks"].iter().enumerate() {
            f(j, "спит", if i == 0 { 812 } else { 31 }, 2_100);
        }
    }
    fn touch(&self) -> (bool, u32, u32, u32) {
        (true, 421, 0, 640)
    }
    fn open(&mut self, app: usize) {
        self.post(BB, msg(M_OPEN, &[app as i32]));
    }
    fn save_prefs(&mut self, p: Prefs) {
        self.0.borrow_mut().prefs = p;
        for j in 1..NJOBS {
            self.post(j, msg(M_PREFS, &[]));
        }
    }
    fn set_clock(&mut self, c: i64) {
        self.0.borrow_mut().clock = c;
        for j in 1..NJOBS {
            self.post(j, msg(M_PREFS, &[]));
        }
    }
    fn notify(&mut self, k: i32) {
        self.post(BB, msg(M_NOTIFY, &[k]));
    }
    fn save(&mut self, _: [i32; 8]) {}
    fn reboot(&mut self) {
        println!("[sim] reboot");
    }
    fn battery(&self) -> i32 {
        bb::Sys::stat(self)[ST_BATTERY]
    }
    fn grant(&mut self, slot: usize, rights: u32) {
        println!("[sim] grant {slot} {rights:#x}");
        fake_package(true);
        let p = self.0.borrow().prefs;
        Host::save_prefs(self, p);
    }
    fn uninstall(&mut self, _: usize) {
        ui::pkg::set(&[0; 256]);
        let p = self.0.borrow().prefs;
        Host::save_prefs(self, p);
    }
    fn factory_reset(&mut self) {
        println!("[sim] factory reset");
    }
    fn power_off(&mut self) {
        println!("[sim] power off");
    }
    fn haptic(&mut self, _: usize) {
        self.0.borrow_mut().buzz += 1;
    }
    fn shot(&self, i: usize, f: &mut dyn FnMut(&[u32])) {
        let n = SHOT_W * SHOT_H;
        f(&self.0.borrow().shots[i * n..(i + 1) * n]);
    }
}

impl bb::Sys for Fake {
    fn idle(&mut self, _: bool) {}
    fn now(&self) -> u64 {
        self.0.borrow().now
    }
    fn send(&mut self, job: usize, m: &Msg) -> bool {
        self.post(job, *m);
        true
    }
    fn stat(&self) -> [i32; 16] {
        let mut s = {
        stat()
        };
        s[ST_BATTERY] = std::env::var("DOT_BATT").ok().and_then(|v| v.parse().ok()).unwrap_or(-1);
        s
    }
    fn save_prefs(&mut self, p: &Prefs) {
        Host::save_prefs(self, *p);
    }
    fn power(&mut self, off: bool) {
        println!("[sim] power {off}");
    }
    fn haptic(&mut self, _: usize) {
        self.0.borrow_mut().buzz += 1;
    }
    fn vsync(&self) -> (u32, usize) {
        ((self.0.borrow().now / 8) as u32, 3)
    }
    fn flip(&mut self, i: usize, _: bool) -> u32 {
        self.0.borrow_mut().shown = i;
        (self.0.borrow().now / 8) as u32
    }
}

struct Proc {
    ui: Ui,
    win: Vec<u32>,
    buf: Vec<u32>,
}

struct Run {
    sh: Sh,
    p: Vec<Option<Proc>>,
    dead: Vec<u32>,
    bb: bb::Bb,
    fb: [Vec<u32>; 3],
    b: [Vec<u32>; 5],
    worst: u64,
    scroll: Vec<u64>,
}

fn us() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as u64
}

impl Run {
    fn spawn(&mut self, j: usize) {
        let scr = if j == SB { Scr::Home } else { ui::APPS.get(j - APP0).map_or(Scr::Calc, |a| a.1) };
        let mut u = Ui::new(scr);
        let s = self.sh.borrow();
        u.set_prefs(&s.prefs);
        u.set_clock(s.clock);
        drop(s);
        self.p[j] = Some(Proc { ui: u, win: vec![0; PIXELS], buf: vec![0; PIXELS * JOBS[j].bufs] });
        self.sh.borrow_mut().q.push((BB, msg(M_STARTED, &[j as i32])));
    }

    fn bb<R>(&mut self, f: impl FnOnce(&mut bb::Bb, &mut bb::Bufs, &mut Fake) -> R) -> R {
        let [wall, lock, cc, aux, back] = &mut self.b;
        let mut shots = std::mem::take(&mut self.sh.borrow_mut().shots);
        let [f0, f1, f2] = &mut self.fb;
        let mut b = bb::Bufs {
            fb: [f0, f1, f2],
            back,
            shots: &mut shots,
            wall,
            lock,
            cc,
            aux,
            win: std::array::from_fn(|j| self.p[j].as_ref().map_or(&self.dead[..], |p| &p.win[..])),
        };
        let r = f(&mut self.bb, &mut b, &mut Fake(self.sh.clone(), BB));
        self.sh.borrow_mut().shots = shots;
        r
    }

    fn round(&mut self) {
        for _ in 0..4 {
            let q = std::mem::take(&mut self.sh.borrow_mut().q);
            for (to, m) in q {
                match (to, m[0]) {
                    (LAUNCHD, M_OPEN) => self.spawn(m[2] as usize),
                    (LAUNCHD, M_KILL) => {
                        self.p[m[2] as usize] = None;
                        self.sh.borrow_mut().q.push((BB, msg(M_DIED, &[m[2], 1])));
                    }
                    (BB, M_PREFS) => {
                        let (p, c) = (self.sh.borrow().prefs, self.sh.borrow().clock);
                        self.bb.set_prefs(&p);
                        self.bb.set_clock(c);
                    }
                    (BB, _) => self.bb(|b, f, s| b.message(&m, f, s)),
                    _ => {
                        let mut h = Fake(self.sh.clone(), to);
                        let now = h.now_ms();
                        let Some(p) = &mut self.p[to] else { continue };
                        match m[0] {
                            M_TOUCH => p.ui.touch(Touches::from_msg(&m), &mut p.buf, &mut h),
                            M_KEY => p.ui.key(Key::Down, &mut h),
                            M_ACTIVE if p.ui.active() != (m[2] != 0) => p.ui.set_active(m[2] != 0, now),
                            M_PREFS => {
                                let s = self.sh.borrow();
                                p.ui.set_prefs(&s.prefs);
                                p.ui.set_clock(s.clock);
                            }
                            _ => {}
                        }
                    }
                }
            }
            for j in SB..NJOBS {
                let mut h = Fake(self.sh.clone(), j);
                let Some(p) = &mut self.p[j] else { continue };
                p.ui.tick(&mut h);
                if let (Some(w), true) = (p.ui.take_wall(), j == SB) {
                    wallpaper(w, &mut p.buf[..PIXELS]);
                }
                let t = us();
                let clip = ui::view::render(&mut p.ui, &mut p.buf, &mut p.win, &h);
                if !clip.empty() {
                    if p.ui.flying() {
                        self.scroll.push(us() - t);
                    }
                    h.post(BB, msg(M_DAMAGE, &[clip.x, clip.y, clip.w, clip.h]));
                }
            }
        }
        self.bb(|b, f, s| b.frame(f, s, &us));
        self.worst = self.worst.max(self.bb.slow_us as u64);
    }

    fn wait(&mut self, ms: u64) {
        let end = self.sh.borrow().now + ms;
        while self.sh.borrow().now < end {
            self.sh.borrow_mut().now += 8;
            self.round();
        }
    }

    fn touch(&mut self, t: Touches) {
        self.sh.borrow_mut().q.push((BB, t.msg()));
        self.wait(8);
    }
}

fn png(path: &str, w: usize, h: usize, rgb: &[u8]) {
    let mut p = std::process::Command::new("python3")
        .args(["-c", "import sys;from PIL import Image;Image.frombytes('RGB',(int(sys.argv[2]),int(sys.argv[3])),sys.stdin.buffer.read()).save(sys.argv[1])", path, &w.to_string(), &h.to_string()])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(rgb).unwrap();
    assert!(p.wait().unwrap().success());
}

fn main() {
    std::thread::Builder::new().stack_size(64 << 20).spawn(run).unwrap().join().unwrap();
}

fn fake_package(decided: bool) {
    let mut b = [0u8; 256];
    b[0] = 1;
    b[4] = decided as u8;
    b[8] = 7;
    b[12..15].copy_from_slice(&[0x9a, 0x4d, 0xe0]);
    b[16..30].copy_from_slice("Счётчик".as_bytes());
    ui::pkg::set(&b);
}

fn run() {
    if std::env::var_os("DOT_PKG").is_some() {
        fake_package(false);
    }
    let a: Vec<String> = std::env::args().collect();
    std::fs::create_dir_all(&a[1]).unwrap();
    let sh = Rc::new(RefCell::new(Shared { now: 754_000, q: vec![], prefs: {
        let mut p = PREFS0;
        // the first-start assistant only on request
        if std::env::var_os("DOT_SETUP").is_none() {
            p[5] |= 4;
        }
        p
    }, clock: 1798049460_000 - 754_000, shots: vec![0; NSHOTS * SHOT_W * SHOT_H], shown: 0, buzz: 0 }));
    let v = || vec![0u32; PIXELS];
    let mut r = Run { sh: sh.clone(), p: (0..NJOBS).map(|_| None).collect(), dead: v(), bb: bb::Bb::new(), fb: [v(), v(), v()], b: [v(), v(), v(), v(), v()], worst: 0, scroll: vec![] };
    r.bb.start_locked();
    let prefs = sh.borrow().prefs;
    r.bb.set_prefs(&prefs);
    r.bb.set_clock(sh.borrow().clock);
    bb::draw_labels(&mut r.b[3]);
    r.spawn(SB);
    r.wait(100);
    let mut n = 0;
    for w in a[2].split_whitespace() {
        let (cmd, arg) = w.split_once(':').unwrap_or((w, ""));
        let v: Vec<i32> = arg.split(',').filter_map(|x| x.parse().ok()).collect();
        match cmd {
            "tap" => {
                r.touch(Touches::one(v[0], v[1]));
                r.touch(Touches::one(v[0], v[1]));
                r.touch(Touches::NONE);
            }
            "hold" | "move" => r.touch(Touches::one(v[0], v[1])),
            "up" => r.touch(Touches::NONE),
            "swipe" => {
                let k = v.get(4).map_or(20, |ms| (ms / 8).max(1));
                for i in 0..=k {
                    r.touch(Touches::one(v[0] + (v[2] - v[0]) * i / k, v[1] + (v[3] - v[1]) * i / k));
                }
                r.touch(Touches::NONE);
            }
            "key" => {
                let m = msg(M_KEY, &[if arg == "ok" { Key::Ok as i32 } else { Key::Back as i32 }]);
                r.sh.borrow_mut().q.push((BB, m));
                r.wait(8);
            }
            "wait" => r.wait(v[0] as u64),
            "shot" | "full" => {
                r.wait(8);
                // every window must equal a full redraw
                for j in SB..NJOBS {
                    let h = Fake(r.sh.clone(), j);
                    let Some(p) = &mut r.p[j] else { continue };
                    let old = p.win.clone();
                    p.ui.redraw();
                    ui::view::render(&mut p.ui, &mut p.buf, &mut p.win, &h);
                    let bad = old.iter().zip(&p.win).filter(|(a, b)| a != b).count();
                    if bad > 0 {
                        println!("  shot {n}: {bad} stale pixels in {}", JOBS[j].name);
                    }
                }
                let fb = &r.fb[r.sh.borrow().shown];
                let k = if cmd == "full" { 1 } else { 2 };
                let mut rgb = Vec::new();
                for y in 0..H / k {
                    for x in 0..W / k {
                        let mut s = [0u32; 3];
                        for yy in 0..k {
                            for xx in 0..k {
                                let c = fb[(y * k + yy) * W + x * k + xx];
                                for (v, sh) in s.iter_mut().zip([16, 8, 0]) {
                                    *v += c >> sh & 255;
                                }
                            }
                        }
                        rgb.extend(s.map(|v| (v / (k * k) as u32) as u8));
                    }
                }
                png(&format!("{}/{n:02}.png", a[1]), W / k, H / k, &rgb);
                n += 1;
            }
            _ => panic!("unknown word {w}"),
        }
    }
    if !r.scroll.is_empty() {
        println!("scrolling: {} frames, {} us on average, worst {}", r.scroll.len(), r.scroll.iter().sum::<u64>() / r.scroll.len() as u64, r.scroll.iter().max().unwrap());
    }
    println!("slowest frame {} us, {} taps felt", r.worst, r.sh.borrow().buzz);
}
