//! Page flips. ABL left the display engine scanning FB_BASE to a 120 Hz video-mode panel
//! (plane VIG0, control path 0, interface 1). We only change the plane's address, which
//! takes effect at the next frame, and read the frame counter.

use crate::board::{FB_BASE, FB_HEIGHT, FB_STRIDE};
use crate::sync::Global;
use crate::{arch, kprintln};

const SRC_ADDR: usize = 0x0ae0_5014;
const CTL_FLUSH: usize = 0x0ae1_6018;
const INTF: usize = 0x0ae3_6000;
const FRAMES: usize = INTF + 0xac;
/// checksum of what leaves for the panel: interface, then mixer
const MISR: [usize; 2] = [INTF + 0x180, 0x0ae4_5310];

pub const STEP: usize = crate::proto::FB_STEP;
pub const LEN: usize = 3 * STEP; // the display's reserved memory is 43 MiB
const _: () = assert!(STEP >= FB_STRIDE * FB_HEIGHT);

struct D {
    n: usize,
    cur: usize,
}
static D: Global<D> = Global::new(D { n: 1, cur: 0 });

fn rd(a: usize) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}
fn wr(a: usize, v: u32) {
    unsafe {
        (a as *mut u32).write_volatile(v);
        core::arch::asm!("dsb sy", options(nostack));
    }
}

fn frames(n: u32) {
    let f = rd(FRAMES);
    let t = arch::now_us();
    while rd(FRAMES).wrapping_sub(f) < n && arch::now_us() - t < 100_000 {}
}

fn misr(m: usize) -> u32 {
    wr(m, 1 << 10);
    wr(m, 1 << 31 | 1 << 8 | 1);
    frames(3);
    let v = rd(m + 4);
    wr(m, 0);
    v
}

fn set(i: usize) {
    wr(SRC_ADDR, (FB_BASE + i * STEP) as u32);
    wr(CTL_FLUSH, 1); // VIG0
    D.get().cur = i;
}

/// Prove that the display can read the other buffers: same picture, same checksum;
/// one changed pixel, another checksum. Otherwise stay with one buffer.
pub fn init() {
    let old = rd(SRC_ADDR) as usize;
    if rd(INTF) & 1 == 0 || (old != FB_BASE && old != FB_BASE + STEP && old != FB_BASE + 2 * STEP) {
        kprintln!("[display] not as ABL leaves it ({:#x}), one buffer", old);
        return;
    }
    set(0);
    frames(2);
    let copy = |i: usize| unsafe { core::ptr::copy_nonoverlapping(FB_BASE as *const u8, (FB_BASE + i * STEP) as *mut u8, FB_STRIDE * FB_HEIGHT) };
    let mut ok = false;
    let mut s = [0; 4];
    for m in MISR {
        copy(1);
        copy(2);
        s[0] = misr(m);
        for i in 1..3 {
            set(i);
            frames(2);
            s[i] = misr(m);
        }
        let p = (FB_BASE + 2 * STEP + FB_STRIDE * 1200 + 2160) as *mut u32;
        unsafe { p.write_volatile(p.read_volatile() ^ 0x40_4040) };
        s[3] = misr(m);
        set(0);
        frames(2);
        ok = s[0] == s[1] && s[1] == s[2] && s[2] != s[3];
        if ok {
            break;
        }
    }
    if ok {
        D.get().n = 3;
    }
    kprintln!("[display] {} buffers, checksums {:08x} {:08x} {:08x} / {:08x}", D.get().n, s[0], s[1], s[2], s[3]);
}

pub fn buffers() -> usize {
    D.get().n
}
pub fn frame() -> u32 {
    rd(FRAMES)
}
pub fn show(i: usize) {
    if i < D.get().n && D.get().cur != i {
        set(i);
    }
}
/// Address of the picture on the panel.
pub fn front() -> usize {
    FB_BASE + D.get().cur * STEP
}
