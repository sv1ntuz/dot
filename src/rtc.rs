//! PMIC RTC (PMK8550 SID0 RTC_RW at 0x6100), read-only: RDATA0..3 = seconds.
//! On Qualcomm phones Android usually keeps the real time as an offset in its own
//! storage, so the raw counter is only trusted when it looks like a current date.

use crate::{kprintln, spmi};

const MIN_PLAUSIBLE: u32 = 1_735_689_600; // 2025-01-01
const MAX_PLAUSIBLE: u32 = 4_102_444_800; // 2100-01-01

pub fn read() -> Option<u32> {
    let apid = spmi::find_apid(0, 0x61)?;
    let a = spmi::read(apid, 0x48, 4)?;
    let b = spmi::read(apid, 0x48, 4)?;
    // the low byte may roll over between reads
    let v = if a == b { a } else { spmi::read(apid, 0x48, 4)? };
    Some(v)
}

/// Seconds since 1970 if the RTC holds a plausible date.
pub fn unix() -> Option<u32> {
    let v = read();
    kprintln!("[rtc] raw {:?}", v);
    v.filter(|v| (MIN_PLAUSIBLE..MAX_PLAUSIBLE).contains(v))
}
