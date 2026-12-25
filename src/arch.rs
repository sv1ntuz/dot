//! AArch64 EL1 basics: identity MMU, cache maintenance, timer, exceptions, PSCI.

use core::arch::{asm, global_asm};
use core::fmt;

use crate::board;
use crate::kprintln;
use crate::proto::{NJOBS, UBASE};
use crate::sync::Global;

// ---------------------------------------------------------------- registers

macro_rules! sysreg {
    ($name:literal) => {{
        let v: u64;
        unsafe { asm!(concat!("mrs {}, ", $name), out(reg) v, options(nomem, nostack)) };
        v
    }};
}

pub fn current_el() -> u64 {
    (sysreg!("CurrentEL") >> 2) & 3
}

// ---------------------------------------------------------------- timer

pub fn ticks() -> u64 {
    unsafe { asm!("isb", options(nostack)) };
    sysreg!("cntvct_el0")
}

pub fn freq() -> u64 {
    match sysreg!("cntfrq_el0") {
        0 => 19_200_000,
        f => f,
    }
}

pub fn now_us() -> u64 {
    (ticks() as u128 * 1_000_000 / freq() as u128) as u64
}

pub fn delay_us(us: u64) {
    let end = now_us() + us;
    while now_us() < end {
        core::hint::spin_loop();
    }
}

// ---------------------------------------------------------------- caches

const LINE: usize = 64;

/// Write CPU data back to memory before a DMA master reads it.
pub fn dcache_clean(addr: usize, len: usize) {
    let mut a = addr & !(LINE - 1);
    while a < addr + len {
        unsafe { asm!("dc cvac, {}", in(reg) a, options(nostack)) };
        a += LINE;
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

/// Drop cached copies before reading what a DMA master wrote.
pub fn dcache_invalidate(addr: usize, len: usize) {
    let mut a = addr & !(LINE - 1);
    while a < addr + len {
        unsafe { asm!("dc civac, {}", in(reg) a, options(nostack)) };
        a += LINE;
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

/// Write back and invalidate (before turning the MMU and caches off).
pub fn dcache_flush(addr: usize, len: usize) {
    dcache_invalidate(addr, len); // dc civac = clean + invalidate
}

/// Invalidate without writing back (only before the MMU/caches are on: stale dirty
/// lines left by ABL must not overwrite what we wrote with the cache off).
fn dcache_discard(addr: usize, len: usize) {
    let mut a = addr & !(LINE - 1);
    while a < addr + len {
        unsafe { asm!("dc ivac, {}", in(reg) a, options(nostack)) };
        a += LINE;
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

// ---------------------------------------------------------------- MMU

// MAIR indices
const ATTR_DEVICE: u64 = 0; // Device-nGnRE
const ATTR_NORMAL: u64 = 1; // Normal WB RW-alloc
const ATTR_NC: u64 = 2; // Normal non-cacheable (framebuffer)
const MAIR: u64 = 0x04 | (0xff << 8) | (0x44 << 16);

const VALID: u64 = 1;
const TABLE: u64 = 1 << 1;
const AF: u64 = 1 << 10;
const SH_INNER: u64 = 3 << 8;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;

const GIB: usize = 1 << 30;
const MIB2: usize = 1 << 21;

#[repr(C, align(4096))]
struct Table([u64; 512]);

const L2_POOL: usize = 10;
static L1: Global<Table> = Global::new(Table([0; 512]));
static L2: Global<[Table; L2_POOL]> = Global::new([const { Table([0; 512]) }; L2_POOL]);
static L2_USED: Global<usize> = Global::new(0);
static BOOT_SCTLR: Global<u64> = Global::new(0);

fn block_attrs(attr: u64) -> u64 {
    let base = VALID | AF | (attr << 2);
    match attr {
        ATTR_DEVICE => base | PXN | UXN,
        ATTR_NC => base | SH_INNER | PXN | UXN,
        _ => base | SH_INNER,
    }
}

/// Identity-map [pa, pa+len) with 2 MiB blocks (rounded outwards).
fn map_2m(pa: usize, len: usize, attr: u64) {
    let l1 = &mut L1.get().0;
    let mut a = pa & !(MIB2 - 1);
    while a < pa + len {
        let i1 = a / GIB;
        if l1[i1] & 3 != 3 {
            let used = L2_USED.get();
            assert!(*used < L2_POOL, "L2 pool exhausted");
            let t = &mut L2.get()[*used];
            *used += 1;
            l1[i1] = (t as *mut Table as u64) | VALID | TABLE;
        }
        let t = (l1[i1] & 0x0000_ffff_ffff_f000) as *mut u64;
        unsafe { *t.add((a % GIB) / MIB2) = a as u64 | block_attrs(attr) };
        a += MIB2;
    }
}

/// Normal RAM for the process pool (before the MMU is on).
pub fn map_ram(pa: usize, len: usize) {
    map_2m(pa, len, ATTR_NORMAL);
}

// ---------------------------------------------------------------- user address spaces

const NG: u64 = 1 << 11;
const EL0_RW: u64 = 1 << 6;
const EL0_RO: u64 = 3 << 6;
pub const U_CODE: u64 = VALID | AF | (ATTR_NORMAL << 2) | SH_INNER | NG | EL0_RO | PXN;
pub const U_READ: u64 = U_CODE | UXN;
pub const U_DATA: u64 = VALID | AF | (ATTR_NORMAL << 2) | SH_INNER | NG | EL0_RW | PXN | UXN;
pub const U_FB: u64 = VALID | AF | (ATTR_NC << 2) | SH_INNER | NG | EL0_RW | PXN | UXN;

static UL1: Global<[Table; NJOBS]> = Global::new([const { Table([0; 512]) }; NJOBS]);
static UL2: Global<[Table; NJOBS]> = Global::new([const { Table([0; 512]) }; NJOBS]);

/// Empty address space of a job: the kernel (EL1 only) plus one table of its own.
pub fn user_table(j: usize) {
    let l1 = &mut UL1.get()[j].0;
    l1.copy_from_slice(&L1.get().0);
    l1[UBASE / GIB] = UL2.get()[j].0.as_ptr() as u64 | VALID | TABLE;
    unsafe { asm!("dsb ish", options(nostack)) };
}

pub fn user_map(j: usize, va: usize, pa: usize, len: usize, attr: u64) {
    for o in (0..len).step_by(MIB2) {
        UL2.get()[j].0[(va + o - UBASE) / MIB2] = (pa + o) as u64 | attr;
    }
    unsafe { asm!("dsb ish", "isb", options(nostack)) };
}

pub fn user_flush(j: usize) {
    unsafe { asm!("dsb ish", "tlbi aside1, {}", "dsb ish", "isb", in(reg) (j as u64 + 1) << 48, options(nostack)) };
}

/// Switch to a job's address space, or the kernel's own.
pub fn set_space(j: Option<usize>) {
    let t = match j {
        Some(j) => UL1.get()[j].0.as_ptr() as u64 | (j as u64 + 1) << 48,
        None => L1.ptr() as u64,
    };
    // Vector registers belong to backboardd alone, so nobody has to save them: every
    // other process traps if it touches them, and the kernel is built without.
    let fp: u64 = if j == Some(crate::proto::BB) { 3 << 20 } else { 1 << 20 };
    unsafe { asm!("msr ttbr0_el1, {}", "msr cpacr_el1, {}", "isb", in(reg) t, in(reg) fp, options(nostack)) };
}

/// New code was written to [addr, addr + len).
pub fn sync_code(addr: usize, len: usize) {
    dcache_clean(addr, len);
    unsafe { asm!("ic iallu", "dsb ish", "isb", options(nostack)) };
}

/// 0-3 A520, 4-6 A720, 7 fastest A720
pub fn cpu_number() -> usize {
    (sysreg!("mpidr_el1") >> 8 & 0xff) as usize
}

/// Map: MMIO below 2 GiB as Device (1 GiB blocks), our image as Normal WB, the
/// framebuffer as Normal-NC. Nothing else: Gunyah/TZ-owned RAM must never be
/// reachable by speculation.
pub fn mmu_init(img_start: usize, img_end: usize) {
    *BOOT_SCTLR.get() = sysreg!("sctlr_el1");
    {
        let l1 = &mut L1.get().0;
        let mut a = 0;
        while a < board::MMIO_END {
            l1[a / GIB] = a as u64 | block_attrs(ATTR_DEVICE);
            a += GIB;
        }
    }
    map_2m(img_start, img_end - img_start, ATTR_NORMAL);
    map_2m(board::FB_BASE, crate::display::LEN, ATTR_NC);

    crate::proc::map_pool();

    // AOP's command database (regulator addresses): device memory, so never speculated into
    map_2m(crate::rpmh::CMD_DB, crate::rpmh::CMD_DB_LEN, ATTR_DEVICE);

    let cntkctl: u64 = 1 << 1 | 1; // user mode may read the counters
    unsafe { asm!("msr cntkctl_el1, {}", in(reg) cntkctl, options(nostack)) };

    // Tables and image were written with the D-cache off: drop any stale lines.
    dcache_discard(img_start, img_end - img_start);

    let tcr: u64 = 25            // T0SZ: 39-bit VA
        | (1 << 8) | (1 << 10)   // IRGN0/ORGN0 WBWA
        | (3 << 12)              // SH0 inner
        | (0 << 14)              // TG0 4K
        | (1 << 23)              // EPD1: no TTBR1 walks
        | (2 << 32); // IPS 40-bit
    let ttbr = L1.ptr() as u64;
    unsafe {
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "ic iallu",
            "dsb ish",
            "isb",
            "mrs {t}, sctlr_el1",
            "orr {t}, {t}, #(1 << 0)",   // M
            "orr {t}, {t}, #(1 << 2)",   // C
            "orr {t}, {t}, #(1 << 12)",  // I
            "bic {t}, {t}, #(1 << 1)",   // A: no alignment faults
            "bic {t}, {t}, #(1 << 19)",  // WXN
            "msr sctlr_el1, {t}",
            "isb",
            mair = in(reg) MAIR,
            tcr = in(reg) tcr,
            ttbr = in(reg) ttbr,
            t = out(reg) _,
            options(nostack)
        );
    }
}

// ---------------------------------------------------------------- info

pub struct CpuSummary;

pub fn cpu_summary() -> CpuSummary {
    CpuSummary
}

impl fmt::Display for CpuSummary {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "EL{} MIDR {:#x} MPIDR {:#x} SCTLR(boot) {:#x} CNTFRQ {}",
            current_el(),
            sysreg!("midr_el1"),
            sysreg!("mpidr_el1"),
            *BOOT_SCTLR.get(),
            freq()
        )
    }
}

// ---------------------------------------------------------------- PSCI

fn psci(fid: u64) -> i64 {
    let r: i64;
    unsafe {
        asm!("smc #0", inlateout("x0") fid as i64 => r, in("x1") 0u64, in("x2") 0u64,
             in("x3") 0u64, options(nostack))
    };
    r
}

// Copies the new kernel over the old one with the MMU off, then enters it like
// ABL does (x0 = DTB). Runs from a copy placed far above the copy destination.
//   x0 dtb, x1 dst, x2 src, x3 len (multiple of 8)
global_asm!(
    r#"
    .section .text
    .balign 8
    .global kexec_tramp, kexec_tramp_end
kexec_tramp:
    mov     x5, x1
1:  cbz     x3, 2f
    ldr     x4, [x2], #8
    str     x4, [x1], #8
    sub     x3, x3, #8
    b       1b
2:  dsb     sy
    ic      iallu
    dsb     sy
    isb
    mov     x1, xzr
    mov     x2, xzr
    mov     x3, xzr
    br      x5
kexec_tramp_end:
"#
);

unsafe extern "C" {
    static kexec_tramp: u8;
    static kexec_tramp_end: u8;
}

/// Hand the CPU to a new kernel image staged at `src` (len bytes).
/// Caller has stopped every DMA master. Never returns.
pub fn kexec(dtb: usize, dst: usize, src: usize, len: usize, tramp_at: usize) -> ! {
    unsafe {
        asm!("msr daifset, #0xf", options(nostack));
        let t0 = &kexec_tramp as *const u8;
        let tn = (&kexec_tramp_end as *const u8 as usize) - t0 as usize;
        core::ptr::copy_nonoverlapping(t0, tramp_at as *mut u8, tn);
        let (b, e) = crate::image_range();
        dcache_flush(b, e - b);
        asm!("ic iallu", "dsb sy", "isb", options(nostack));
        // MMU + caches off again, exactly as ABL had them
        let sctlr = *BOOT_SCTLR.get() & !((1 << 0) | (1 << 2) | (1 << 12));
        asm!(
            "msr sctlr_el1, {s}",
            "isb",
            "tlbi vmalle1",
            "dsb sy",
            "isb",
            "br {t}",
            s = in(reg) sctlr,
            t = in(reg) tramp_at,
            in("x0") dtb,
            in("x1") dst,
            in("x2") src,
            in("x3") (len + 7) & !7,
            options(noreturn)
        );
    }
}

pub fn system_reset() -> ! {
    psci(0x8400_0009);
    // PSCI returned: no dead_loop() here, the watchdog would call us again
    kprintln!("!!! PSCI SYSTEM_RESET returned");
    loop {
        unsafe { asm!("wfe") };
    }
}

pub fn system_off() -> ! {
    psci(0x8400_0008);
    dead_loop()
}

pub fn psci_version() -> i64 {
    psci(0x8400_0000)
}

// Second CPU: says it is there, waits for permission, then becomes the only one.
//   x0 = _head
global_asm!(
    r#"
    .section .text
    .global cpu_entry
cpu_entry:
    msr     daifset, #0xf
    mov     x20, x0
    adrp    x1, CPU_FLAG
    add     x1, x1, :lo12:CPU_FLAG
    mov     x2, #1
    str     x2, [x1]
    dsb     sy
1:  ldr     x3, [x1, #8]
    cbz     x3, 1b
    cmp     x3, #1
    b.ne    2f
    adrp    x4, __stack_top
    add     x4, x4, :lo12:__stack_top
    mov     sp, x4
    ldr     x0, [x1, #16]
    mov     x1, x20
    bl      kmain
2:  movz    x0, #2
    movk    x0, #0x8400, lsl #16
    smc     #0
3:  wfe
    b       3b
"#
);

/// [arrived, permission (1 go, 2 give up), dtb]
#[unsafe(no_mangle)]
static mut CPU_FLAG: [u64; 3] = [0; 3];

unsafe extern "C" {
    fn cpu_entry();
}

/// Move the whole kernel to a fast core (MMU still off, nothing started yet).
/// Returns only if that did not work.
pub fn move_to_fast_cpu(dtb: usize, base: usize) {
    if cpu_number() >= 4 || current_el() != 1 {
        return;
    }
    let f = &raw mut CPU_FLAG as *mut u64;
    unsafe {
        f.add(2).write_volatile(dtb as u64);
        let r: i64;
        asm!("dsb sy", "smc #0", inlateout("x0") 0xC400_0003u64 as i64 => r, in("x1") 0x700u64,
             in("x2") cpu_entry as *const () as u64, in("x3") base as u64, options(nostack));
        if r != 0 {
            return;
        }
        let t = now_us();
        while f.read_volatile() == 0 {
            if now_us() - t > 200_000 {
                f.add(1).write_volatile(2);
                return;
            }
        }
        // from here on this CPU must not touch the stack
        asm!(
            "str {one}, [{f}, #8]",
            "dsb sy",
            "sev",
            "movz x0, #2",
            "movk x0, #0x8400, lsl #16",
            "smc #0",
            "2: wfe",
            "b 2b",
            one = in(reg) 1u64,
            f = in(reg) f,
            options(noreturn)
        );
    }
}

// ---------------------------------------------------------------- exceptions

global_asm!(
    r#"
    .macro VEC kind
    .balign 0x80
    sub     sp, sp, #256
    stp     x0, x1, [sp, #0]
    mov     x0, #\kind
    b       exc_common
    .endm

    .section .text
    .balign 0x800
    .global exc_vectors
exc_vectors:
    VEC 0
    VEC 1
    VEC 2
    VEC 3
    .balign 0x80
    b       trap_sync           // 4: Sync, current EL, SP_EL1 (svc = scheduler call)
    .balign 0x80
    b       trap_irq            // 5: IRQ, current EL, SP_EL1
    VEC 6
    VEC 7
    .balign 0x80
    b       trap_user_sync      // 8: Sync from EL0 (system calls, faults)
    .balign 0x80
    b       trap_user_irq       // 9: IRQ from EL0
    VEC 10
    VEC 11
    VEC 12
    VEC 13
    VEC 14
    VEC 15

// Full context frame (272 bytes): x0..x30, elr, spsr. sched::trap returns the
// stack pointer of the frame to resume, which may belong to another thread.
    .macro SAVE kind
    sub     sp, sp, #272
    stp     x0, x1, [sp, #0]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    mrs     x0, elr_el1
    mrs     x1, spsr_el1
    stp     x30, x0, [sp, #240]
    mrs     x0, sp_el0
    stp     x1, x0, [sp, #256]
    mov     x0, sp
    mov     x1, #\kind
    bl      sched_trap
    mov     sp, x0
    ldp     x1, x0, [sp, #256]
    msr     sp_el0, x0
    ldp     x30, x0, [sp, #240]
    msr     elr_el1, x0
    msr     spsr_el1, x1
    ldp     x0, x1, [sp, #0]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x19, [sp, #144]
    ldp     x20, x21, [sp, #160]
    ldp     x22, x23, [sp, #176]
    ldp     x24, x25, [sp, #192]
    ldp     x26, x27, [sp, #208]
    ldp     x28, x29, [sp, #224]
    add     sp, sp, #272
    eret
    .endm

trap_sync:
    SAVE 4
trap_irq:
    SAVE 5
trap_user_sync:
    SAVE 8
trap_user_irq:
    SAVE 9

exc_common:
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]
    mov     x1, sp
    mrs     x2, esr_el1
    mrs     x3, elr_el1
    mrs     x4, far_el1
    mrs     x5, spsr_el1
    bl      exc_handler
6:  wfe
    b       6b
"#
);

unsafe extern "C" {
    static exc_vectors: u8;
}

pub fn exceptions_init() {
    unsafe {
        let v = &exc_vectors as *const u8 as u64;
        asm!("msr vbar_el1, {}", "isb", in(reg) v, options(nostack));
    }
}

static IN_EXC: Global<u32> = Global::new(0);

const KINDS: [&str; 4] = ["Sync", "IRQ", "FIQ", "SError"];
const ORIGINS: [&str; 4] = ["EL1t", "EL1h", "EL0/64", "EL0/32"];

/// Fatal exception report for a saved 272-byte frame (used by sched::trap).
pub fn fatal(kind: u64, frame: *const u64) -> ! {
    let esr = sysreg!("esr_el1");
    let far = sysreg!("far_el1");
    let (elr, spsr) = unsafe { (*frame.add(31), *frame.add(32)) };
    exc_handler(kind, frame, esr, elr, far, spsr)
}

/// Run `f` with IRQs masked (no preemption): the big kernel lock.
#[inline]
pub fn critical<R>(f: impl FnOnce() -> R) -> R {
    let daif: u64;
    unsafe { asm!("mrs {}, daif", "msr daifset, #2", out(reg) daif, options(nostack)) };
    let r = f();
    unsafe { asm!("msr daif, {}", in(reg) daif, options(nostack)) };
    r
}

pub fn irq_enable() {
    unsafe { asm!("msr daifclr, #2", options(nostack)) };
}

pub fn wfi() {
    unsafe { asm!("wfi", options(nostack)) };
}

#[unsafe(no_mangle)]
extern "C" fn exc_handler(kind: u64, regs: *const u64, esr: u64, elr: u64, far: u64, spsr: u64) -> ! {
    let depth = IN_EXC.get();
    *depth += 1;
    crate::fb::hide(false); // show the crash on the panel
    if *depth > 2 {
        loop {
            unsafe { asm!("wfe") };
        }
    }
    kprintln!(
        "\n!!! EXCEPTION {} from {} (nested {})",
        KINDS[(kind & 3) as usize],
        ORIGINS[(kind >> 2) as usize & 3],
        *depth - 1
    );
    kprintln!(
        "ESR {:#010x} (EC {:#04x} ISS {:#x})  ELR {:#x}  FAR {:#x}  SPSR {:#x}",
        esr,
        esr >> 26,
        esr & 0x1ff_ffff,
        elr,
        far,
        spsr
    );
    let (base, _) = crate::image_range();
    if elr >= base as u64 {
        kprintln!("ELR - base = {:#x} (look up with tools/addr2sym.sh)", elr - base as u64);
    }
    let r = unsafe { core::slice::from_raw_parts(regs, 31) };
    for (i, pair) in r.chunks(4).enumerate() {
        let mut line = crate::log::LineBuf::new();
        for (j, v) in pair.iter().enumerate() {
            let _ = core::fmt::write(&mut line, format_args!("x{:<2} {:016x}  ", i * 4 + j, v));
        }
        kprintln!("{}", line.as_str());
    }
    dead_loop()
}

/// Keep the USB console and shell alive so a crash report still reaches the PC.
pub fn dead_loop() -> ! {
    unsafe { asm!("msr daifset, #2", options(nostack)) };
    kprintln!("[halt] console still up: `reboot` / `off`");
    crate::watchdog::crashed();
    loop {
        crate::usb::poll();
        crate::shell::poll();
        crate::fb::flush();
        crate::watchdog::check();
    }
}
