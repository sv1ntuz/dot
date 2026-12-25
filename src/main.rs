//! Dot: a minimal bare-metal OS for the Nothing Phone (3a), booted from RAM with
//! `fastboot boot`. ABL enters `_head` at EL1 (under Gunyah), MMU off, x0 = its DTB.
//!
//! One fast core. Kernel threads: USB console, shell, buttons, touch. Everything the
//! user sees runs as EL0 processes (src/proc.rs, user/).

#![no_std]
#![no_main]

mod arch;
mod board;
mod cpu;
mod display;
mod dotfs;
mod dtb;
mod fb;
mod fs;
mod gic;
mod haptic;
mod kexec;
mod keys;
mod log;
mod mode;
mod package;
mod battery;
mod proc;
mod proto;
mod rpmh;
mod rtc;
mod sched;
mod screen;
mod shell;
mod spmi;
mod storage;
mod sync;
mod touch;
mod ufs;
mod usb;
mod watchdog;

use core::arch::global_asm;

global_asm!(
    r#"
    .section .text.head, "ax"
    .global _head
_head:
    b       _start              // code0
    .long   0                   // code1
    .quad   0                   // text_offset
    .quad   0                   // image_size, patched by tools/build.sh
    .quad   0xa                 // flags: LE, 4K pages, place anywhere
    .quad   0, 0, 0
    .ascii  "ARM\x64"
    .long   0

_start:
    msr     daifset, #0xf
    mov     x19, x0             // ABL's DTB
    adr     x20, _head          // load base

    adrp    x1, __stack_top
    add     x1, x1, :lo12:__stack_top
    mov     sp, x1

    // apply R_AARCH64_RELATIVE (1027): *(base + off) = base + addend
    adrp    x2, __rela_start
    add     x2, x2, :lo12:__rela_start
    adrp    x3, __rela_end
    add     x3, x3, :lo12:__rela_end
1:  cmp     x2, x3
    b.hs    2f
    ldp     x4, x5, [x2], #16
    ldr     x6, [x2], #8
    cmp     w5, #1027
    b.ne    1b
    add     x6, x6, x20
    str     x6, [x20, x4]
    b       1b

    // zero .bss
2:  adrp    x2, __bss_start
    add     x2, x2, :lo12:__bss_start
    adrp    x3, __bss_end
    add     x3, x3, :lo12:__bss_end
3:  cmp     x2, x3
    b.hs    4f
    stp     xzr, xzr, [x2], #16
    b       3b

4:  mov     x0, x19
    mov     x1, x20
    bl      kmain
5:  wfe
    b       5b
"#
);

unsafe extern "C" {
    static _head: u8;
    static _end: u8;
}

pub fn image_range() -> (usize, usize) {
    unsafe { (&_head as *const u8 as usize, &_end as *const u8 as usize) }
}

#[unsafe(no_mangle)]
extern "C" fn kmain(dtb: usize, base: usize) -> ! {
    arch::move_to_fast_cpu(dtb, base); // comes back only if there is none
    watchdog::start();
    dtb::copy_early(dtb); // MMU still off: the DTB is reachable only now
    let (start, end) = image_range();
    arch::mmu_init(start, end);
    arch::exceptions_init();
    fb::init();
    log::boot_banner();
    kprintln!("[boot] base {:#x} size {:#x} dtb {:#x}", base, end - start, dtb);
    kprintln!("[boot] {}", arch::cpu_summary());
    dtb::init(dtb);
    if let Some(m) = dtb::model() {
        kprintln!("[boot] model: {}", m);
    }
    usb::init();
    keys::init();
    shell::init();
    let kept = fs::init();
    kprintln!("[fs] {}", if kept { "files kept" } else { "empty" });
    storage::boot(kept);
    screen::init();
    // a newer system installed from the PC takes over, unless a volume key is held
    if keys::held().is_none() {
        storage::apply();
    }

    if sched::init() {
        sched::spawn("usb", usb_thread);
        sched::spawn("input", input_thread);
        sched::spawn("shell", shell_thread);
        sched::spawn("touch", touch::thread);
        sched::spawn("haptic", haptic::thread);
        sched::spawn("storage", storage::thread);
        match keys::held() {
            Some(true) => mode::enter(mode::Mode::Recovery),
            Some(false) => mode::enter(mode::Mode::Diagnostics),
            None => {
                mode::started();
                proc::init();
            }
        }
        kprintln!("[sched] threads up, idle = wfi");
        arch::irq_enable();
        loop {
            arch::wfi();
        }
    }

    kprintln!("!!! [sched] no interrupts: single polling loop");
    loop {
        usb::poll();
        shell::poll();
        fb::flush();
        watchdog::check();
    }
}

fn usb_thread() -> ! {
    loop {
        arch::critical(usb::poll);
        sched::nap(1, if usb::idle() { 20 } else { 3 });
    }
}

/// Buttons, scripted touches, CPU clock.
fn input_thread() -> ! {
    let mut n = 0u32;
    loop {
        screen::poll();
        arch::critical(|| {
            watchdog::check();
            proc::poll();
            // well after the USB log is up, so the PC sees what happened if this fails
            if n == 200 {
                cpu::init();
            } else if n > 200 {
                cpu::govern(sched::busy());
            }
        });
        n = n.saturating_add(1);
        mode::poll();
        sched::nap(10, 30);
    }
}

fn shell_thread() -> ! {
    loop {
        arch::critical(|| {
            shell::poll();
            fb::flush();
        });
        sched::nap(5, if usb::idle() { 200 } else { 20 });
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    fb::hide(false);
    kprintln!("\n!!! PANIC: {}", info);
    arch::dead_loop()
}
