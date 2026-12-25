//! Panel ownership: backboardd (a user process) draws it, or the kernel's text console.
//! Also buttons, scripted touches and screenshots.

use crate::board::{FB_HEIGHT, FB_STRIDE, FB_WIDTH};
use crate::proto::{self, msg, Key, Touches, BB, M_KEY, M_PANEL};
use crate::sync::Global;
use crate::{arch, display, fb, keys, kprintln, log, proc, sched, touch};

struct Req {
    on: bool,
    shot: bool,
    gesture: Option<[i32; 5]>,
}

static REQ: Global<Req> = Global::new(Req { on: false, shot: false, gesture: None });

pub fn init() {
    match crate::rtc::unix() {
        Some(t) => proc::set_clock(t as i64 * 1000 - (arch::now_us() / 1000) as i64, None),
        None => kprintln!("[ui] clock unknown (set it from the PC or in Настройки)"),
    }
    fb::flush();
    display::init();
    set(true);
}

/// Phone UI on the panel (true) or the text console (false).
pub fn set(on: bool) {
    arch::critical(|| {
        REQ.get().on = on;
        if !on {
            proc::post(BB, &msg(M_PANEL, &[0]));
        }
        fb::hide(on);
        if on {
            proc::post(BB, &msg(M_PANEL, &[1]));
        }
    });
}

pub fn shot() {
    arch::critical(|| REQ.get().shot = true);
}

/// One finger from (x0, y0) to (x1, y1) in `ms`.
pub fn gesture(g: [i32; 5]) {
    arch::critical(|| REQ.get().gesture = Some(g));
}

pub fn poll() {
    while let Some(k) = arch::critical(keys::poll) {
        if arch::critical(|| crate::mode::key(k)) {
            continue;
        }
        if REQ.get().on {
            crate::cpu::boost(1500);
            proc::post(BB, &msg(M_KEY, &[k as i32]));
        } else if k == Key::Back {
            set(true); // hold Power on the text console: back to the phone UI
        }
    }
    if let Some(g) = arch::critical(|| REQ.get().gesture.take()) {
        let d = g[4].max(1);
        let t0 = arch::now_us() / 1000;
        loop {
            let t = (arch::now_us() / 1000 - t0) as i32;
            if t >= d {
                break;
            }
            touch::push(Touches::one(g[0] + (g[2] - g[0]) * t / d, g[1] + (g[3] - g[1]) * t / d));
            sched::sleep_ms(8);
        }
        touch::push(Touches::one(g[2], g[3]));
        touch::push(Touches::NONE);
    }
    if arch::critical(|| core::mem::take(&mut REQ.get().shot)) {
        send_shot();
    }
}

/// Upload progress, drawn straight onto the panel (nothing else runs meanwhile).
pub fn progress(done: usize, total: usize) {
    if !REQ.get().on {
        return;
    }
    let fbp = display::front() as *mut u32;
    let (w, h) = (380, 10);
    let (x0, y0) = ((FB_WIDTH - w) / 2, FB_HEIGHT - 30);
    let fill = w * done / total.max(1);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let c = if x - x0 < fill { 0xff2f7bff } else { 0xff505058 };
            unsafe { fbp.add(y * FB_STRIDE / 4 + x).write_volatile(c) };
        }
    }
}

/// What the panel shows, at half size, 24-bit, in hex lines for tools/shot.py.
fn send_shot() {
    const W: usize = proto::W;
    const H: usize = proto::H;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let end = arch::now_us() + 20_000_000;
    kprintln!("\nSHOT {} {}", W / 2, H / 2);
    let mut line = [0u8; 2 + W / 2 * 6 + 2];
    line[0] = b'R';
    line[1] = b' ';
    let n = line.len();
    line[n - 2] = b'\r';
    line[n - 1] = b'\n';
    let base = display::front();
    let px = |x: usize, y: usize| unsafe { ((base + y * FB_STRIDE + x * 4) as *const u32).read_volatile() };
    for y in 0..H / 2 {
        for x in 0..W / 2 {
            let q = [px(2 * x, 2 * y), px(2 * x + 1, 2 * y), px(2 * x, 2 * y + 1), px(2 * x + 1, 2 * y + 1)];
            for (i, s) in [16, 8, 0].iter().enumerate() {
                let v = (q.iter().map(|p| p >> s & 255).sum::<u32>() + 2) / 4;
                line[2 + x * 6 + i * 2] = HEX[(v >> 4) as usize];
                line[3 + x * 6 + i * 2] = HEX[(v & 15) as usize];
            }
        }
        while arch::critical(log::backlog) > 128 * 1024 {
            if arch::now_us() > end {
                return; // nobody is reading
            }
            sched::sleep_ms(1);
        }
        log::raw(&line);
    }
    kprintln!("ENDSHOT");
}
