//! Phone buttons, polled over SPMI (read-only):
//!   PMK8550  SID0 PON_HLOS 0x1300 RT_STS bit7 = Power, bit6 = Volume Down
//!   PMXR2230 SID1 GPIO6    0x8D00 RT_STS bit0 = Volume Up (active low)
//! Events: Vol+ = Up, Vol- = Down (both auto-repeat), Power short = Ok,
//! Power held 0.6 s = Back.

use crate::sync::Global;
use crate::proto::Key;
use crate::{arch, kprintln, spmi};

struct Btn {
    name: &'static str,
    sid: u8,
    base: u16,
    ptype: u8, // expected PERPH_TYPE, 0 = don't check
    mask: u8,
    active_low: bool,
    apid: u16,
    on: bool,
    down: bool,
    since: u64,
    next_rep: u64,
    fired: bool,
}

const fn btn(name: &'static str, sid: u8, base: u16, ptype: u8, mask: u8, active_low: bool) -> Btn {
    Btn { name, sid, base, ptype, mask, active_low, apid: 0, on: false, down: false, since: 0, next_rep: 0, fired: false }
}

struct Keys {
    b: [Btn; 3],
    last_poll: u64,
    queue: [Option<Key>; 8],
    qh: usize,
    qt: usize,
    any: bool,
}

static KEYS: Global<Keys> = Global::new(Keys {
    b: [
        btn("VolUp", 1, 0x8D00, 0x10, 1 << 0, true),
        btn("VolDown", 0, 0x1300, 0, 1 << 6, false),
        btn("Power", 0, 0x1300, 0, 1 << 7, false),
    ],
    last_poll: 0,
    queue: [None; 8],
    qh: 0,
    qt: 0,
    any: false,
});

pub fn init() {
    kprintln!("[keys] SPMI arbiter version {:#010x}", spmi::version());
    for b in KEYS.get().b.iter_mut() {
        b.on = false;
        if let Some(apid) = spmi::find_apid(b.sid, (b.base >> 8) as u8) {
            b.apid = apid;
            let t = spmi::read8(apid, 0x04);
            b.on = matches!(t, Some(t) if b.ptype == 0 || t == b.ptype);
            kprintln!("[keys] {} sid {} @{:#06x} apid {} type {:?} -> {}", b.name, b.sid, b.base, apid, t, if b.on { "on" } else { "OFF" });
        } else {
            kprintln!("!!! [keys] {} sid {} @{:#06x} not mapped", b.name, b.sid, b.base);
        }
    }
}

fn pressed(b: &Btn) -> Option<bool> {
    let st = spmi::read8(b.apid, 0x10)?;
    let level = st & b.mask != 0;
    Some(level != b.active_low)
}

/// A volume key held right now: Some(true) up, Some(false) down.
pub fn held() -> Option<bool> {
    let k = KEYS.get();
    let is = |i: usize| k.b[i].on && pressed(&k.b[i]) == Some(true);
    if is(0) { Some(true) } else if is(1) { Some(false) } else { None }
}

fn push(k: &mut Keys, key: Key) {
    let n = (k.qh + 1) % k.queue.len();
    if n != k.qt {
        k.queue[k.qh] = Some(key);
        k.qh = n;
    }
    k.any = true;
}

/// Poll every 10 ms; returns the next queued key event.
pub fn poll() -> Option<Key> {
    let k = KEYS.get();
    let now = arch::now_us();
    if now - k.last_poll >= 10_000 {
        k.last_poll = now;
        for i in 0..3 {
            let b = &k.b[i];
            if !b.on {
                continue;
            }
            let Some(p) = pressed(b) else { continue };
            let b = &mut k.b[i];
            let mut ev = None;
            if p && !b.down {
                b.down = true;
                b.since = now;
                b.fired = false;
                b.next_rep = now + 450_000;
                if i < 2 {
                    ev = Some(if i == 0 { Key::Up } else { Key::Down });
                }
            } else if p && b.down {
                if i < 2 && now >= b.next_rep {
                    b.next_rep = now + 110_000;
                    ev = Some(if i == 0 { Key::Up } else { Key::Down });
                } else if i == 2 && !b.fired && now - b.since >= 600_000 {
                    b.fired = true;
                    ev = Some(Key::Back);
                }
            } else if !p && b.down {
                b.down = false;
                if i == 2 && !b.fired && now - b.since >= 20_000 {
                    ev = Some(Key::Ok);
                }
            }
            if let Some(e) = ev {
                push(k, e);
            }
        }
    }
    if k.qt != k.qh {
        let e = k.queue[k.qt].take();
        k.qt = (k.qt + 1) % k.queue.len();
        return e;
    }
    None
}

/// Inject a key (USB shell `key` command).
pub fn inject(key: Key) {
    push(KEYS.get(), key);
}

/// True once any button was pressed (or injected).
pub fn touched() -> bool {
    KEYS.get().any
}
