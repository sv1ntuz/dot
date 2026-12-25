//! Hot reload: receive a new Dot kernel over the USB console and start it in place
//! of the running one. No fastboot, no buttons, the phone never reboots.
//!
//! Protocol (tools/reload.sh): the shell line `load LEN CRC32` is followed by LEN raw
//! bytes of the arm64 Image (out/dot.bin). After the CRC and header check the USB
//! controller is stopped, the MMU turned off and a trampoline copies the image to
//! our own load address and jumps to it with ABL's DTB in x0 - like a fresh boot.

use crate::sync::Global;
use crate::{arch, dtb, kprintln, usb};

const STAGE: usize = 9 << 20;
const TRAMP: usize = 4096; // last page of the staging area holds the trampoline

#[repr(C, align(4096))]
struct Stage([u8; STAGE]);

static BUF: Global<Stage> = Global::new(Stage([0; STAGE]));

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

#[derive(PartialEq)]
pub enum What {
    /// a kernel, started at once
    Kernel,
    /// only the user processes, the kernel stays
    User,
    /// a signed kernel, stored on the flash and then started
    Install,
    /// a signed program
    Package,
}

/// The number tools/build.sh wrote into an image's header.
pub fn build_of(image: &[u8]) -> u64 {
    u64::from_le_bytes(image[32..40].try_into().unwrap())
}

/// Where an image waits to be started.
pub fn stage() -> &'static mut [u8] {
    &mut BUF.get().0[..STAGE - TRAMP]
}

pub fn is_image(b: &[u8]) -> bool {
    b.len() > 64 && &b[56..60] == b"ARM\x64"
}

pub fn load(len: usize, want_crc: u32, what: What) {
    if len == 0 || len > STAGE - TRAMP {
        kprintln!("[kexec] bad length {} (max {})", len, STAGE - TRAMP);
        return;
    }
    kprintln!("[kexec] receiving {} bytes", len);
    let buf = &mut BUF.get().0;
    let mut got = 0;
    let mut last = arch::now_us();
    let mut pct = 0;
    while got < len {
        usb::poll();
        let mut progressed = false;
        while got < len {
            match usb::read_byte() {
                Some(b) => {
                    buf[got] = b;
                    got += 1;
                    progressed = true;
                }
                None => break,
            }
        }
        let now = arch::now_us();
        if progressed {
            last = now;
            let p = got * 10 / len;
            if p != pct {
                pct = p;
                crate::screen::progress(got, len);
            }
        } else if now - last > 5_000_000 {
            kprintln!("!!! [kexec] stalled at {} / {} bytes, aborted", got, len);
            return;
        }
    }
    let crc = crc32(&buf[..len]);
    if crc != want_crc {
        kprintln!("!!! [kexec] CRC {:#010x}, expected {:#010x}: aborted", crc, want_crc);
        return;
    }
    if what == What::User {
        crate::proc::update(&buf[..len]);
        return;
    }
    if what == What::Package {
        crate::package::add(&buf[..len]);
        return;
    }
    if what == What::Install && !crate::package::signed(&buf[..len]) {
        kprintln!("!!! [kexec] signature is wrong: aborted");
        return;
    }
    if !is_image(&buf[..len]) {
        kprintln!("!!! [kexec] not an arm64 Image: aborted");
        return;
    }
    if what == What::Install {
        // the storage thread writes it, then starts it
        crate::storage::install(len);
        return;
    }
    start(len);
}

/// Start the kernel that lies in `stage()`.
pub fn start(len: usize) {
    let buf = &BUF.get().0;
    let image_size = u64::from_le_bytes(buf[16..24].try_into().unwrap()) as usize;
    let (base, end) = crate::image_range();
    let src = buf.as_ptr() as usize;
    // dst (base) < src, so the trampoline's forward copy is safe even if they overlap
    if image_size > end - base || src <= base {
        kprintln!(
            "!!! [kexec] new image needs {:#x} bytes, we own {:#x}: fastboot boot it instead",
            image_size,
            end - base
        );
        return;
    }
    kprintln!("[kexec] CRC ok, image_size {:#x}: starting the new kernel", image_size);
    crate::screen::progress(len, len);
    // let the log line reach the PC, then stop all DMA
    let t = arch::now_us();
    while arch::now_us() - t < 300_000 {
        usb::poll();
    }
    usb::shutdown();
    crate::ufs::quiesce();
    crate::fs::sync();
    crate::display::show(0);
    if crate::sched::running() {
        crate::gic::stop();
    }
    arch::kexec(dtb::abl_addr(), base, src, len, src + STAGE - TRAMP)
}
