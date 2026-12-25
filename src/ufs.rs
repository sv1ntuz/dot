//! UFS storage. Reads anything; writes only the start of `userdata` (DotFS). ABL leaves the controller running and linked; we adopt it
//! as our UEFI does (SomethingUfsDxe): no reset, no PHY code, only our own request list
//! and an SMMU entry without translation.

use crate::arch::{dcache_clean, dcache_invalidate, now_us};
use crate::sync::Global;
use crate::kprintln;
use core::ptr::{read_volatile, write_volatile};

const GCC: usize = 0x0010_0000;
const HC: usize = 0x01D8_4000;
const SMMU: usize = 0x1500_0000;
const STREAM: u32 = 0x60;
pub const BLOCK: usize = 4096;

#[repr(C, align(4096))]
struct Dma {
    list: [u32; 1024],
    cmd: [u8; 4096],
    data: [u8; BLOCK],
}

static DMA: Global<Dma> = Global::new(Dma { list: [0; 1024], cmd: [0; 4096], data: [0; BLOCK] });
static UP: Global<bool> = Global::new(false);
/// The only place writes may go: (unit, first block, blocks), inside `userdata`.
static OPEN: Global<(u8, u64, u64)> = Global::new((0, 0, 0));

fn r(a: usize) -> u32 {
    unsafe { read_volatile(a as *const u32) }
}

fn w(a: usize, v: u32) {
    unsafe {
        write_volatile(a as *mut u32, v);
        core::arch::asm!("dsb sy", options(nostack));
    }
}

fn smmu_bypass() -> Result<(), &'static str> {
    let (id0, id1) = (r(SMMU + 0x20), r(SMMU + 0x24));
    let count = ((id0 & 0xff) as usize).min(128);
    let banks = (id1 & 0xff) as usize;
    let pages = 1usize << (((id1 >> 28) & 7) + 1);
    if id1 >> 31 != 0 || count == 0 || banks < 2 || (pages + banks) * 4096 > 0x20_0000 {
        return Err("smmu geometry");
    }
    let (mut slot, mut free) = (None, None);
    for i in 0..count {
        let smr = r(SMMU + 0x800 + 4 * i);
        if smr >> 31 == 0 {
            free = free.or(Some(i));
            continue;
        }
        let mask = (smr >> 16) & 0x7fff;
        if ((smr ^ STREAM) & 0x7fff) & !mask == 0 {
            if mask != 0 {
                return Err("smmu stream is shared");
            }
            slot = Some(i);
            break;
        }
    }
    let slot = slot.or(free).ok_or("no free SMR")?;
    // the highest context bank no other stream uses
    let used = |b: usize| (0..count).any(|i| i != slot && r(SMMU + 0x800 + 4 * i) >> 31 != 0 && {
        let s = r(SMMU + 0xc00 + 4 * i);
        (s >> 16) & 3 == 0 && (s & 0xff) as usize == b
    });
    let bank = (1..banks).rev().find(|&b| !used(b)).ok_or("no free context bank")?;
    let cb = SMMU + (pages + bank) * 4096;
    w(cb, 0); // no translation
    w(SMMU + 0x1800 + 4 * bank, 1); // 64 bit
    w(SMMU + 0x1000 + 4 * bank, 0x10000); // stage 1, stage 2 bypass
    w(SMMU + 0xc00 + 4 * slot, bank as u32);
    w(SMMU + 0x800 + 4 * slot, 1 << 31 | STREAM);
    if r(cb) != 0 || r(SMMU + 0xc00 + 4 * slot) != bank as u32 || r(SMMU + 0x800 + 4 * slot) != 1 << 31 | STREAM {
        return Err("smmu refused");
    }
    Ok(())
}

fn init() -> Result<(), &'static str> {
    if *UP.get() {
        return Ok(());
    }
    let (gdsc, axi, ahb) = (r(GCC + 0x77004), r(GCC + 0x77018), r(GCC + 0x77024));
    kprintln!("[ufs] gdsc {:08x} axi {:08x} ahb {:08x}", gdsc, axi, ahb);
    if gdsc >> 31 == 0 || ahb & 1 == 0 || axi & 1 == 0 || axi >> 31 != 0 {
        return Err("controller has no power or clock");
    }
    let (hcs, hce) = (r(HC + 0x30), r(HC + 0x34));
    kprintln!("[ufs] cap {:08x} ver {:08x} hcs {:08x} hce {:x}", r(HC), r(HC + 8), hcs, hce);
    if hce & 1 == 0 || hcs & 0xf != 0xf {
        return Err("controller is not running");
    }
    if r(HC + 0x60) != 0 && (r(HC + 0x58) != 0 || r(HC + 0x78) != 0) {
        return Err("old requests still pending");
    }
    smmu_bypass()?;
    w(HC + 0x24, 0); // polled
    w(HC + 0x60, 0);
    w(HC + 0x80, 0);
    w(HC + 0x20, r(HC + 0x20));
    let d = DMA.get();
    let list = d.list.as_ptr() as u64;
    dcache_clean(list as usize, 4096);
    w(HC + 0x50, list as u32);
    w(HC + 0x54, (list >> 32) as u32);
    w(HC + 0x60, 1);
    *UP.get() = true;
    // ABL puts the storage to sleep before it starts us
    for _ in 0..3 {
        if scsi(0xd0, &[0x1b, 0, 0, 0, 0x10, 0], 0).is_ok() {
            break;
        }
    }
    Ok(())
}

/// One SCSI command that only reads, up to one block of answer.
fn scsi(lun: u8, cdb: &[u8], len: usize) -> Result<&'static [u8], &'static str> {
    // TEST UNIT READY, INQUIRY, READ CAPACITY, READ(10), and "wake up" for the device itself
    let wake = lun == 0xd0 && cdb == [0x1b, 0, 0, 0, 0x10, 0];
    let (ul, first, blocks) = *OPEN.get();
    let out = cdb[0] == 0x2a;
    // one block inside the opened run of userdata, and nothing else is ever written
    let inside = out && len == BLOCK && lun == ul && cdb[7..9] == [0, 1] && {
        let lba = u32::from_be_bytes(cdb[2..6].try_into().unwrap()) as u64;
        lba >= first && lba < first + blocks
    };
    let sync = cdb[0] == 0x35 && blocks > 0 && lun == ul;
    if !(wake || inside || sync || matches!(cdb[0], 0x00 | 0x12 | 0x25 | 0x28)) || len > BLOCK || len & 3 != 0 {
        return Err("command not allowed");
    }
    init()?;
    let d = DMA.get();
    if r(HC + 0x58) & 1 != 0 {
        return Err("slot is stuck");
    }
    d.cmd.fill(0);
    let c = &mut d.cmd;
    c[0] = 0x01;
    c[1] = if out { 0x20 } else if len > 0 { 0x40 } else { 0 };
    c[2] = lun;
    c[12..16].copy_from_slice(&(len as u32).to_be_bytes());
    c[16..16 + cdb.len()].copy_from_slice(cdb);
    let (ucd, data) = (c.as_ptr() as u64, d.data.as_ptr() as u64);
    let mut put = |at: usize, v: u32| c[at..at + 4].copy_from_slice(&v.to_le_bytes());
    if len > 0 {
        put(1024, data as u32);
        put(1028, (data >> 32) as u32);
        put(1036, len as u32 - 1);
    }
    d.list[..8].copy_from_slice(&[
        1 << 28 | if out { 1 << 25 } else if len > 0 { 2 << 25 } else { 0 },
        0,
        0xf,
        0,
        ucd as u32,
        (ucd >> 32) as u32,
        (512 / 4) << 16 | 128 / 4,
        (1024 / 4) << 16 | (len > 0) as u32,
    ]);
    dcache_clean(ucd as usize, 4096);
    dcache_clean(d.list.as_ptr() as usize, 64);
    dcache_invalidate(data as usize, BLOCK);
    w(HC + 0x58, 1);
    let t = now_us();
    while r(HC + 0x58) & 1 != 0 {
        if now_us() - t > 3_000_000 {
            return Err("timeout");
        }
    }
    dcache_invalidate(d.list.as_ptr() as usize, 64);
    dcache_invalidate(ucd as usize, 4096);
    dcache_invalidate(data as usize, BLOCK);
    let ocs = unsafe { read_volatile(d.list.as_ptr().add(2)) } & 0xff;
    let (resp, status) = (d.cmd[512 + 6], d.cmd[512 + 7]);
    if ocs != 0 || resp != 0 {
        return Err("transfer failed");
    }
    if status != 0 {
        return Err("device says no");
    }
    Ok(&d.data[..len])
}

/// Read a command again if the first answer was only "I have been restarted".
fn retry(lun: u8, cdb: &[u8], len: usize) -> Result<&'static [u8], &'static str> {
    match scsi(lun, cdb, len) {
        Err("device says no") => scsi(lun, cdb, len),
        x => x,
    }
}

/// Number of blocks of a unit.
pub fn capacity(lun: u8) -> Result<u64, &'static str> {
    let a = retry(lun, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], 8)?;
    let size = u32::from_be_bytes(a[4..8].try_into().unwrap()) as usize;
    if size != BLOCK {
        return Err("unexpected block size");
    }
    Ok(u32::from_be_bytes(a[..4].try_into().unwrap()) as u64 + 1)
}

pub fn read(lun: u8, lba: u64, out: &mut [u8; BLOCK]) -> Result<(), &'static str> {
    let l = u32::try_from(lba).map_err(|_| "block out of range")?.to_be_bytes();
    out.copy_from_slice(retry(lun, &[0x28, 0, l[0], l[1], l[2], l[3], 0, 0, 1, 0], BLOCK)?);
    Ok(())
}

static BUF: Global<[u8; BLOCK]> = Global::new([0; BLOCK]);

/// Every partition of every unit: (unit, name, first block, blocks, GPT attributes).
pub fn partitions(f: &mut dyn FnMut(u8, &str, u64, u64, u64)) -> Result<(), &'static str> {
    init()?;
    let b = BUF.get();
    for lun in 0..6 {
        match capacity(lun).and_then(|n| read(lun, 1, b).map(|()| n)) {
            Ok(_) if &b[..8] == b"EFI PART" => {}
            Ok(n) => {
                kprintln!("[ufs] lun {}: {} blocks, no table", lun, n);
                continue;
            }
            Err(e) => {
                let d = DMA.get();
                kprintln!("[ufs] lun {}: {} (ocs {:x} resp {:x} status {:x} sense {:x}/{:02x}{:02x})", lun, e, d.list[2], d.cmd[518], d.cmd[519], d.cmd[512 + 36] & 15, d.cmd[512 + 46], d.cmd[512 + 47]);
                continue;
            }
        }
        let word = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        let (start, n, size) = (word(b, 72), (word(b, 80) as u32).min(256), word(b, 80) >> 32);
        if size != 128 {
            continue;
        }
        for i in 0..n {
            if i % 32 == 0 {
                read(lun, start + (i / 32) as u64, b)?;
            }
            let e = &b[(i % 32) as usize * 128..][..128];
            if e[..16] == [0; 16] {
                continue;
            }
            let mut name = [0u8; 36];
            let mut len = 0;
            for c in e[56..128].chunks(2).take_while(|c| c[0] != 0) {
                name[len] = c[0];
                len += 1;
            }
            let (first, last) = (word(e, 32), word(e, 40));
            f(lun, core::str::from_utf8(&name[..len]).unwrap_or("?"), first, last + 1 - first, word(e, 48));
        }
    }
    Ok(())
}

/// Shell: `disk`.
pub fn list() {
    let mut n = 0;
    let r = partitions(&mut |lun, name, first, len, attr| {
        n += 1;
        if matches!(name, "boot_a" | "boot_b") {
            // Qualcomm's A/B bits 48..55: priority, active, retries, successful, unbootable
            kprintln!("[ufs] {} active {} tries {} successful {} unbootable {}", name, attr >> 50 & 1, attr >> 51 & 7, attr >> 54 & 1, attr >> 55 & 1);
        }
        if matches!(name, "userdata" | "metadata" | "super" | "boot_a" | "init_boot_a") {
            kprintln!("[ufs] lun {} {:<12} at {} blocks {} ({} MiB)", lun, name, first, len, len / 256);
        }
    });
    match r {
        Ok(()) => kprintln!("[ufs] {} partitions, read only", n),
        Err(e) => kprintln!("!!! [ufs] {}", e),
    }
}

/// How much of userdata DotFS takes: 256 MiB.
const DOT_BLOCKS: u64 = 65_536;

/// A run of blocks that may be written.
pub struct Area {
    lun: u8,
    first: u64,
    pub len: u32,
}

/// Open the start of userdata. The only way to get something writable.
pub fn userdata() -> Result<Area, &'static str> {
    let mut found = None;
    partitions(&mut |lun, name, first, len, _| {
        if name == "userdata" {
            found = Some((lun, first, len));
        }
    })?;
    let (lun, first, len) = found.ok_or("no userdata partition")?;
    let len = len.min(DOT_BLOCKS);
    *OPEN.get() = (lun, first, len);
    Ok(Area { lun, first, len: len as u32 })
}

impl Area {
    fn cdb(&self, op: u8, n: u32) -> Result<[u8; 10], &'static str> {
        if n >= self.len {
            return Err("block outside the area");
        }
        let l = u32::try_from(self.first + n as u64).map_err(|_| "block out of range")?.to_be_bytes();
        Ok([op, 0, l[0], l[1], l[2], l[3], 0, 0, 1, 0])
    }
    pub fn read(&self, n: u32, out: &mut [u8; BLOCK]) -> Result<(), &'static str> {
        let c = self.cdb(0x28, n)?;
        out.copy_from_slice(retry(self.lun, &c, BLOCK)?);
        Ok(())
    }
    pub fn write(&self, n: u32, data: &[u8; BLOCK]) -> Result<(), &'static str> {
        let c = self.cdb(0x2a, n)?;
        init()?;
        DMA.get().data.copy_from_slice(data);
        scsi(self.lun, &c, BLOCK).map(|_| ())
    }
    /// SYNCHRONIZE CACHE: what was written is really stored.
    pub fn sync(&self) -> Result<(), &'static str> {
        scsi(self.lun, &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0).map(|_| ())
    }
}

/// Wait for a request in flight (before a new kernel takes over).
pub fn quiesce() {
    let t = now_us();
    while *UP.get() && r(HC + 0x58) & 1 != 0 && now_us() - t < 1_000_000 {}
}

/// Find a partition by name: (unit, first block, blocks).
pub fn find(want: &[u8]) -> Result<(u8, u64, u64), &'static str> {
    let mut found = None;
    partitions(&mut |lun, name, first, len, _| {
        if name.as_bytes() == want {
            found = Some((lun, first, len));
        }
    })?;
    found.ok_or("no such partition")
}
