//! GICv3 (Gunyah's virtual GIC for this VM) + the EL1 virtual timer as the tick.
//!
//! Only our own CPU's redistributor and the timer PPI (INTID 27, DT "PPI 11") are
//! programmed; shared interrupts (SPIs) are left exactly as they are.

use core::arch::asm;

use crate::{arch, kprintln};

const GICD: usize = 0x1710_0000;
const GICR: usize = 0x1718_0000;
const GICR_STRIDE: usize = 0x4_0000;
const GICR_FRAMES: usize = 8;

pub const TIMER_IRQ: u32 = 27;

fn rd(a: usize) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}

fn wr(a: usize, v: u32) {
    unsafe { (a as *mut u32).write_volatile(v) }
}

macro_rules! msr {
    ($r:literal, $v:expr) => {
        unsafe { asm!(concat!("msr ", $r, ", {}"), "isb", in(reg) $v as u64, options(nostack)) }
    };
}

macro_rules! mrs {
    ($r:literal) => {{
        let v: u64;
        unsafe { asm!(concat!("mrs {}, ", $r), out(reg) v, options(nostack)) };
        v
    }};
}

static mut PERIOD: u64 = 0;

/// Our redistributor: the frame whose GICR_TYPER affinity matches MPIDR.
fn find_rd() -> Option<usize> {
    let m: u64 = mrs!("mpidr_el1");
    let aff = ((m >> 32 & 0xff) << 24 | (m >> 16 & 0xff) << 16 | (m >> 8 & 0xff) << 8 | (m & 0xff)) as u32;
    for i in 0..GICR_FRAMES {
        let rd_base = GICR + i * GICR_STRIDE;
        let typer_hi = rd(rd_base + 0xc);
        let typer_lo = rd(rd_base + 0x8);
        if typer_hi == aff {
            return Some(rd_base);
        }
        if typer_lo & (1 << 4) != 0 {
            break; // Last
        }
    }
    None
}

pub fn init(tick_hz: u64) -> bool {
    let pidr2 = rd(GICD + 0xffe8);
    let ctlr = rd(GICD);
    kprintln!("[gic] GICD_CTLR {:#x} PIDR2 {:#x} (arch v{})", ctlr, pidr2, pidr2 >> 4 & 0xf);
    // distributor: affinity routing + group 1 on (normally already so)
    let want = (1 << 4) | (1 << 1) | (1 << 0);
    if ctlr & want != want {
        wr(GICD, ctlr | want);
        let t = arch::now_us();
        while rd(GICD) & (1 << 31) != 0 && arch::now_us() - t < 10_000 {}
        kprintln!("[gic] GICD_CTLR now {:#x}", rd(GICD));
    }
    let Some(rdb) = find_rd() else {
        kprintln!("!!! [gic] no redistributor for this CPU, no interrupts");
        return false;
    };
    // wake the redistributor
    let w = rd(rdb + 0x14);
    wr(rdb + 0x14, w & !(1 << 1));
    let t = arch::now_us();
    while rd(rdb + 0x14) & (1 << 2) != 0 && arch::now_us() - t < 10_000 {}
    let sgi = rdb + 0x1_0000;
    // timer PPI: group 1 NS, mid priority, enabled
    wr(sgi + 0x80, rd(sgi + 0x80) | 1 << TIMER_IRQ);
    let pr = sgi + 0x400 + (TIMER_IRQ as usize & !3);
    let sh = (TIMER_IRQ % 4) * 8;
    wr(pr, (rd(pr) & !(0xff << sh)) | (0xa0 << sh));
    wr(sgi + 0x100, 1 << TIMER_IRQ);
    kprintln!("[gic] redistributor {:#x} WAKER {:#x} -> {:#x}", rdb, w, rd(rdb + 0x14));

    // CPU interface (system registers)
    let sre: u64 = mrs!("icc_sre_el1");
    msr!("icc_sre_el1", sre | 1);
    msr!("icc_pmr_el1", 0xf0u64);
    msr!("icc_bpr1_el1", 0u64);
    msr!("icc_igrpen1_el1", 1u64);
    kprintln!("[gic] ICC_SRE {:#x} ICC_CTLR {:#x}", mrs!("icc_sre_el1"), mrs!("icc_ctlr_el1"));

    // tick: virtual timer, absolute compare value so the rate never drifts
    let period = arch::freq() / tick_hz;
    unsafe { PERIOD = period };
    let now: u64 = mrs!("cntvct_el0");
    msr!("cntv_cval_el0", now + period);
    msr!("cntv_ctl_el0", 1u64);
    kprintln!("[gic] tick {} Hz on the virtual timer (INTID {})", tick_hz, TIMER_IRQ);
    true
}

/// Acknowledge the highest pending interrupt (1023 = spurious).
pub fn ack() -> u32 {
    (mrs!("icc_iar1_el1") & 0xff_ffff) as u32
}

pub fn eoi(id: u32) {
    msr!("icc_eoir1_el1", id as u64);
}

/// Program the next tick; returns how many periods passed (normally 1).
pub fn timer_rearm() -> u64 {
    let period = unsafe { PERIOD };
    let cval: u64 = mrs!("cntv_cval_el0");
    let now: u64 = mrs!("cntvct_el0");
    let mut next = cval + period;
    let mut n = 1;
    while next <= now {
        next += period;
        n += 1;
    }
    msr!("cntv_cval_el0", next);
    n
}

/// Stop the tick (before handing the CPU to another kernel).
pub fn stop() {
    msr!("cntv_ctl_el0", 0u64);
    msr!("icc_igrpen1_el1", 0u64);
}
