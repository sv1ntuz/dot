//! User processes: every job runs at EL0 in its own address space, sees only its own
//! memory, talks to the others through messages and to the kernel through `svc`.
//! A crash ends that process and nothing else; launchd starts it again.

use core::fmt::Write;

use crate::proto::*;
use crate::sync::Global;
use crate::{arch, cpu, fs, kprintln, log, package, sched, touch, usb};

static BUILTIN: &[u8] = include_bytes!("../out/user.bin");

const Q: usize = 64;

struct Proc {
    alive: bool,
    tid: usize,
    data: usize,
    bufs: usize,
    win: usize,
    q: [Msg; Q],
    head: usize,
    tail: usize,
    denied: u32,
    active: bool, // on screen, as backboardd says
}

/// Code and first data of an installed program.
#[derive(Clone, Copy)]
struct Ext {
    text: usize,
    tmpl: usize,
    data: usize,
    entry: u64,
}
static EXT: Global<[Ext; NEXT]> = Global::new([Ext { text: 0, tmpl: 0, data: 0, entry: 0 }; NEXT]);
const EXT0: usize = APP0 + NBUILT;

const P0: Proc = Proc { alive: false, tid: 0, data: 0, bufs: 0, win: 0, q: [[0; 32]; Q], head: 0, tail: 0, denied: 0, active: false };
static P: Global<[Proc; NJOBS]> = Global::new([P0; NJOBS]);

struct Img {
    text: usize, // physical
    tmpl: usize, // initial data, physical
    data: usize,
    entry: u64,
    gen_: u64,
    fonts: [u64; 2], // where they are in the image, length
    relaunch: bool,
}
static IMG: Global<Img> = Global::new(Img { text: 0, tmpl: 0, data: 0, entry: 0, gen_: 0, fonts: [0; 2], relaunch: false });
const IMG_MAX: usize = 3 * BLOCK;

/// (unix ms - uptime ms), 0 = unknown
static CLOCK: Global<i64> = Global::new(0);

// ---------------------------------------------------------------- memory

/// RAM nobody uses once ABL is gone, in 2 MiB blocks; ABL's DTB lies between the first
/// two, the third is a small part of the 4 GiB bank ABL's /memory node lists.
const POOL: [(usize, usize); 3] = [(0xAC00_0000, 0xB700_0000), (0xB800_0000, 0xBF00_0000), (0x9_0000_0000, 0x9_1E00_0000)];
const SHOTS: usize = 0x9_1E00_0000;
const SHOTS_LEN: usize = 24 << 20;
static FREE: Global<(usize, usize)> = Global::new((0, POOL[0].0));

fn alloc(bytes: usize) -> usize {
    let n = FREE.get();
    let len = bytes.div_ceil(BLOCK) * BLOCK;
    while n.1 + len > POOL[n.0].1 {
        n.0 += 1; // panics if both are used up: sizes are fixed at build time
        n.1 = POOL[n.0].0;
    }
    let a = n.1;
    n.1 += len;
    a
}

pub fn map_pool() {
    for (a, b) in POOL {
        arch::map_ram(a, b - a);
    }
    arch::map_ram(fs::BASE, fs::LEN);
    arch::map_ram(SHOTS, SHOTS_LEN);
}

pub fn init() {
    let i = IMG.get();
    i.text = alloc(IMG_MAX);
    i.tmpl = alloc(BLOCK);
    for (j, job) in JOBS.iter().enumerate() {
        let p = &mut P.get()[j];
        p.data = alloc(BLOCK);
        if job.bufs > 0 {
            p.bufs = alloc(job.bufs * PIXELS * 4);
        }
        if j >= SB {
            p.win = alloc(PIXELS * 4);
        }
    }
    for (k, e) in EXT.get().iter_mut().enumerate() {
        (e.text, e.tmpl) = (alloc(BLOCK), alloc(BLOCK));
        if package::slot(k).len > 0 {
            load_package(k);
        }
    }
    for (j, job) in JOBS.iter().enumerate() {
        let p = &P.get()[j];
        arch::user_table(j);
        if j >= EXT0 {
            arch::user_map(j, UBASE, EXT.get()[j - EXT0].text, BLOCK, arch::U_CODE);
            arch::user_map(j, USHARED, i.text, IMG_MAX, arch::U_READ);
        } else {
            arch::user_map(j, UBASE, i.text, IMG_MAX, arch::U_CODE);
        }
        arch::user_map(j, UDATA, p.data, BLOCK, arch::U_DATA);
        if p.bufs != 0 {
            arch::user_map(j, UBUFS, p.bufs, job.bufs * PIXELS * 4, arch::U_DATA);
        }
        if p.win != 0 {
            arch::user_map(j, UWIN, p.win, PIXELS * 4, arch::U_DATA);
        }
        if job.ent & E_DISPLAY != 0 {
            let fb = crate::board::FB_BASE & !(BLOCK - 1);
            arch::user_map(j, UFB, fb, crate::board::FB_BASE - fb + crate::display::LEN, arch::U_FB);
            arch::user_map(j, USHOTS, SHOTS, SHOTS_LEN, arch::U_DATA);
            for k in SB..NJOBS {
                arch::user_map(j, UALL + k * USTEP, P.get()[k].win, PIXELS * 4, arch::U_READ);
            }
        }
    }
    for (j, _) in JOBS.iter().enumerate().filter(|(_, j)| j.ent & E_SHOTS != 0) {
        arch::user_map(j, USHOTS, SHOTS, SHOTS_LEN, arch::U_READ);
    }
    let used = FREE.get();
    kprintln!("[proc] {} jobs, memory up to {:#x}", NJOBS, used.1);
    if install(BUILTIN) {
        spawn(LAUNCHD);
    }
}

/// Check a user image and unpack it: (length of its data, entry).
fn unpack(b: &[u8], text_at: usize, max: usize, tmpl: usize) -> Option<(usize, u64)> {
    let r = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
    if b.len() < 64 || r(0) != USER_MAGIC as usize {
        kprintln!("!!! [proc] not a user image");
        return None;
    }
    let (text, data, mem) = (r(4), r(8), r(12));
    if text > max || mem > BLOCK - 256 * 1024 || data > mem || b.len() < 64 + text + data {
        kprintln!("!!! [proc] bad user image: text {} data {} mem {}", text, data, mem);
        return None;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(b[64..].as_ptr(), text_at as *mut u8, text);
        core::ptr::copy_nonoverlapping(b[64 + text..].as_ptr(), tmpl as *mut u8, data);
    }
    arch::sync_code(text_at, text);
    kprintln!("[proc] image: code {} K, data {} K, {} K per process", text >> 10, data >> 10, mem >> 10);
    Some((data, r(16) as u64 | (r(20) as u64) << 32))
}

/// The caller has stopped all processes.
fn install(b: &[u8]) -> bool {
    let i = IMG.get();
    let Some((data, entry)) = unpack(b, i.text, IMG_MAX, i.tmpl) else { return false };
    (i.data, i.entry) = (data, entry);
    i.gen_ += 1;
    let r = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as u64;
    i.fonts = [USHARED as u64 + r(24), r(28)];
    true
}

/// Unpack an installed program; its process is not running.
pub fn load_package(k: usize) -> bool {
    let e = &mut EXT.get()[k];
    e.entry = 0;
    match unpack(package::image(k), e.text, BLOCK, e.tmpl) {
        Some((data, entry)) => {
            (e.data, e.entry) = (data, entry);
            true
        }
        None => false,
    }
}

/// Stop a program because it is replaced or removed.
pub fn quit(j: usize) {
    if P.get()[j].alive {
        died(j, 1);
    }
}

/// Live update: new code for every process, the kernel and USB keep running.
pub fn update(b: &[u8]) {
    if b.len() < 64 || b[..4] != USER_MAGIC.to_le_bytes() {
        kprintln!("!!! [proc] not a user image");
        return;
    }
    for j in 0..NJOBS {
        stop(j);
    }
    if install(b) || install(BUILTIN) {
        spawn(LAUNCHD);
    }
}

fn spawn(j: usize) -> bool {
    let i = IMG.get();
    let (tmpl, data, entry, args) = if j >= EXT0 {
        let e = &EXT.get()[j - EXT0];
        (e.tmpl, e.data, if package::slot(j - EXT0).len > 0 { e.entry } else { 0 }, i.fonts)
    } else {
        (i.tmpl, i.data, i.entry, [j as u64, i.gen_])
    };
    let p = &mut P.get()[j];
    if p.alive || entry == 0 {
        return false;
    }
    unsafe {
        core::ptr::write_bytes(p.data as *mut u8, 0, BLOCK);
        core::ptr::copy_nonoverlapping(tmpl as *const u8, p.data as *mut u8, data);
    }
    arch::user_flush(j);
    p.head = 0;
    p.tail = 0;
    p.active = false;
    let prio = if j == BB { 2 } else { 1 };
    match sched::spawn_user(JOBS[j].name, j, prio, entry, (UDATA + BLOCK) as u64, args) {
        Some(t) => {
            p.tid = t;
            p.alive = true;
            true
        }
        None => {
            kprintln!("!!! [proc] no thread slot for {}", JOBS[j].name);
            false
        }
    }
}

fn stop(j: usize) {
    let p = &mut P.get()[j];
    if p.alive {
        p.alive = false;
        sched::free(p.tid);
    }
}

/// The process is gone (crash, exit, kill): tell launchd.
/// The UI has crashed this often in a row, and when it last did.
static CRASHES: Global<(u32, u64)> = Global::new((0, 0));

fn died(j: usize, why: i32) {
    stop(j);
    if j == BB || j == SB {
        let c = CRASHES.get();
        let now = arch::now_us();
        *c = (if now - c.1 < 10_000_000 { c.0 + 1 } else { 1 }, now);
    }
    if j == LAUNCHD {
        IMG.get().relaunch = true;
    } else {
        post(LAUNCHD, &msg(M_DIED, &[j as i32, why]));
    }
}

/// From a kernel thread, now and then.
pub fn poll() {
    if CRASHES.get().0 >= 5 {
        CRASHES.get().0 = 0;
        kprintln!("!!! [proc] the interface keeps crashing: recovery");
        crate::mode::enter(crate::mode::Mode::Recovery);
    }
    if core::mem::take(&mut IMG.get().relaunch) {
        kprintln!("[proc] launchd again");
        spawn(LAUNCHD);
    }
}

// ---------------------------------------------------------------- messages

/// Queue a message from the kernel. False if the job is not running or its queue is full.
pub fn post(j: usize, m: &Msg) -> bool {
    arch::critical(|| {
        let p = &mut P.get()[j];
        let n = (p.head + 1) % Q;
        if !p.alive {
            return false;
        }
        if n == p.tail {
            // full: of touches the newest state counts, it says whether a finger is up
            let last = (p.head + Q - 1) % Q;
            if m[0] == M_TOUCH && p.q[last][0] == M_TOUCH {
                p.q[last] = *m;
                return true;
            }
            return false;
        }
        p.q[p.head] = *m;
        p.head = n;
        sched::wake(p.tid);
        true
    })
}

pub fn broadcast(m: &Msg) {
    for j in 0..NJOBS {
        post(j, m);
    }
}

pub fn set_clock(unix_ms_at_boot: i64, tz: Option<i32>) {
    arch::critical(|| {
        *CLOCK.get() = unix_ms_at_boot;
        if let Some(tz) = tz {
            fs::set_tz(tz);
        }
        broadcast(&msg(M_PREFS, &[]));
    });
}

// ---------------------------------------------------------------- system calls

/// Kernel view of user memory [va, va + len); None unless all of it belongs to the job.
fn user(j: usize, va: u64, len: u64) -> Option<&'static mut [u8]> {
    let p = &P.get()[j];
    let bufs = JOBS[j].bufs * PIXELS * 4;
    for (base, size, pa) in [(UDATA, BLOCK, p.data), (UBUFS, bufs, p.bufs)] {
        let o = (va as usize).wrapping_sub(base);
        if o < size && len as usize <= size - o {
            return Some(unsafe { core::slice::from_raw_parts_mut((pa + o) as *mut u8, len as usize) });
        }
    }
    None
}

struct Text<'a>(&'a mut [u8], usize);
impl Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len();
        if self.1 + n > self.0.len() {
            return Err(core::fmt::Error);
        }
        self.0[self.1..self.1 + n].copy_from_slice(s.as_bytes());
        self.1 += n;
        Ok(())
    }
}

const DENIED: u64 = -1i64 as u64;

/// Runs with interrupts masked. Returns (result, switch to another thread).
pub fn syscall(j: usize, nr: u64, a: [u64; 3]) -> (u64, bool) {
    let may = package::granted(j);
    let ent = JOBS[j].ent | may.map_or(0, |g| (g & P_LOG != 0) as u32 * E_LOG | (g & P_INFO != 0) as u32 * E_INFO);
    let need = match nr {
        SYS_SPAWN | SYS_KILL | SYS_ALIVE => E_LAUNCH,
        SYS_SETCLOCK | SYS_GRANT | SYS_UNINSTALL => E_PREFS,
        SYS_HAPTIC if may.is_some_and(|g| g & P_HAPTIC == 0) => E_PREFS,
        SYS_WRITE if a[2] == F_PREFS => E_PREFS,
        SYS_POWER => E_POWER,
        SYS_TASKS | SYS_ABOUT => E_INFO,
        SYS_FLIP | SYS_ASLEEP => E_DISPLAY,
        SYS_LOGTAIL => E_LOG,
        // apps may only talk to backboardd; it and launchd talk to everybody
        SYS_SEND if a[0] as usize != BB && !(j == BB || j == LAUNCHD) => E_LAUNCH,
        _ => 0,
    };
    if ent & need != need {
        let d = &mut P.get()[j].denied;
        *d += 1;
        if *d <= 3 {
            kprintln!("[sandbox] {}: call {} denied", JOBS[j].name, nr);
        }
        return (DENIED, false);
    }
    let r = match nr {
        SYS_WAIT => {
            let p = &P.get()[j];
            if p.head == p.tail {
                // a program without the right to work in the background sleeps until it is shown
                let frozen = may.is_some_and(|g| g & P_BACKGROUND == 0) && !p.active;
                sched::block(if frozen { 3_600_000 } else { a[0] });
                return (0, true);
            }
            0
        }
        SYS_POLL => {
            let p = &mut P.get()[j];
            if p.head == p.tail {
                return (0, false);
            }
            let Some(u) = user(j, a[0], 128) else { return (DENIED, false) };
            let m = p.q[p.tail];
            p.tail = (p.tail + 1) % Q;
            for (d, s) in u.chunks_exact_mut(4).zip(m) {
                d.copy_from_slice(&s.to_le_bytes());
            }
            1
        }
        SYS_SEND => {
            let (Some(u), true) = (user(j, a[1], 128), (a[0] as usize) < NJOBS) else { return (DENIED, false) };
            let mut m: Msg = [0; 32];
            for (d, s) in m.iter_mut().zip(u.chunks_exact(4)) {
                *d = i32::from_le_bytes(s.try_into().unwrap());
            }
            m[1] = j as i32;
            if m[0] == M_NOTIFY && may.is_some_and(|g| g & P_NOTIFY == 0) {
                return (DENIED, false);
            }
            if j == BB && m[0] == M_ACTIVE {
                P.get()[a[0] as usize].active = m[2] != 0;
            }
            let ok = post(a[0] as usize, &m);
            return (!ok as u64, ok);
        }
        SYS_LOG => {
            let Some(u) = user(j, a[0], a[1].min(200)) else { return (DENIED, false) };
            kprintln!("[{}] {}", JOBS[j].name, core::str::from_utf8(u).unwrap_or("?"));
            0
        }
        SYS_EXIT => {
            died(j, 0);
            return (0, true);
        }
        SYS_SPAWN if (a[0] as usize) < NJOBS => !spawn(a[0] as usize) as u64,
        SYS_KILL if (a[0] as usize) < NJOBS => {
            let k = a[0] as usize;
            if P.get()[k].alive {
                kprintln!("[proc] {} stopped", JOBS[k].name);
                died(k, 1);
            }
            0
        }
        SYS_ALIVE => (0..NJOBS).filter(|&k| P.get()[k].alive).fold(0, |m, k| m | 1 << k),
        SYS_READ | SYS_WRITE => {
            let Some(u) = user(j, a[0], a[1]) else { return (DENIED, false) };
            let file = match a[2] {
                F_PREFS => fs::PREFS,
                F_CLIP => fs::CLIP,
                _ => j,
            };
            if nr == SYS_READ {
                let n = fs::read(file, u) as u64;
                // the passcode is nobody's business but the lock screen's and the settings'
                if file == fs::PREFS && ent & E_PREFS == 0 && n >= 24 {
                    u[21..24].fill(0);
                }
                n
            } else {
                let n = fs::write(file, u) as u64;
                if file == fs::PREFS {
                    broadcast(&msg(M_PREFS, &[]));
                }
                n
            }
        }
        SYS_STAT => {
            let Some(u) = user(j, a[0], 64) else { return (DENIED, false) };
            let t = touch::stats();
            let mut s = [0i32; 16];
            s[ST_BUSY] = sched::busy() as i32;
            s[ST_MHZ] = cpu::mhz() as i32;
            s[ST_PROCS] = P.get().iter().filter(|p| p.alive).count() as i32;
            s[ST_USB] = match usb::state() {
                "usb off" => 0,
                "usb: waiting for host" => 1,
                "usb: ready, port closed" => 2,
                _ => 3,
            };
            s[ST_BATTERY] = crate::battery::level();
            s[ST_TOUCH] = t.ok as i32;
            s[ST_TOUCHES] = t.active as i32;
            s[ST_BAD] = (t.crc_err + t.status_err) as i32;
            s[ST_READ_US] = t.read_us as i32;
            s[ST_CPU] = arch::cpu_number() as i32;
            for (d, v) in u.chunks_exact_mut(4).zip(s) {
                d.copy_from_slice(&v.to_le_bytes());
            }
            0
        }
        SYS_TASKS => {
            let Some(u) = user(j, a[0], a[1]) else { return (DENIED, false) };
            let mut t = Text(u, 0);
            sched::each(&mut |n, st, load, ms| {
                let _ = write!(t, "{}\t{}\t{}\t{}\n", n, st, load, ms);
            });
            t.1 as u64
        }
        SYS_ABOUT => {
            let Some(u) = user(j, a[0], a[1]) else { return (DENIED, false) };
            let mut t = Text(u, 0);
            about(&mut t);
            t.1 as u64
        }
        SYS_LOGTAIL => {
            let Some(u) = user(j, a[0], a[1]) else { return (DENIED, false) };
            log::tail(u) as u64
        }
        SYS_FLIP => {
            crate::display::show(a[0] as usize);
            if a[1] != 0 {
                cpu::boost(120); // something is moving
            }
            crate::display::frame() as u64
        }
        SYS_FRAME => crate::display::frame() as u64 | (crate::display::buffers() as u64) << 32,
        SYS_HAPTIC => {
            crate::haptic::play(a[0] as usize);
            0
        }
        SYS_CLOCK => *CLOCK.get() as u64,
        SYS_SETCLOCK => {
            *CLOCK.get() = a[0] as i64;
            broadcast(&msg(M_PREFS, &[]));
            0
        }
        SYS_ASLEEP => {
            sched::ASLEEP.store(a[0] != 0, core::sync::atomic::Ordering::Relaxed);
            0
        }
        SYS_PKGS => {
            let Some(u) = user(j, a[0], a[1]) else { return (DENIED, false) };
            package::table(u);
            0
        }
        SYS_GRANT => {
            package::grant(a[0] as usize, a[1] as u32);
            0
        }
        SYS_UNINSTALL => {
            package::remove(a[0] as usize);
            0
        }
        SYS_POWER => {
            kprintln!("[{}] {}", JOBS[j].name, ["restart", "power off", "factory reset"][a[0].min(2) as usize]);
            // the storage thread writes what is waiting, then does it
            use crate::storage::{ask, ERASE, OFF, REBOOT};
            ask(match a[0] {
                0 => REBOOT,
                1 => OFF,
                _ => ERASE | REBOOT,
            });
            0
        }
        _ => DENIED,
    };
    (r, false)
}

fn about(t: &mut Text) {
    let s = arch::now_us() / 1_000_000;
    let tc = touch::stats();
    let _ = write!(t, "Модель\tNothing Phone (3a)\n");
    let _ = write!(t, "Система\tDot {} (сборка {})\n", env!("CARGO_PKG_VERSION"), IMG.get().gen_);
    let big = arch::cpu_number() >= 4;
    let _ = write!(t, "Процессор\t{}, {} МГц\n", if big { "Cortex-A720" } else { "Cortex-A520" }, cpu::mhz());
    let n = P.get().iter().filter(|p| p.alive).count();
    let _ = write!(t, "Процессы\t{} из {}, каждый в своей памяти\n", n, NJOBS);
    let _ = write!(t, "Тачскрин\tFT3683G, прошивка {:02x}\n", tc.fw);
    let _ = write!(t, "Экран\t1080 x 2392, 16,7 млн цветов\n");
    let _ = write!(t, "Работает\t{}:{:02}:{:02}\n", s / 3600, s / 60 % 60, s % 60);
    let _ = write!(t, "Загрузка\tтолько из RAM (fastboot boot)\n");
}

const WHY: [(u64, &str); 5] = [
    (0x20, "jumped outside its code"),
    (0x24, "touched memory that is not its own"),
    (0x3c, "breakpoint"),
    (0x00, "bad instruction"),
    (0x22, "bad jump"),
];

/// A fault in user mode: only this process dies.
pub fn fault(j: usize, esr: u64, elr: u64, far: u64) {
    let ec = esr >> 26;
    let why = WHY.iter().find(|w| w.0 == ec).map_or("fault", |w| w.1);
    kprintln!("!!! [{}] {}: ESR {:#x} at {:#x}, address {:#x}", JOBS[j].name, why, esr, elr, far);
    died(j, 2);
}
