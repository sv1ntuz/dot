//! Programs that are not part of Dot. A package is one signed file:
//!   0 "DAPP"  4 ABI  8 rights it wants (P_*)  12 colour  16 name[24]  64 user image  .. signature[64]
//! It runs like the built-in apps, but with no rights except those the user has granted.

use crate::proto::*;
use crate::sync::Global;
use crate::{kprintln, proc, storage};

pub const MAX: usize = 1 << 20;

#[repr(C, align(64))]
struct Files([[u8; MAX]; NEXT]);
static FILES: Global<Files> = Global::new(Files([[0; MAX]; NEXT]));

#[derive(Clone, Copy)]
pub struct Slot {
    pub len: usize,
    pub granted: u32,
    pub decided: bool,
}
static SLOTS: Global<[Slot; NEXT]> = Global::new([Slot { len: 0, granted: 0, decided: false }; NEXT]);

/// The key whose owner may install systems and programs (tools/sign.py).
static KEY: &[u8; 32] = include_bytes!("pubkey.bin");

/// `file` ends with an Ed25519 signature over everything before it.
pub fn signed(file: &[u8]) -> bool {
    let Some(n) = file.len().checked_sub(64) else { return false };
    let Ok(sig) = ed25519_compact::Signature::from_slice(&file[n..]) else { return false };
    ed25519_compact::PublicKey::new(*KEY).verify(&file[..n], &sig).is_ok()
}

pub fn slot(i: usize) -> &'static mut Slot {
    &mut SLOTS.get()[i]
}

pub fn space(i: usize) -> &'static mut [u8] {
    &mut FILES.get().0[i]
}

pub fn file(i: usize) -> &'static [u8] {
    &FILES.get().0[i][..slot(i).len]
}

/// The user image inside.
pub fn image(i: usize) -> &'static [u8] {
    let f = file(i);
    &f[64..f.len() - 64]
}

fn word(f: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(f[o..o + 4].try_into().unwrap())
}

pub fn valid(f: &[u8]) -> Result<(), &'static str> {
    if f.len() < 192 || f.len() > MAX || &f[..4] != b"DAPP" {
        return Err("not a package");
    }
    if word(f, 4) > ABI {
        return Err("made for a newer Dot");
    }
    if f[16] == 0 || core::str::from_utf8(&f[16..40]).is_err() {
        return Err("no name");
    }
    if !signed(f) {
        return Err("signature is wrong");
    }
    Ok(())
}

/// Job -> what the user allowed it (P_*). None: a job of Dot itself.
pub fn granted(j: usize) -> Option<u32> {
    j.checked_sub(APP0 + NBUILT).filter(|&i| i < NEXT).map(|i| slot(i).granted)
}

/// Install or replace. Interrupts are off, `f` lies in the staging buffer.
pub fn add(f: &[u8]) {
    if let Err(e) = valid(f) {
        return kprintln!("!!! [package] {}", e);
    }
    let same = (0..NEXT).find(|&i| slot(i).len > 0 && file(i)[16..40] == f[16..40]);
    let Some(i) = same.or_else(|| (0..NEXT).find(|&i| slot(i).len == 0)) else {
        return kprintln!("!!! [package] all {} places are taken", NEXT);
    };
    // an update that wants no more than before keeps its rights
    let keep = same.is_some() && word(f, 8) & !word(file(i), 8) == 0;
    proc::quit(APP0 + NBUILT + i);
    space(i)[..f.len()].copy_from_slice(f);
    let s = slot(i);
    s.len = f.len();
    if !keep {
        (s.granted, s.decided) = (0, false);
    }
    if !proc::load_package(i) {
        s.len = 0;
        return kprintln!("!!! [package] broken image");
    }
    kprintln!("[package] {} installed in place {}", name(i), i);
    changed();
}

fn name(i: usize) -> &'static str {
    let n = &file(i)[16..40];
    core::str::from_utf8(&n[..n.iter().position(|&c| c == 0).unwrap_or(24)]).unwrap_or("?")
}

pub fn remove(i: usize) {
    if i < NEXT && slot(i).len > 0 {
        kprintln!("[package] {} removed", name(i));
        proc::quit(APP0 + NBUILT + i);
        *slot(i) = Slot { len: 0, granted: 0, decided: false };
        crate::fs::clear(APP0 + NBUILT + i);
        storage::changed(APP0 + NBUILT + i);
        changed();
    }
}

pub fn grant(i: usize, mask: u32) {
    if i < NEXT && slot(i).len > 0 {
        slot(i).granted = mask & word(file(i), 8);
        slot(i).decided = true;
        kprintln!("[package] {} may {:#x}", name(i), slot(i).granted);
        changed();
    }
}

fn changed() {
    storage::ask(storage::PACKAGES);
    proc::broadcast(&msg(M_PREFS, &[]));
}

/// SYS_PKGS: 64 bytes a slot, read by ui/pkg.rs.
pub fn table(out: &mut [u8]) {
    for (i, b) in out.chunks_exact_mut(64).take(NEXT).enumerate() {
        b.fill(0);
        let s = slot(i);
        if s.len > 0 {
            let f = file(i);
            b[0] = 1;
            b[4] = s.decided as u8;
            b[8..16].copy_from_slice(&f[8..16]);
            b[16..40].copy_from_slice(&f[16..40]);
        }
    }
}
