//! Vibration motor: RT6010 (ICS "haptic_rt") at 0x5f on GPIO 36 (SDA) / 37 (SCL), enable
//! GPIO 138, interrupt GPIO 143. The I2C bus is bit-banged like the touch screen's SPI.
//! Short sine bursts at the motor's 170 Hz go through the chip's stream FIFO; a weaker
//! half-wave of opposite phase stops the weight, which is what makes a tap feel crisp.
//! Registers and order: the driver of the postmarketOS port (after Nothing's), as facts.

use crate::sync::Global;
use crate::{arch, kprintln, sched};

const TLMM: usize = 0x0F10_0000;
const SDA: usize = 36;
const SCL: usize = 37;
const EN: usize = 138;
const INT: usize = 143;
const OUT: u32 = 1 << 9;
const PULL_UP: u32 = 3;
/// EN and INT are shared with the sensor core; this bit gives them to us.
const OURS: u32 = 1 << 12;
const ADDR: u8 = 0x5f;
const HALF: u64 = 26; // 19.2 MHz ticks: about 350 kHz

struct H {
    ok: bool,
    want: u32,
    last: u64,
    played: u32,
    errs: u32,
}
static S: Global<H> = Global::new(H { ok: false, want: 0, last: 0, played: 0, errs: 0 });

fn ctl(pin: usize, v: u32) {
    unsafe { ((TLMM + pin * 0x1000) as *mut u32).write_volatile(v) }
}
fn set(pin: usize, high: bool) {
    unsafe { ((TLMM + pin * 0x1000 + 4) as *mut u32).write_volatile((high as u32) << 1) }
}
fn get(pin: usize) -> bool {
    unsafe { ((TLMM + pin * 0x1000 + 4) as *const u32).read_volatile() & 1 != 0 }
}
fn half() {
    let t = arch::ticks();
    while arch::ticks() - t < HALF {}
}
/// Open drain: pull low or let go.
fn line(pin: usize, high: bool) {
    ctl(pin, if high { PULL_UP } else { OUT | PULL_UP });
}
fn scl_high() {
    line(SCL, true);
    for _ in 0..200 {
        if get(SCL) {
            break;
        }
        half();
    }
    half();
}
fn start() {
    line(SDA, true);
    scl_high();
    line(SDA, false);
    half();
    line(SCL, false);
    half();
}
fn stop() {
    line(SDA, false);
    half();
    scl_high();
    line(SDA, true);
    half();
}
fn tx(b: u8) -> bool {
    for i in (0..8).rev() {
        line(SDA, b >> i & 1 != 0);
        half();
        scl_high();
        line(SCL, false);
    }
    line(SDA, true);
    half();
    scl_high();
    let ack = !get(SDA);
    line(SCL, false);
    half();
    ack
}
fn write(reg: u8, data: &[u8]) -> bool {
    start();
    let ok = tx(ADDR << 1) && tx(reg) && data.iter().all(|&b| tx(b));
    stop();
    ok
}
fn read(reg: u8) -> Option<u8> {
    start();
    let mut ok = tx(ADDR << 1) && tx(reg);
    start();
    ok = ok && tx(ADDR << 1 | 1);
    let mut v = 0;
    for _ in 0..8 {
        half();
        scl_high();
        v = v << 1 | get(SDA) as u8;
        line(SCL, false);
    }
    half();
    scl_high(); // NACK: only one byte
    line(SCL, false);
    stop();
    ok.then_some(v)
}

fn efuse(i: u8) -> Option<u32> {
    write(0x68, &[i]);
    write(0x69, &[2]);
    for _ in 0..5 {
        arch::delay_us(20);
        if read(0x69)? & 2 == 0 {
            return Some(read(0x67)? as u32);
        }
    }
    None
}

fn init() -> Result<(), &'static str> {
    for p in [SDA, SCL] {
        set(p, false);
        line(p, true);
    }
    for (p, v) in [(EN, false), (INT, false)] {
        set(p, v);
        ctl(p, OUT | OURS);
    }
    sched::sleep_ms(3);
    set(EN, true);
    ctl(INT, PULL_UP | OURS);
    sched::sleep_ms(3);
    match read(0) {
        Some(0x6b) => {}
        Some(_) => return Err("another chip answers"),
        None => return Err("no answer"),
    }
    write(0x02, &[1]);
    let mut e = 0;
    for i in 0..4 {
        e |= efuse(i).ok_or("factory trim not readable")? << (8 * i);
    }
    let v = read(0x5e).ok_or("read")? as u32;
    let w = |r: u8, v: u32| write(r, &[v as u8]);
    let (ana, bemf, boost) = if e >> 30 == 1 { (0x0f, 0x00, 0x50) } else { (0x0b, 0x06, 0x58) };
    let f0 = 1_920_000 / 1700;
    let ok = [
        (0x5e, v & 0x4f | (e >> 9 & 1) << 7 | (e >> 8 & 1) << 4),
        (0x5f, (e & 15) << 4 | e >> 4 & 15),
        (0x60, (e >> 10 & 0xff) ^ 0x80),
        (0x55, 1),
        (0x56, 5),
        (0x57, 0x0a),
        (0x2a, ana),
        (0x50, bemf),
        (0x58, boost),
        (0x59, 0x1c),
        (0x5a, 0x2c),
        (0x5b, 3),
        (0x5d, 0x1c),
        (0x51, 3),
        (0x51, 1),
        (0x07, 8),
        (0x1f, 4),
        (0x1e, 0),
        (0x1d, 4),
        (0x1c, 0x20),
        (0x0d, 2),
        (0x0c, 0),
        (0x0f, 3),
        (0x0e, 0),
        (0x23, 6),
        (0x20, 0x20),
        (0x2e, f0 >> 8 & 0x3f),
        (0x2d, f0 & 0xff),
    ]
    .iter()
    .all(|&(r, v)| w(r, v));
    read(0x26); // clears the protection flags
    read(0x27);
    let b = read(0x51).ok_or("read")? as u32;
    if ok && w(0x51, b | 2) && w(0x51, b & 0xfd) { Ok(()) } else { Err("a register was not accepted") }
}

/// One period of the motor at the chip's 6 kHz.
const SINE: [i8; 35] = [
    0, 23, 45, 65, 84, 99, 112, 121, 127, 127, 125, 119, 108, 94, 77, 58, 37, 12, -12, -37, -58, -77, -94, -108, -119, -125, -127, -127, -121, -112, -99,
    -84, -65, -45, -23,
];

/// (gain of 128, half periods, brake in percent). Full gain is far too strong for a tap.
const KINDS: [(u8, usize, i32); 4] = [(0x16, 2, 60), (0x26, 3, 60), (0x34, 5, 60), (0x34, 40, 0)];

fn burst(k: usize) -> bool {
    let (gain, halves, brake) = KINDS[k];
    let mut d = [0u8; 1024];
    let n = (halves * 35 / 2).min(900);
    for (i, p) in d[..n].iter_mut().enumerate() {
        *p = SINE[i % 35] as u8;
    }
    let mut end = n;
    if brake > 0 {
        // carry on half a period late: against the swing
        for i in 0..18 {
            d[end] = (SINE[(n + 17 + i) % 35] as i32 * brake / 100) as i8 as u8;
            end += 1;
        }
    }
    d[end] = 0;
    end += 1;
    let ok = write(0x12, &[0]) && write(0x20, &[gain]) && write(0x11, &[2]) && write(0x07, &[1]) && write(0x12, &[1]) && write(0x0b, &d[..end]);
    sched::sleep_ms(end as u64 / 6 + 3);
    write(0x12, &[0]) && ok
}

/// 0 light, 1 click, 2 heavy, 3 long. At most one per 25 ms.
pub fn play(k: usize) {
    arch::critical(|| {
        let s = S.get();
        let now = arch::now_us();
        if s.ok && now - s.last > 25_000 {
            s.last = now;
            s.want = k.min(3) as u32 + 1;
        }
    });
}

pub fn status() {
    let s = S.get();
    kprintln!("haptic {}: played {}, errors {}", if s.ok { "ok" } else { "OFF" }, s.played, s.errs);
}

pub fn thread() -> ! {
    sched::sleep_ms(400); // after the touch screen and the USB log
    for _ in 0..3 {
        match init() {
            Ok(()) => {
                kprintln!("[haptic] RT6010 ready");
                S.get().ok = true;
                break;
            }
            Err(e) => kprintln!("!!! [haptic] {}", e),
        }
        sched::sleep_ms(50);
    }
    if !S.get().ok {
        set(EN, false);
    }
    loop {
        let w = arch::critical(|| core::mem::take(&mut S.get().want));
        if w > 0 {
            let ok = burst(w as usize - 1);
            let s = S.get();
            s.played += 1;
            s.errs += !ok as u32;
        }
        sched::nap(if S.get().ok { 3 } else { 60_000 }, 60);
    }
}
