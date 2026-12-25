//! Files of the jobs: one private file each, plus the system settings. Lives in a fixed
//! piece of RAM that neither a live update nor a hot reload clears. It is NOT flash:
//! a restart of the phone empties it.

use crate::proto::*;

pub const BASE: usize = 0xBF00_0000;
pub const LEN: usize = 0x0100_0000;
pub const PREFS: usize = NJOBS;
pub const CLIP: usize = NJOBS + 1;
pub const FILES: usize = NJOBS + 2;

const MAGIC: u64 = 0x33_7366_2e74_6f64; // "dot.fs3"
const SLOT: usize = 64 * 1024;
const BIG: usize = 4 << 20; // offset of the drawing

fn lens() -> &'static mut [u32] {
    unsafe { core::slice::from_raw_parts_mut((BASE + 8) as *mut u32, FILES) }
}

fn slot(file: usize) -> (usize, usize) {
    if file == PAINT_JOB { (BASE + BIG, PIXELS * 4) } else { (BASE + (file + 1) * SLOT, SLOT) }
}

/// True if files from before a hot reload are still there.
pub fn init() -> bool {
    let m = BASE as *mut u64;
    unsafe {
        let old = m.read() == MAGIC && lens().iter().enumerate().all(|(i, &l)| l as usize <= slot(i).1);
        if !old {
            lens().fill(0);
            m.write(MAGIC);
        }
        old
    }
}

pub fn read(file: usize, out: &mut [u8]) -> usize {
    let n = (lens()[file] as usize).min(out.len());
    unsafe { core::ptr::copy_nonoverlapping(slot(file).0 as *const u8, out.as_mut_ptr(), n) };
    n
}

pub fn write(file: usize, data: &[u8]) -> usize {
    let (at, max) = slot(file);
    if data.len() > max {
        return 0;
    }
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), at as *mut u8, data.len()) };
    lens()[file] = data.len() as u32;
    crate::storage::changed(file);
    data.len()
}

/// What is in a file now, its whole slot, and its length (for storage.rs).
pub fn data(file: usize) -> &'static [u8] {
    let (at, max) = slot(file);
    unsafe { core::slice::from_raw_parts(at as *const u8, (lens()[file] as usize).min(max)) }
}

pub fn space(file: usize) -> &'static mut [u8] {
    let (at, max) = slot(file);
    unsafe { core::slice::from_raw_parts_mut(at as *mut u8, max) }
}

pub fn set_len(file: usize, len: usize) {
    lens()[file] = len.min(slot(file).1) as u32;
}

pub fn clear(file: usize) {
    lens()[file] = 0;
}

/// Before `kexec` turns the caches off.
pub fn sync() {
    crate::arch::dcache_clean(BASE, LEN);
}

pub fn set_tz(tz: i32) {
    let mut b = [0u8; 32];
    let mut p = PREFS0;
    if read(PREFS, &mut b) == 32 {
        for (d, s) in p.iter_mut().zip(b.chunks_exact(4)) {
            *d = i32::from_le_bytes(s.try_into().unwrap());
        }
    }
    p[4] = tz;
    for (d, s) in b.chunks_exact_mut(4).zip(p) {
        d.copy_from_slice(&s.to_le_bytes());
    }
    write(PREFS, &b);
}
