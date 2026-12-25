//! Touch screen: FocalTech FT3683G on SPI (GPIO 0-3), reset GPIO 20, IRQ GPIO 19.
//!
//! The SPI bus is bit-banged. The serial engine on these pins only works through DMA
//! behind the SMMU; toggling four GPIOs needs neither, and one report takes well under
//! a millisecond. Runs in its own thread: power-up, chip id, then reports into a queue
//! the UI thread drains. Frame format and pins: UniXNU-asteroids' AsteroidsTouchProbe
//! (BSD-2-Clause-Patent), as facts.

use crate::sync::Global;
use crate::proto::{self, Pt, Touches};
use crate::{arch, kprintln, rpmh, sched};

const TLMM: usize = 0x0F10_0000;
const MISO: usize = 0;
const MOSI: usize = 1;
const CLK: usize = 2;
const CS: usize = 3;
const IRQ: usize = 19;
const RESET: usize = 20;
const OUT: u32 = 1 << 9;
const MA6: u32 = 2 << 6;
const PULL_UP: u32 = 3;

const HDR: usize = 7;
const REPORT: usize = 84;
const HALF: u64 = 5; // counter ticks (19.2 MHz) per half clock: about 1.6 MHz at most

#[derive(Clone, Copy)]
pub struct Stats {
    pub ok: bool,
    pub chip: u16,
    pub fw: u8,
    pub reads: u32,
    pub active: u32,
    pub crc_err: u32,
    pub status_err: u32,
    pub read_us: u32,
    pub irq_low: u32,
    pub missed: u32,
}

struct State {
    st: Stats,
}

static T: Global<State> = Global::new(State {
    st: Stats { ok: false, chip: 0, fw: 0, reads: 0, active: 0, crc_err: 0, status_err: 0, read_us: 0, irq_low: 0, missed: 0 },
});

pub fn stats() -> Stats {
    arch::critical(|| T.get().st)
}

/// Hand a set of fingers to backboardd (also used by the shell's `tap` and `swipe`).
pub fn push(t: Touches) {
    crate::cpu::boost(1500);
    crate::proc::post(proto::BB, &t.msg());
}

// ---------------------------------------------------------------- pins

#[inline(always)]
fn ctl(pin: usize, v: u32) {
    unsafe { ((TLMM + pin * 0x1000) as *mut u32).write_volatile(v) }
}

#[inline(always)]
fn set(pin: usize, high: bool) {
    unsafe { ((TLMM + pin * 0x1000 + 4) as *mut u32).write_volatile((high as u32) << 1) }
}

#[inline(always)]
fn get(pin: usize) -> bool {
    unsafe { ((TLMM + pin * 0x1000 + 4) as *const u32).read_volatile() & 1 != 0 }
}

#[inline(always)]
fn half() {
    let t = arch::ticks();
    while arch::ticks() - t < HALF {}
}

/// Full-duplex transfer, SPI mode 0, MSB first.
fn xfer(tx: &[u8], rx: &mut [u8]) {
    set(CS, false);
    half();
    for (t, r) in tx.iter().zip(rx.iter_mut()) {
        let mut v = 0u8;
        for b in (0..8).rev() {
            set(MOSI, t >> b & 1 != 0);
            half();
            set(CLK, true);
            v = v << 1 | get(MISO) as u8;
            half();
            set(CLK, false);
        }
        *r = v;
    }
    half();
    set(CS, true);
}

fn crc16(p: &[u8]) -> u16 {
    let mut c = 0xffffu16;
    for &b in p {
        c ^= b as u16;
        for _ in 0..8 {
            c = if c & 1 != 0 { c >> 1 ^ 0x8408 } else { c >> 1 };
        }
    }
    c
}

/// Read registers from `reg`. True only for a frame with a good status and checksum.
fn read(reg: u8, out: &mut [u8]) -> bool {
    let n = out.len();
    let len = HDR + n + 2;
    let mut tx = [0u8; HDR + REPORT + 2];
    let mut rx = [0u8; HDR + REPORT + 2];
    tx[0] = reg;
    tx[1] = 0xA0; // read, with checksum
    tx[2] = (n >> 8) as u8;
    tx[3] = n as u8;
    xfer(&tx[..len], &mut rx[..len]);
    arch::delay_us(20);
    out.copy_from_slice(&rx[HDR..HDR + n]);
    let st = &mut T.get().st;
    if rx[3] & 0xA0 != 0 {
        st.status_err += 1;
        return false;
    }
    if crc16(out) != u16::from_le_bytes([rx[HDR + n], rx[HDR + n + 1]]) {
        st.crc_err += 1;
        return false;
    }
    true
}

/// The fingers in a report, None if it is not one.
fn decode(b: &[u8; REPORT]) -> Option<Touches> {
    let mut t = Touches::NONE;
    let mut add = |id: u8, x: i32, y: i32| {
        if t.n < t.p.len() {
            t.p[t.n] = Pt { id, x, y };
            t.n += 1;
        }
    };
    match b[1] >> 4 {
        2 => {
            // protocol v2: 8-byte records, coordinates in 1/16 pixel
            let n = (b[1] & 15) as usize;
            if n == 0 || n > 10 {
                return None;
            }
            for r in b[4..4 + 8 * n].chunks(8) {
                if r[2] >> 4 >= 10 {
                    return None;
                }
                if r[0] >> 6 != 1 {
                    let x = (r[0] as i32 & 15) << 8 | r[1] as i32;
                    let y = (r[2] as i32 & 15) << 8 | r[3] as i32;
                    add(r[2] >> 4, x, y);
                }
            }
        }
        0 => {
            for r in b[2..62].chunks(6) {
                if r[2] >> 4 == 15 {
                    break;
                }
                if r[0] >> 6 != 1 {
                    let x = (r[0] as i32 & 15) << 8 | r[1] as i32;
                    let y = (r[2] as i32 & 15) << 8 | r[3] as i32;
                    add(r[2] >> 4, x, y);
                }
            }
        }
        _ => return None,
    }
    Some(t)
}

fn power_up() -> bool {
    set(RESET, false);
    ctl(RESET, OUT);
    ctl(IRQ, PULL_UP);
    for (name, mv) in [("ldob22", 3300), ("ldob11", 1800)] {
        match rpmh::find(name) {
            None => kprintln!("!!! [touch] {} not in the command DB", name),
            Some(a) => match rpmh::rail_on(a, mv) {
                Ok(()) => kprintln!("[touch] {} @{:#x} on, {} mV", name, a, mv),
                Err(e) => kprintln!("!!! [touch] {} @{:#x}: {}", name, a, e),
            },
        }
    }
    set(CS, true);
    set(CLK, false);
    set(MOSI, false);
    ctl(MISO, 0);
    ctl(MOSI, OUT | MA6);
    ctl(CLK, OUT | MA6);
    ctl(CS, OUT | MA6);
    sched::sleep_ms(5);
    set(RESET, true);
    sched::sleep_ms(220);
    for _ in 0..5 {
        let (mut hi, mut lo, mut fw) = ([0u8; 1], [0u8; 1], [0u8; 1]);
        let a = read(0xA3, &mut hi);
        let b = read(0x9F, &mut lo);
        read(0xA6, &mut fw);
        kprintln!("[touch] chip id {:02x}{:02x} fw {:02x} frames {} {} irq {}", hi[0], lo[0], fw[0], a, b, get(IRQ) as u8);
        let s = &mut T.get().st;
        s.chip = (hi[0] as u16) << 8 | lo[0] as u16;
        s.fw = fw[0];
        if hi[0] == 0x56 {
            s.ok = true;
            return true;
        }
        sched::sleep_ms(100);
    }
    false
}

pub fn thread() -> ! {
    if !power_up() {
        kprintln!("!!! [touch] no controller: buttons only");
        sched::exit();
    }
    kprintln!("[touch] ready");
    let mut down = false;
    let mut bad = 0;
    let mut last = Touches::NONE;
    let mut idle_at = 0;
    loop {
        sched::nap(if down { 4 } else { 5 }, 60);
        let line = !get(IRQ); // active low: a report is waiting
        let now = arch::now_us();
        if line {
            T.get().st.irq_low += 1;
        } else if !down && now - idle_at < 60_000 {
            continue; // idle, nothing signalled; look anyway now and then
        }
        idle_at = now;
        let mut b = [0u8; REPORT];
        // two fingers fit the first 20 bytes; the rest costs 1.5 ms of the CPU
        let mut good = last.n <= 2 && read(0x01, &mut b[..20]) && b[1] >> 4 == 2 && b[1] & 15 <= 2;
        if !good {
            b = [0u8; REPORT];
            good = read(0x01, &mut b);
        }
        let t = if good { decode(&b) } else { None };
        let st = &mut T.get().st;
        st.reads += 1;
        st.read_us = (arch::now_us() - now) as u32;
        // a broken frame says nothing about the fingers; ten in a row lift them
        let t = match t {
            Some(t) => {
                bad = 0;
                t
            }
            None if down => {
                bad += 1;
                if bad < 10 {
                    continue;
                }
                Touches::NONE
            }
            None => continue,
        };
        if t.n > 0 {
            st.active += 1;
            if !down && !line {
                st.missed += 1;
            }
        }
        if t != last {
            push(t);
            last = t;
        }
        down = t.n > 0;
    }
}
