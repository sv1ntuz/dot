//! CPU clock (EPSS). Only the registers Linux' qcom-cpufreq-hw uses are touched:
//! enable 0x0, state 0x20, dcvs 0xb0, table 0x100, request 0x320.

use crate::sync::Global;
use crate::{arch, kprintln};

const DOMAIN: [usize; 3] = [0x17d9_1000, 0x17d9_2000, 0x17d9_3000];
const ROWS: usize = 40;

struct Cpu {
    base: usize,
    core: usize, // index inside its domain
    khz: [u32; ROWS],
    n: usize,
    top: usize,
    set: usize,
    until: u64,
}

static C: Global<Cpu> = Global::new(Cpu { base: 0, core: 0, khz: [0; ROWS], n: 0, top: 0, set: 0, until: 0 });

fn rd(o: usize) -> u32 {
    unsafe { ((C.get().base + o) as *const u32).read_volatile() }
}

fn khz(row: u32) -> u32 {
    if row >> 30 != 0 { 19_200 * (row & 0xff) } else { 300_000 }
}

pub fn init() {
    let c = C.get();
    let n = arch::cpu_number();
    let (d, core) = match n {
        0..=3 => (0, n),
        4..=6 => (1, n - 4),
        _ => (2, 0),
    };
    kprintln!("[cpu] cpu{} clock domain {}", n, d);
    c.base = DOMAIN[d];
    c.core = core;
    let on = rd(0);
    let st = rd(0x20);
    if on & 1 == 0 {
        kprintln!("[cpu] clock control off ({:#x}), left alone", on);
        c.base = 0;
        return;
    }
    let mut prev = 0;
    for i in 0..ROWS {
        let r = rd(0x100 + 4 * i);
        let k = khz(r);
        if i > 0 && k == prev {
            break;
        }
        prev = k;
        c.khz[i] = k;
        c.n = i + 1;
        if r >> 16 & 7 != 1 {
            c.top = i; // highest non-turbo step
        }
    }
    kprintln!("[cpu] now {} MHz, {} steps up to {} MHz", 19_200 * (st & 0xff) / 1000, c.n, c.khz[c.top] / 1000);
    request(c.top * 2 / 3);
}

fn request(level: usize) {
    let c = C.get();
    if c.base == 0 || level == c.set {
        return;
    }
    c.set = level;
    let per_core = rd(0xb0) & 1 != 0;
    let o = 0x320 + if per_core { 4 * c.core } else { 0 };
    unsafe { ((c.base + o) as *mut u32).write_volatile(level as u32) };
}

pub fn mhz() -> u32 {
    if C.get().base == 0 { 0 } else { 19_200 * (rd(0x20) & 0xff) / 1000 }
}

/// Something is happening: full speed for a while.
pub fn boost(ms: u64) {
    let c = C.get();
    c.until = c.until.max(arch::now_us() + ms * 1000);
    // at once, not at the next round of `govern`: the first frame counts too
    arch::critical(|| request(C.get().top));
}

/// Every 10 ms or so.
pub fn govern(busy: u32) {
    let c = C.get();
    if c.base == 0 {
        return;
    }
    let l = if arch::now_us() < c.until || busy > 600 { c.top } else if busy > 150 { c.top * 2 / 3 } else { c.top / 3 };
    request(l);
}
