//! Dot's files on the flash: DotFS in the first part of `userdata`. The RAM store (fs.rs)
//! stays what everybody reads; what changes there is written out a moment later.
//! One thread owns the controller after boot, others only leave requests.

use crate::dotfs::{Disk, Fs, BLOCK};
use crate::sync::Global;
use crate::{arch, fs, kexec, kprintln, package, proto, sched, ufs, usb};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use fs::FILES;

impl Disk for ufs::Area {
    fn blocks(&self) -> u32 {
        self.len
    }
    fn read(&mut self, n: u32, b: &mut [u8; BLOCK]) -> bool {
        ufs::Area::read(self, n, b).is_ok()
    }
    fn write(&mut self, n: u32, b: &[u8; BLOCK]) -> bool {
        ufs::Area::write(self, n, b).is_ok()
    }
    fn flush(&mut self) -> bool {
        ufs::Area::sync(self).is_ok()
    }
}

struct State {
    fs: Fs,
    area: Option<ufs::Area>,
}

static S: Global<State> = Global::new(State { fs: Fs::new(), area: None });
static DIRTY: AtomicU32 = AtomicU32::new(0);
static ASK: AtomicU32 = AtomicU32::new(0);

pub const LIST: u32 = 1;
pub const FORMAT: u32 = 2;
pub const ERASE: u32 = 4;
pub const REBOOT: u32 = 8;
pub const OFF: u32 = 16;
pub const CHECK: u32 = 32;
pub const DUMP: u32 = 64;
pub const INSTALL: u32 = 128;
pub const PACKAGES: u32 = 256;
const WIPE: u32 = 512;
/// What a reset leaves: the installed system and what belongs to it.
const KEEP: [&str; 3] = ["system", "trial", "flashed"];

/// A system written with `flash.sh` or `restore.sh` carries a mark: it starts with an empty phone, once.
fn clean_start(s: &mut State) -> bool {
    let mark = unsafe { core::ptr::read_volatile((crate::image_range().0 + 40) as *const u64) };
    let Some(a) = s.area.as_mut() else { return false };
    let mut seen = [0; 8];
    let _ = s.fs.read(a, "flashed", &mut seen);
    if mark <= u64::from_le_bytes(seen) {
        return false;
    }
    if let Err(e) = s.fs.clear(a, &KEEP).and_then(|()| s.fs.write(a, "flashed", &mark.to_le_bytes())) {
        kprintln!("!!! [storage] clean start: {:?}", e);
        return false;
    }
    (0..FILES).for_each(fs::clear);
    kprintln!("[storage] new system: everything erased");
    ask(WIPE);
    true
}

fn wipe() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    let t = arch::now_us();
    let r = s.fs.wipe(a, &mut |n| {
        if n % 64 == 0 {
            sched::sleep_ms(1);
        }
    });
    kprintln!("[storage] old data overwritten: {:?}, {} ms", r, (arch::now_us() - t) / 1000);
}

/// The log of a start without a PC, to be read later with `disk log`.
static LOG: Global<[u8; 32768]> = Global::new([0; 32768]);
fn keep_log() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    if usb::idle() && s.fs.mounted() {
        let n = crate::log::tail(LOG.get());
        let _ = s.fs.write(a, "log", &LOG.get()[..n as usize]);
    }
}

fn show_log() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    if let Ok(Some(n)) = s.fs.read(a, "log", LOG.get()) {
        kprintln!("---- last start without a PC\n{}\n----", core::str::from_utf8(&LOG.get()[..n]).unwrap_or("(not text)"));
    }
}
pub const LOGS: u32 = 1024;

const PLACE: [&str; proto::NEXT] = ["p0", "p1", "p2", "p3"];

fn load_packages(s: &mut State) {
    let Some(a) = s.area.as_mut() else { return };
    let mut g = [0u8; 8 * proto::NEXT];
    let _ = s.fs.read(a, "grants", &mut g);
    for (i, n) in PLACE.iter().enumerate() {
        let Ok(Some(len)) = s.fs.read(a, n, package::space(i)) else { continue };
        if let Err(e) = package::valid(&package::space(i)[..len]) {
            kprintln!("!!! [package] place {}: {}", i, e);
            continue;
        }
        *package::slot(i) = package::Slot { len, granted: g[8 * i] as u32, decided: g[8 * i + 4] != 0 };
    }
}

fn save_packages() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    if !s.fs.mounted() {
        return;
    }
    let mut g = [0u8; 8 * proto::NEXT];
    let mut r = Ok(());
    for (i, n) in PLACE.iter().enumerate() {
        let p = package::slot(i);
        (g[8 * i], g[8 * i + 4]) = (p.granted as u8, p.decided as u8);
        r = r.and(if p.len > 0 { s.fs.write(a, n, package::file(i)) } else { s.fs.remove(a, n) });
    }
    if let Err(e) = r.and(s.fs.write(a, "grants", &g)) {
        kprintln!("!!! [package] not saved: {:?}", e);
    }
}

static NEW_LEN: AtomicU32 = AtomicU32::new(0);

/// A checked kernel of `len` bytes lies in kexec's staging buffer.
pub fn install(len: usize) {
    NEW_LEN.store(len as u32, Relaxed);
    ask(INSTALL);
}

fn do_install() {
    let len = NEW_LEN.load(Relaxed) as usize;
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return kprintln!("!!! [install] no storage") };
    let image = &kexec::stage()[..len];
    let r = s.fs.remove(a, "trial").and_then(|()| s.fs.write(a, "system", image));
    match r {
        Ok(()) => {
            kprintln!("[install] build {} saved, starting it", kexec::build_of(image));
            save();
            apply();
        }
        Err(e) => kprintln!("!!! [install] {:?}", e),
    }
}

/// Start the installed update if it is newer than the running kernel. One that did not
/// come up last time is thrown away: the flashed system is what remains.
pub fn apply() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    if !s.fs.mounted() {
        return;
    }
    let len = match s.fs.read(a, "system", kexec::stage()) {
        Ok(Some(len)) => len,
        Ok(None) => return,
        Err(e) => return kprintln!("!!! [update] {:?}", e),
    };
    let image = &kexec::stage()[..len];
    let (_, end) = crate::image_range();
    let own = unsafe { core::ptr::read_volatile((crate::image_range().0 + 32) as *const u64) };
    if !package::signed(image) {
        return kprintln!("!!! [update] the installed system has no valid signature");
    }
    if !kexec::is_image(image) || end == 0 || kexec::build_of(image) <= own {
        return;
    }
    let build = kexec::build_of(image).to_le_bytes();
    let mut tried = [0; 8];
    if s.fs.read(a, "trial", &mut tried) == Ok(Some(8)) && tried == build {
        kprintln!("!!! [update] it did not start last time: removed");
        let _ = s.fs.remove(a, "system");
        let _ = s.fs.remove(a, "trial");
        return;
    }
    if s.fs.write(a, "trial", &build).is_err() {
        return;
    }
    kprintln!("[update] starting the installed build {}", kexec::build_of(image));
    arch::critical(|| kexec::start(len));
}

/// This kernel is up and running: it has passed its trial.
fn passed() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    let own = unsafe { core::ptr::read_volatile((crate::image_range().0 + 32) as *const u64) };
    let mut tried = [0; 8];
    if s.fs.mounted() && s.fs.read(a, "trial", &mut tried) == Ok(Some(8)) && u64::from_le_bytes(tried) == own {
        let _ = s.fs.remove(a, "trial");
        kprintln!("[update] build {} works", own);
    }
}
static WHICH: Global<([u8; 36], usize)> = Global::new(([0; 36], 0));

/// Shell: `disk dump NAME`.
pub fn dump_of(name: &str) {
    let w = WHICH.get();
    w.1 = name.len().min(36);
    w.0[..w.1].copy_from_slice(&name.as_bytes()[..w.1]);
    ask(DUMP);
}

fn crc(mut c: u32, data: &[u8]) -> u32 {
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = c >> 1 ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1));
        }
    }
    c
}

/// A whole partition as hex lines for tools/backup.py; blocks of zeros are left out.
fn dump() {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    static DATA: Global<[u8; BLOCK]> = Global::new([0; BLOCK]);
    static LINE: Global<[u8; 16 + 2 * BLOCK]> = Global::new([0; 16 + 2 * BLOCK]);
    let w = WHICH.get();
    let (lun, first, len) = match ufs::find(&w.0[..w.1]) {
        Ok(p) => p,
        Err(e) => return kprintln!("!!! [dump] {}", e),
    };
    kprintln!("\nDUMP {}", len);
    let (data, line) = (DATA.get(), LINE.get());
    let (mut sum, mut sent) = (!0, 0u64);
    for n in 0..len {
        if let Err(e) = ufs::read(lun, first + n, data) {
            return kprintln!("!!! [dump] block {}: {}", n, e);
        }
        sum = crc(sum, data);
        if data.iter().all(|&b| b == 0) {
            continue;
        }
        sent += 1;
        line[..2].copy_from_slice(b"D ");
        for i in 0..8 {
            line[2 + i] = HEX[(n >> (28 - 4 * i)) as usize & 15];
        }
        line[10] = b' ';
        for (i, &b) in data.iter().enumerate() {
            line[11 + 2 * i] = HEX[(b >> 4) as usize];
            line[12 + 2 * i] = HEX[(b & 15) as usize];
        }
        line[11 + 2 * BLOCK] = b'\r';
        line[12 + 2 * BLOCK] = b'\n';
        let end = arch::now_us() + 20_000_000;
        while arch::critical(crate::log::backlog) > 96 * 1024 {
            if arch::now_us() > end {
                return; // nobody is reading
            }
            sched::sleep_ms(1);
        }
        crate::log::raw(&line[..13 + 2 * BLOCK]);
    }
    kprintln!("\nENDDUMP {} {:08x}", sent, !sum);
}
pub fn ask(what: u32) {
    ASK.fetch_or(what, Relaxed);
}

/// A file in RAM changed.
pub fn changed(file: usize) {
    DIRTY.fetch_or(1 << file, Relaxed);
}

fn name(file: usize) -> [u8; 3] {
    // names on the flash stay the same when jobs are added
    let (k, n) = match file {
        fs::PREFS => (b'f', 21),
        fs::CLIP => (b'c', 0),
        f if f >= proto::APP0 + proto::NBUILT => (b'x', f - proto::APP0 - proto::NBUILT),
        f => (b'f', f),
    };
    [k, b'0' + (n / 10) as u8, b'0' + (n % 10) as u8]
}

fn text(n: &[u8; 3]) -> &str {
    core::str::from_utf8(n).unwrap_or("f")
}

/// Before the processes start. `kept`: RAM has the files from before a hot reload,
/// they are newer than the flash.
pub fn boot(kept: bool) {
    let s = S.get();
    s.area = match ufs::userdata() {
        Ok(a) => Some(a),
        Err(e) => return kprintln!("!!! [storage] {}", e),
    };
    let Some(a) = s.area.as_mut() else { return };
    if let Err(e) = s.fs.mount(a) {
        return kprintln!("[storage] no DotFS on userdata ({:?}); files stay in RAM", e);
    }
    let kept = !clean_start(s) && kept;
    load_packages(s);
    let Some(a) = s.area.as_mut() else { return };
    if kept {
        DIRTY.store((1 << FILES) - 1, Relaxed);
    } else {
        for f in 0..FILES {
            let n = name(f);
            match s.fs.read(a, text(&n), fs::space(f)) {
                Ok(Some(len)) => fs::set_len(f, len),
                Ok(None) => {}
                Err(e) => kprintln!("!!! [storage] file {}: {:?}", f, e),
            }
        }
    }
    let (n, bytes) = s.fs.usage();
    kprintln!("[storage] DotFS mounted: {} files, {} KiB", n, bytes / 1024);
}

fn save() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    if !s.fs.mounted() {
        return;
    }
    let todo = DIRTY.swap(0, Relaxed);
    for f in (0..FILES).filter(|f| todo >> f & 1 != 0) {
        let n = name(f);
        let data = fs::data(f);
        let r = if data.is_empty() { s.fs.remove(a, text(&n)) } else { s.fs.write(a, text(&n), data) };
        if let Err(e) = r {
            kprintln!("!!! [storage] file {} not saved: {:?}", f, e);
            DIRTY.fetch_or(1 << f, Relaxed);
        }
    }
}

/// Read every file back from the flash (checksums included) and compare with RAM.
fn check() {
    static BACK: Global<[u8; crate::proto::PIXELS * 4]> = Global::new([0; crate::proto::PIXELS * 4]);
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return };
    let (mut same, mut bad) = (0, 0);
    for f in 0..FILES {
        let n = name(f);
        let want = fs::data(f);
        match s.fs.read(a, text(&n), BACK.get()) {
            Ok(Some(len)) if &BACK.get()[..len] == want => same += 1,
            Ok(None) if want.is_empty() => {}
            _ => bad += 1,
        }
    }
    kprintln!("[storage] check: {} files match the flash, {} differ", same, bad);
}

fn format() {
    let s = S.get();
    let Some(a) = s.area.as_mut() else { return kprintln!("!!! [storage] no userdata") };
    match s.fs.format(a) {
        Ok(()) => {
            kprintln!("[storage] userdata formatted: DotFS, {} MiB", a.len / 256);
            DIRTY.store((1 << FILES) - 1, Relaxed);
        }
        Err(e) => kprintln!("!!! [storage] format: {:?}", e),
    }
}

pub fn thread() -> ! {
    let mut quiet = 0;
    let mut ticks = 0u32;
    loop {
        sched::sleep_ms(100);
        let ask = ASK.swap(0, Relaxed);
        if ask & LIST != 0 {
            ufs::list();
            let s = S.get();
            let (n, b) = s.fs.usage();
            kprintln!("[storage] mounted {}, {} files, {} KiB, waiting {:#x}", s.fs.mounted(), n, b / 1024, DIRTY.load(Relaxed));
        }
        if ask & DUMP != 0 {
            dump();
        }
        if ask & CHECK != 0 {
            check();
        }
        if ask & FORMAT != 0 {
            format();
        }
        if ask & INSTALL != 0 {
            do_install();
        }
        if ask & PACKAGES != 0 {
            save_packages();
        }
        if ask & ERASE != 0 {
            // as on a phone: the data goes, the installed system stays, then the first start again
            crate::mode::erasing();
            let s = S.get();
            if let Some(a) = s.area.as_mut() {
                let r = s.fs.clear(a, &KEEP);
                kprintln!("[storage] settings, files and programs erased: {:?}", r);
            }
            wipe();
            arch::critical(|| {
                (0..FILES).for_each(fs::clear);
                DIRTY.store(0, Relaxed);
                fs::sync();
                arch::system_reset()
            });
        }
        ticks += 1;
        if ask & WIPE != 0 {
            wipe();
        }
        if ask & LOGS != 0 {
            show_log();
        }
        if ticks == 200 {
            keep_log();
            passed();
        }
        // half a second after a change, or at once before the power goes
        quiet = if DIRTY.load(Relaxed) != 0 { quiet + 1 } else { 0 };
        if quiet >= 5 || ask & (REBOOT | OFF) != 0 {
            save();
            quiet = 0;
        }
        if ask & (REBOOT | OFF) != 0 {
            let t = arch::now_us();
            while arch::now_us() - t < 200_000 {
                arch::critical(usb::poll);
            }
            if ask & OFF != 0 {
                arch::system_off()
            } else {
                arch::system_reset()
            }
        }
    }
}
