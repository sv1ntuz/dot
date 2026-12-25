//! Power for the primary USB controller when ABL left it off.
//!
//! Offsets from Linux drivers/clk/qcom/gcc-milos.c (SM7635 = "milos"), GCC at 0x100000.
//! Only the USB30_PRIM block (0x39xxx) is touched: its GDSC, its branch clocks and
//! (variant 2) its block reset. Nothing here touches RAM, storage or the PMIC.

use crate::{arch, kprintln};

const GCC: usize = 0x0010_0000;

const USB30_PRIM_BCR: usize = 0x39000;
const USB30_PRIM_GDSCR: usize = 0x39004;

/// (name, CBCR offset) in the order Linux dwc3-qcom enables them.
const CLOCKS: [(&str, usize); 5] = [
    ("cfg_noc_usb3_prim_axi", 0x3908c),
    ("usb30_prim_master", 0x39018),
    ("aggre_usb3_prim_axi", 0x39090),
    ("usb30_prim_sleep", 0x39024),
    ("usb30_prim_mock_utmi", 0x39028),
];

/// Source of the controller's clocks. Without fastboot it may still be at 19.2 MHz, too slow for High-Speed.
const MASTER_RCG: usize = 0x3902c;

pub fn speed_up() {
    let was = rd(MASTER_RCG + 4);
    if was >> 8 & 7 == 0 {
        wr(MASTER_RCG + 4, was & !0x371f | 1 << 8 | 8); // GPLL0 / 4.5 = 133 MHz
        wr(MASTER_RCG, rd(MASTER_RCG) | 1);
        if !wait(|| rd(MASTER_RCG) & 1 == 0, 1000) {
            kprintln!("!!! [usb-pwr] clock switch did not finish");
        }
    }
    kprintln!("[usb-pwr] master clock source {:#x} -> {:#x}", was, rd(MASTER_RCG + 4));
}

const GDSC_SW_COLLAPSE: u32 = 1 << 0;
const GDSC_HW_CONTROL: u32 = 1 << 1;
const GDSC_RETAIN_FF: u32 = 1 << 11;
const GDSC_PWR_ON: u32 = 1 << 31;
const CBCR_EN: u32 = 1 << 0;
const CBCR_OFF: u32 = 1 << 31;

fn rd(off: usize) -> u32 {
    unsafe { ((GCC + off) as *const u32).read_volatile() }
}

fn wr(off: usize, v: u32) {
    unsafe { ((GCC + off) as *mut u32).write_volatile(v) }
}

fn wait(cond: impl Fn() -> bool, us: u64) -> bool {
    let end = arch::now_us() + us;
    while arch::now_us() < end {
        if cond() {
            return true;
        }
    }
    cond()
}

/// Build-time choice (DOT_USB_PWR): 0 = never touch GCC, 1 = GDSC + clocks,
/// 2 = GDSC + clocks + controller block reset.
pub fn variant() -> u32 {
    match option_env!("DOT_USB_PWR") {
        Some("0") => 0,
        Some("2") => 2,
        _ => 1,
    }
}

/// GDSC up and every controller clock running.
pub fn is_on() -> bool {
    let g = rd(USB30_PRIM_GDSCR);
    g & GDSC_PWR_ON != 0
        && g & GDSC_SW_COLLAPSE == 0
        && CLOCKS.iter().all(|&(_, off)| rd(off) & CBCR_OFF == 0)
}

pub fn dump(tag: &str) {
    kprintln!("[usb-pwr] {} BCR {:#x} GDSCR {:#010x}", tag, rd(USB30_PRIM_BCR), rd(USB30_PRIM_GDSCR));
    for (name, off) in CLOCKS {
        kprintln!("[usb-pwr]   {:<22} CBCR {:#010x}", name, rd(off));
    }
}

/// Returns false if a step timed out (it carries on anyway, the ID check decides).
pub fn on(variant: u32) -> bool {
    let mut ok = true;

    let g = rd(USB30_PRIM_GDSCR);
    if g & GDSC_PWR_ON == 0 || g & GDSC_SW_COLLAPSE != 0 {
        wr(USB30_PRIM_GDSCR, (g & !(GDSC_SW_COLLAPSE | GDSC_HW_CONTROL)) | GDSC_RETAIN_FF);
        if wait(|| rd(USB30_PRIM_GDSCR) & GDSC_PWR_ON != 0, 100_000) {
            kprintln!("[usb-pwr] GDSC on");
        } else {
            kprintln!("!!! [usb-pwr] GDSC did not report power-on ({:#010x})", rd(USB30_PRIM_GDSCR));
            ok = false;
        }
        arch::delay_us(1000);
    }

    if variant >= 2 {
        wr(USB30_PRIM_BCR, 1);
        arch::delay_us(1000);
        wr(USB30_PRIM_BCR, 0);
        arch::delay_us(1000);
        kprintln!("[usb-pwr] controller block reset pulsed");
    }

    for (name, off) in CLOCKS {
        wr(off, rd(off) | CBCR_EN);
        if !wait(|| rd(off) & CBCR_OFF == 0, 20_000) {
            kprintln!("!!! [usb-pwr] clock {} still off ({:#010x})", name, rd(off));
            ok = false;
        }
    }
    arch::delay_us(1000);
    ok
}
