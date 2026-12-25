//! Read-only PMIC access through the SPMI arbiter v7 observer channel.
//!
//! Ported from Something UEFI's KeypadDeviceLib (proven on this phone): Volcano
//! arbiter at core 0xC400000, cnfg 0xC42D000, observer 0xC440000, EE 0. Only the
//! read command of our observer channel is ever issued; nothing is written to a PMIC.

use crate::arch;

const CORE: usize = 0x0C40_0000;
const CNFG: usize = 0x0C42_D000;
const OBSRVR: usize = 0x0C44_0000;
const EE: usize = 0;
const MAX_APID: u32 = 1024;

const ARB_CMD: usize = 0x00;
const ARB_STATUS: usize = 0x08;
const ARB_RDATA0: usize = 0x18;
const OP_EXT_READL: u32 = 1;

fn rd(a: usize) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}

fn wr(a: usize, v: u32) {
    unsafe { (a as *mut u32).write_volatile(v) }
}

pub fn version() -> u32 {
    rd(CORE)
}

pub fn ok() -> bool {
    (0x7000_0000..0x8000_0000).contains(&version())
}

/// APID of peripheral `sid:periph`, preferring the one our EE owns.
pub fn find_apid(sid: u8, periph: u8) -> Option<u16> {
    if !ok() {
        return None;
    }
    let ppid = ((sid as u32) << 8) | periph as u32;
    let count = rd(CORE + 4) & 0x7ff;
    if count > MAX_APID {
        return None;
    }
    let mut found = None;
    for i in 0..count as usize {
        let map = rd(CORE + 0x2000 + 4 * i);
        if map == 0 || (map >> 8) & 0xfff != ppid {
            continue;
        }
        if found.is_none() || rd(CNFG + 4 * i) & 7 == EE as u32 {
            found = Some(i as u16);
        }
    }
    found
}

/// Read up to 4 bytes starting at `addr` (low byte of the peripheral register).
pub fn read(apid: u16, addr: u8, n: usize) -> Option<u32> {
    let chan = OBSRVR + 0x8000 * EE + 0x20 * apid as usize;
    let bc = (n.clamp(1, 4) - 1) as u32;
    wr(chan + ARB_CMD, (OP_EXT_READL << 27) | ((addr as u32) << 4) | bc);
    for _ in 0..1000 {
        let st = rd(chan + ARB_STATUS);
        if st & 1 != 0 {
            if st & 0b1110 != 0 {
                return None;
            }
            return Some(rd(chan + ARB_RDATA0));
        }
        arch::delay_us(1);
    }
    None
}

pub fn read8(apid: u16, addr: u8) -> Option<u8> {
    read(apid, addr, 1).map(|v| v as u8)
}
