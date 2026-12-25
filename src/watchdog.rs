//! Self-recovery for unattended runs: if the USB console never comes up, reboot
//! (plain PSCI SYSTEM_RESET, same as a long power-key press) so the phone goes back
//! to Android and tools/auto.sh can try the next build without anyone touching it.
//!
//! Only in builds made with DOT_AUTORESET=1 (tools/auto.sh). Once the PC has
//! configured the USB device, or someone presses a button, it stands down for good.

use crate::sync::Global;
use crate::{arch, kprintln, usb};

/// No USB host by then => reboot.
const NO_USB_US: u64 = 30_000_000;
/// After a crash/panic without USB.
const CRASH_US: u64 = 15_000_000;

struct Wd {
    deadline: u64,
    off: bool,
    warned: bool,
}

static WD: Global<Wd> = Global::new(Wd { deadline: 0, off: false, warned: false });

fn enabled() -> bool {
    matches!(option_env!("DOT_AUTORESET"), Some("1"))
}

pub fn start() {
    let w = WD.get();
    w.deadline = arch::now_us() + NO_USB_US;
    w.off = !enabled();
}

pub fn crashed() {
    let w = WD.get();
    w.deadline = w.deadline.min(arch::now_us() + CRASH_US);
}

pub fn check() {
    let w = WD.get();
    if w.off {
        return;
    }
    if usb::configured() || crate::keys::touched() {
        w.off = true;
        kprintln!("[wd] USB host or a button seen, auto-reset disarmed");
        return;
    }
    let now = arch::now_us();
    if !w.warned && now + 5_000_000 >= w.deadline {
        w.warned = true;
        kprintln!("!!! [wd] no USB host: rebooting in 5 s ({})", usb::state());
    }
    if now >= w.deadline {
        arch::system_reset();
    }
}
