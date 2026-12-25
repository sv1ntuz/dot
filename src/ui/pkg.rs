//! Installed programs as every process sees them: slots behind the built-in apps.

use crate::proto::{NBUILT, NEXT};
use crate::sync::Global;

#[derive(Clone, Copy)]
pub struct Pkg {
    pub used: bool,
    /// the user has said yes or no to the rights
    pub decided: bool,
    pub want: u32,
    pub color: u32,
    pub name: [u8; 24],
}

const NONE: Pkg = Pkg { used: false, decided: false, want: 0, color: 0, name: [0; 24] };
static T: Global<[Pkg; NEXT]> = Global::new([NONE; NEXT]);

/// From SYS_PKGS: 64 bytes a slot.
pub fn set(b: &[u8]) {
    for (p, b) in T.get().iter_mut().zip(b.chunks_exact(64)) {
        let r = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        *p = Pkg { used: r(0) != 0, decided: r(4) != 0, want: r(8), color: r(12), name: b[16..40].try_into().unwrap() };
    }
}

pub fn get(slot: usize) -> Option<&'static Pkg> {
    T.get().get(slot).filter(|p| p.used)
}

/// The program with this app number.
pub fn of(app: usize) -> Option<&'static Pkg> {
    app.checked_sub(NBUILT).and_then(get)
}

/// A bit for every app number in use.
pub fn mask() -> i32 {
    (0..NEXT).filter(|&i| get(i).is_some()).fold(0, |m, i| m | 1 << (NBUILT + i))
}

impl Pkg {
    pub fn name(&self) -> &str {
        let n = self.name.iter().position(|&c| c == 0).unwrap_or(24);
        core::str::from_utf8(&self.name[..n]).unwrap_or("?")
    }
    /// Has to be asked before its first start.
    pub fn asks(&self) -> bool {
        self.want != 0 && !self.decided
    }
}

/// Icon of a program: its colour and a dot. ARGB; `n` = side of the icon.
pub fn icon(app: usize, x: i32, y: i32, n: i32) -> u32 {
    let c = of(app).map_or(0x8e8e93, |p| p.color);
    let r = n * 2 / 9;
    let (dx, dy) = ((r - x).max(x - n + 1 + r).max(0), (r - y).max(y - n + 1 + r).max(0));
    if dx * dx + dy * dy > r * r {
        return 0;
    }
    let (cx, cy) = (2 * x - n, 2 * y - n);
    if cx * cx + cy * cy < n * n / 5 {
        return 0xffff_ffff;
    }
    // a little lighter at the top
    let k = ((n - y) * 60 / n) as u32;
    let ch = |s: u32| { let v = c >> s & 255; (v + (255 - v) * k / 255) << s };
    0xff00_0000 | ch(16) | ch(8) | ch(0)
}
