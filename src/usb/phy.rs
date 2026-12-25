//! Synopsys eUSB2 PHY of the USB port. Fastboot leaves it running, a normal start does not.
//!
//! Sequence of Linux phy-snps-eusb2.c for a 19.2 MHz reference, with this phone's one
//! override (device tree: 0x58 <- 0). The repeater behind it lives in the PMIC and is only read.

use crate::{arch, kprintln, spmi};

const BASE: usize = 0x088e_3000;
/// GCC_QUSB2PHY_PRIM_BCR
const RESET: usize = 0x0011_2000;

const UTMI_CTRL0: usize = 0x3c;
const UTMI_CTRL5: usize = 0x50;
const COMMON0: usize = 0x54;
const CTRL2: usize = 0x64;
const POR: u32 = 1 << 1;

fn rd(o: usize) -> u32 {
    unsafe { ((BASE + o) as *const u32).read_volatile() }
}

fn set(o: usize, mask: u32, v: u32) {
    unsafe { ((BASE + o) as *mut u32).write_volatile(rd(o) & !mask | v) };
    rd(o);
}

fn reset(on: u32) {
    unsafe { (RESET as *mut u32).write_volatile(on) };
    arch::delay_us(150);
}

fn in_reset() -> bool {
    unsafe { (RESET as *const u32).read_volatile() & 1 != 0 }
}

pub fn dump(tag: &str) {
    if in_reset() {
        return kprintln!("[usb-phy] {}: held in reset", tag);
    }
    kprintln!(
        "[usb-phy] {}: 3c {:x} 50 {:x} 54 {:x} 58 {:x} 5c {:x} 60 {:x} 64 {:x} 68 {:x} 6c {:x} 70 {:x} 78 {:x} 7c {:x} 94 {:x} b8 {:x}",
        tag, rd(0x3c), rd(0x50), rd(0x54), rd(0x58), rd(0x5c), rd(0x60), rd(0x64), rd(0x68), rd(0x6c), rd(0x70),
        rd(0x78), rd(0x7c), rd(0x94), rd(0xb8)
    );
    if let Some(a) = spmi::find_apid(8, 0xfd) {
        kprintln!("[usb-phy] repeater status {:x?} enable {:x?}", spmi::read8(a, 0x08), spmi::read8(a, 0x46));
    }
}

/// From reset to running. The controller must be stopped.
pub fn init() {
    reset(1);
    reset(0);
    set(0x94, 1 << 1, 1 << 1); // common block is ours
    set(UTMI_CTRL5, POR, POR);
    set(COMMON0, 1 << 0 | 1 << 3, 1 << 0 | 1 << 3); // enable, retention off
    set(0x130, 1 << 2, 1 << 2); // APB logic reset
    set(0x98, 1 << 6, 0); // no burn-in test
    set(0xb8, 1, 1); // reference clock from these registers:
    set(COMMON0, 7 << 4, 0); // 19.2 MHz, times 0x190
    set(0x5c, 0xff, 0x90);
    set(0x60, 0xff, 0x01);
    set(0x58, 0xff, 0); // PLL charge pump: the phone's override
    set(0x68, 0xff, 8 << 2 | 1);
    set(0x6c, 0x1f | 3 << 6, 0x10 | 1 << 6);
    set(0x70, 7, 0);
    set(CTRL2, 1 << 4, 1 << 4); // VBUS from the controller
    set(0x7c, 0x7f, 2 << 5 | 1 << 3); // edges, impedance, no pre-emphasis
    set(0x78, 7 << 3 | 3 << 6, 3 << 3);
    set(CTRL2, 3 << 2, 3 << 2); // not suspended
    set(UTMI_CTRL0, 1, 1); // not asleep
    set(COMMON0, 1 << 1, 1 << 1);
    set(COMMON0, 1 << 2, 0); // power up
    set(UTMI_CTRL5, POR, 0);
    set(CTRL2, 1 << 3, 0); // suspend is the controller's again
    arch::delay_us(200);
}
