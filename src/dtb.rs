//! Minimal read-only flattened device tree walker (ABL's DTB).

use crate::sync::Global;

static DTB: Global<usize> = Global::new(0);

fn be32(p: *const u8) -> u32 {
    unsafe { u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]) }
}

const MAX: usize = 1 << 20;

#[repr(C, align(8))]
struct Buf([u8; MAX]);

static COPY: Global<Buf> = Global::new(Buf([0; MAX]));
/// (ABL's address, size) of the copy, for the boot log
static EARLY: Global<(usize, usize)> = Global::new((0, 0));

/// Copy ABL's DTB into our image. Must run BEFORE mmu_init: ABL puts the DTB
/// anywhere in RAM, and RAM outside our image is not mapped afterwards.
pub fn copy_early(addr: usize) {
    if addr == 0 || be32(addr as *const u8) != 0xd00d_feed {
        *EARLY.get() = (addr, 0);
        return;
    }
    let size = be32((addr + 4) as *const u8) as usize;
    if size > MAX {
        *EARLY.get() = (addr, usize::MAX);
        return;
    }
    let dst = COPY.get().0.as_mut_ptr();
    for i in 0..size {
        unsafe { dst.add(i).write_volatile((addr as *const u8).add(i).read_volatile()) };
    }
    *EARLY.get() = (addr, size);
}

/// Where ABL put the DTB (handed on to the next kernel by `kexec`).
pub fn abl_addr() -> usize {
    EARLY.get().0
}

pub fn init(_addr: usize) {
    let (addr, size) = *EARLY.get();
    match size {
        0 => crate::kprintln!("!!! [dtb] no valid DTB at {:#x}", addr),
        usize::MAX => crate::kprintln!("!!! [dtb] DTB at {:#x} larger than {} KiB, ignored", addr, MAX / 1024),
        _ => {
            crate::kprintln!("[dtb] {} bytes copied from {:#x}", size, addr);
            *DTB.get() = COPY.get().0.as_ptr() as usize;
        }
    }
}

pub fn size() -> usize {
    match *DTB.get() {
        0 => 0,
        a => be32((a + 4) as *const u8) as usize,
    }
}

fn cstr(p: *const u8) -> &'static str {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 && n < 256 {
        n += 1;
    }
    core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?")
}

/// Property `name` of the node at `path` ("/" or "/chosen"; one level deep).
pub fn prop(path: &str, name: &str) -> Option<&'static [u8]> {
    let base = *DTB.get();
    if base == 0 {
        return None;
    }
    let st = base + be32((base + 8) as *const u8) as usize;
    let strs = base + be32((base + 12) as *const u8) as usize;
    let want = path.trim_start_matches('/');
    let mut p = st;
    let mut depth = 0usize;
    let mut inside = false;
    loop {
        let tok = be32(p as *const u8);
        p += 4;
        match tok {
            1 => {
                let n = cstr(p as *const u8);
                p += (n.len() + 4) & !3;
                depth += 1;
                inside = if want.is_empty() {
                    depth == 1
                } else {
                    depth == 2 && (n == want || n.split('@').next() == Some(want))
                };
            }
            2 => {
                depth -= 1;
                inside = want.is_empty() && depth == 1;
            }
            3 => {
                let len = be32(p as *const u8) as usize;
                let off = be32((p + 4) as *const u8) as usize;
                let val = p + 8;
                if inside && cstr((strs + off) as *const u8) == name {
                    return Some(unsafe { core::slice::from_raw_parts(val as *const u8, len) });
                }
                p = val + ((len + 3) & !3);
            }
            4 => {}
            _ => return None,
        }
    }
}

pub fn prop_str(path: &str, name: &str) -> Option<&'static str> {
    let v = prop(path, name)?;
    let v = v.split(|&b| b == 0).next()?;
    core::str::from_utf8(v).ok()
}

pub fn model() -> Option<&'static str> {
    prop_str("/", "model")
}
