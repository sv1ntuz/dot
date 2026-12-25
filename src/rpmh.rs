//! RPMh: look a regulator up in AOP's command database and vote it on through an
//! active TCS of the application processor's RSC.
//!
//! Register facts from UniXNU's QcomRpmh / AsteroidsTouchProbe (BSD-2-Clause-Patent),
//! which ran on this phone. Only two rails are ever voted: the touch controller's
//! 3.3 V (ldob22) and 1.8 V (ldob11), at exactly those voltages.

use crate::arch;

pub const CMD_DB: usize = 0x81C6_0000;
pub const CMD_DB_LEN: usize = 0x2_0000;
const MAGIC: u32 = 0x0c03_30db;
const TCS_BLOCK: usize = 0x17A2_0000 + 0xd00;
const DRV_ID: usize = 0x17A2_0000;
const TCS: usize = 2;
const STRIDE: usize = 672;

fn rd(a: usize) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}

fn wr(a: usize, v: u32) {
    unsafe {
        (a as *mut u32).write_volatile(v);
        core::arch::asm!("dsb sy", options(nostack));
    }
}

/// The database is mapped as device memory: aligned 32-bit reads only.
fn db8(off: usize) -> u8 {
    (rd(CMD_DB + (off & !3)) >> (8 * (off & 3))) as u8
}

fn db16(off: usize) -> usize {
    db8(off) as usize | (db8(off + 1) as usize) << 8
}

/// Address of resource `name` ("ldob11"), None if the database is missing or lacks it.
pub fn find(name: &str) -> Option<u32> {
    if rd(CMD_DB + 4) != MAGIC {
        return None;
    }
    let mut id = [0u8; 8];
    for (d, s) in id.iter_mut().zip(name.bytes()) {
        *d = s;
    }
    for s in 0..8 {
        let slave = 8 + 16 * s;
        if db16(slave) == 0 {
            break;
        }
        let heads = 144 + db16(slave + 2);
        for e in 0..db16(slave + 6).min(512) {
            let at = heads + 24 * e;
            if at + 24 > CMD_DB_LEN {
                break;
            }
            if (0..8).all(|i| db8(at + i) == id[i]) {
                let a = db16(at + 16) | db16(at + 18) << 16;
                return (a != 0).then_some(a as u32);
            }
        }
    }
    None
}

struct Layout {
    wait: usize,
    control: usize,
    status: usize,
    enable: usize,
    msgid: usize,
}

fn wait_for(limit_us: u64, f: impl Fn() -> bool) -> bool {
    let end = arch::now_us() + limit_us;
    while !f() {
        if arch::now_us() > end {
            return f();
        }
    }
    true
}

fn send(addr: u32, value: u32) -> Result<(), &'static str> {
    let l = if (rd(DRV_ID) >> 16) & 0xff >= 3 {
        Layout { wait: 0x20, control: 0x24, status: 0x28, enable: 0x2c, msgid: 0x34 }
    } else {
        Layout { wait: 0x10, control: 0x14, status: 0x18, enable: 0x1c, msgid: 0x30 }
    };
    let b = TCS_BLOCK + STRIDE * TCS;
    if rd(b + l.status) & 1 == 0 || rd(b + l.control) != 0 || rd(b + l.enable) != 0 {
        return Err("TCS busy");
    }
    wr(TCS_BLOCK + 8, 1 << TCS); // irq clear
    wr(b + l.msgid, 8 | 1 << 8 | 1 << 16); // 4-byte write, response requested
    wr(b + l.msgid + 4, addr);
    wr(b + l.msgid + 8, value);
    wr(b + l.wait, 1);
    wr(b + l.enable, 1);
    wr(b + l.control, 1 << 16);
    wr(b + l.control, 1 << 16 | 1 << 24);
    let done = wait_for(20_000, || rd(b + l.msgid + 12) & (1 << 16) != 0);
    if !wait_for(20_000, || rd(b + l.status) & 1 != 0) {
        return Err("TCS did not go idle"); // leave it as it is
    }
    wr(TCS_BLOCK + 8, 1 << TCS);
    wr(b + l.control, 0);
    wr(b + l.enable, 0);
    if done { Ok(()) } else { Err("no completion") }
}

/// Regulator on in high-power mode at `mv` millivolts.
pub fn rail_on(addr: u32, mv: u32) -> Result<(), &'static str> {
    send(addr + 8, 7)?; // mode
    send(addr, mv)?; // voltage
    send(addr + 4, 1) // enable
}
