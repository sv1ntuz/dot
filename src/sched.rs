//! Threads and a preemptive round-robin scheduler (one CPU).
//!
//! Every thread runs at EL1 on its own 64 KiB stack. The 1 kHz timer interrupt
//! and `svc` calls (yield, sleep) enter `sched_trap` with the full register
//! frame on the current stack; switching threads = returning another thread's
//! saved stack pointer. Thread 0 is the boot context and becomes the idle loop
//! (`wfi`: the CPU sleeps whenever nothing is runnable).
//!
//! Kernel subsystems are still single-threaded code: threads call them inside
//! `arch::critical` (IRQs masked), so preemption only happens between calls.

use core::arch::asm;

use crate::sync::Global;
use crate::{arch, gic, kprintln};

pub const MAX: usize = 40;
const STACK: usize = 64 * 1024;
const FRAME: usize = 272;
pub const HZ: u64 = 1000;
const SLICE: u32 = 2; // ticks: the touch thread must not wait behind a long redraw

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Free,
    Ready,
    Sleeping(u64), // until tick
    Dead,
}

#[derive(Clone, Copy)]
struct Thread {
    name: &'static str,
    state: State,
    sp: usize,
    /// counter ticks spent running (total, and in the last finished 1 s window)
    run: u64,
    run_mark: u64,
    load: u32, // per mille of the last window
    prio: u8,
    job: Option<usize>, // user process
    switches: u64,
}

const EMPTY: Thread = Thread { name: "", state: State::Free, sp: 0, run: 0, run_mark: 0, load: 0, prio: 3, job: None, switches: 0 };

struct Sched {
    t: [Thread; MAX],
    cur: usize,
    ticks: u64,
    slice: u32,
    started_at: u64, // counter value when `cur` got the CPU
    switches: u64,
    irqs: u64,
    window_at: u64,
    on: bool,
}

static S: Global<Sched> = Global::new(Sched {
    t: [EMPTY; MAX],
    cur: 0,
    ticks: 0,
    slice: SLICE,
    started_at: 0,
    switches: 0,
    irqs: 0,
    window_at: 0,
    on: false,
});

#[repr(C, align(16))]
struct Stacks([[u8; STACK]; MAX]);
static STACKS: Global<Stacks> = Global::new(Stacks([[0; STACK]; MAX]));

/// Make the running boot context thread 0 ("idle") and start the tick.
pub fn init() -> bool {
    let s = S.get();
    s.t[0] = Thread { name: "idle", state: State::Ready, ..EMPTY };
    s.cur = 0;
    s.started_at = arch::ticks();
    s.window_at = s.started_at;
    if !gic::init(HZ) {
        return false;
    }
    s.on = true;
    true
}

pub fn running() -> bool {
    S.get().on
}

/// Start `entry` as a new thread. Safe to call from any thread.
pub fn spawn(name: &'static str, entry: fn() -> !) -> Option<usize> {
    arch::critical(|| {
        let s = S.get();
        let i = (1..MAX).find(|&i| matches!(s.t[i].state, State::Free | State::Dead))?;
        let top = (STACKS.get().0[i].as_mut_ptr() as usize) + STACK;
        let sp = top - FRAME;
        let f = sp as *mut u64;
        unsafe {
            for k in 0..FRAME / 8 {
                f.add(k).write(0);
            }
            f.add(30).write(thread_exit as *const () as u64); // x30: if entry ever returned
            f.add(31).write(entry as *const () as u64); // elr
            f.add(32).write(0x5); // spsr: EL1h, interrupts enabled
        }
        s.t[i] = Thread { name, state: State::Ready, sp, ..EMPTY };
        Some(i)
    })
}

/// A user process: starts at `entry` in EL0 with its own stack and address space.
pub fn spawn_user(name: &'static str, job: usize, prio: u8, entry: u64, usp: u64, args: [u64; 2]) -> Option<usize> {
    let i = spawn(name, thread_exit_)?;
    arch::critical(|| {
        let t = &mut S.get().t[i];
        t.prio = prio;
        t.job = Some(job);
        let f = t.sp as *mut u64;
        unsafe {
            f.write(args[0]);
            f.add(1).write(args[1]);
            f.add(30).write(0);
            f.add(31).write(entry);
            f.add(32).write(0); // EL0t, interrupts enabled
            f.add(33).write(usp);
        }
    });
    Some(i)
}

fn thread_exit_() -> ! {
    exit()
}

/// Forget a thread. If it is the running one, the caller must switch away next.
pub fn free(i: usize) {
    S.get().t[i].state = State::Free;
}

/// The running thread sleeps until `wake` or `ms` from now; the caller switches away.
pub fn block(ms: u64) {
    let s = S.get();
    s.t[s.cur].state = State::Sleeping(s.ticks.saturating_add(ms.max(1)));
}

pub fn set_prio(i: usize, p: u8) {
    S.get().t[i].prio = p;
}

pub fn wake(i: usize) {
    let t = &mut S.get().t[i];
    if let State::Sleeping(_) = t.state {
        t.state = State::Ready;
    }
}

/// Everything but the idle loop, per mille of the last second.
pub fn busy() -> u32 {
    1000 - S.get().t[0].load.min(1000)
}

extern "C" fn thread_exit() -> ! {
    exit()
}

/// End the calling thread.
pub fn exit() -> ! {
    arch::critical(|| S.get().t[S.get().cur].state = State::Dead);
    loop {
        yield_now();
    }
}

pub fn yield_now() {
    unsafe { asm!("svc #0", options(nostack)) };
}

/// Sleep at least `ms` milliseconds (other threads run, or the CPU idles).
pub fn sleep_ms(ms: u64) {
    if !S.get().on {
        arch::delay_us(ms * 1000);
        return;
    }
    unsafe { asm!("svc #1", inout("x0") ms => _, options(nostack)) };
}

fn account(s: &mut Sched, now: u64) {
    let c = s.cur;
    s.t[c].run += now - s.started_at;
    s.started_at = now;
}

fn pick(s: &mut Sched) -> usize {
    let mut best = 0;
    for k in 1..=MAX {
        let i = (s.cur + k) % MAX;
        if i != 0 && s.t[i].state == State::Ready && (best == 0 || s.t[i].prio > s.t[best].prio) {
            best = i;
        }
    }
    best
}

#[unsafe(no_mangle)]
extern "C" fn sched_trap(sp: usize, kind: u64) -> usize {
    let s = S.get();
    let mut switch = false;
    let from_user = kind >= 8;
    if kind == 5 || kind == 9 {
        // IRQ
        loop {
            let id = gic::ack();
            if id >= 1020 {
                break;
            }
            s.irqs += 1;
            if id == gic::TIMER_IRQ {
                s.ticks += gic::timer_rearm();
                let prio = s.t[s.cur].prio;
                for t in s.t.iter_mut() {
                    if let State::Sleeping(until) = t.state {
                        if until <= s.ticks {
                            t.state = State::Ready;
                            if t.prio > prio {
                                switch = true;
                            }
                        }
                    }
                }
                s.slice = s.slice.saturating_sub(1);
                if s.slice == 0 || s.cur == 0 {
                    switch = true;
                }
            }
            gic::eoi(id);
        }
    } else {
        let esr: u64;
        unsafe { asm!("mrs {}, esr_el1", out(reg) esr, options(nostack)) };
        let f = sp as *mut u64;
        if from_user {
            let j = s.t[s.cur].job.unwrap_or(0);
            if esr >> 26 == 0x15 {
                let a = unsafe { [*f, *f.add(1), *f.add(2)] };
                let (r, sw) = crate::proc::syscall(j, unsafe { *f.add(8) }, a);
                unsafe { f.write(r) };
                if !sw {
                    return sp;
                }
            } else {
                let (elr, far): (u64, u64);
                unsafe { asm!("mrs {}, elr_el1", "mrs {}, far_el1", out(reg) elr, out(reg) far, options(nostack)) };
                crate::proc::fault(j, esr, elr, far);
            }
            return resume(s, sp);
        }
        if esr >> 26 != 0x15 {
            arch::fatal(kind, sp as *const u64);
        }
        let x0 = unsafe { *f };
        match esr & 0xffff {
            1 => {
                let c = s.cur;
                s.t[c].state = State::Sleeping(s.ticks + x0.max(1));
            }
            _ => {}
        }
        switch = true;
    }
    if !switch {
        return sp;
    }
    resume(s, sp)
}

/// Put the running thread away and continue with the next one.
fn resume(s: &mut Sched, sp: usize) -> usize {
    let now = arch::ticks();
    account(s, now);
    // 1 s load window
    if now - s.window_at >= arch::freq() {
        let span = (now - s.window_at).max(1);
        for t in s.t.iter_mut() {
            t.load = ((t.run - t.run_mark) * 1000 / span) as u32;
            t.run_mark = t.run;
        }
        s.window_at = now;
    }
    let c = s.cur;
    s.t[c].sp = sp;
    let n = pick(s);
    if n != c {
        s.switches += 1;
        s.t[n].switches += 1;
    }
    if s.t[n].job != s.t[c].job || s.t[n].job.is_some() {
        arch::set_space(s.t[n].job);
    }
    s.cur = n;
    s.slice = SLICE;
    s.t[n].sp
}

// ------------------------------------------------------------ introspection

pub fn state_name(st: State) -> &'static str {
    match st {
        State::Free => "-",
        State::Ready => "готов",
        State::Sleeping(_) => "спит",
        State::Dead => "завершён",
    }
}

/// (name, state, load per mille, total run ms) for each live thread.
pub fn each(f: &mut dyn FnMut(&str, &str, u32, u64)) {
    let snap = arch::critical(|| S.get().t);
    let cur = S.get().cur;
    let freq = arch::freq();
    for (i, t) in snap.iter().enumerate() {
        if t.state == State::Free {
            continue;
        }
        let st = if i == cur { "работает" } else { state_name(t.state) };
        f(t.name, st, t.load, t.run * 1000 / freq);
    }
}

/// (ticks, context switches, interrupts)
pub fn stats() -> (u64, u64, u64) {
    let s = S.get();
    (s.ticks, s.switches, s.irqs)
}

pub fn ps() {
    let (ticks, sw, irqs) = stats();
    kprintln!("ticks {}  switches {}  irqs {}", ticks, sw, irqs);
    each(&mut |n, st, load, ms| {
        kprintln!("  {:<8} {:<9} {:>3}.{}%  {} ms", n, st, load / 10, load % 10, ms);
    });
}

/// The screen is off: threads that look for work look less often.
pub static ASLEEP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn nap(awake: u64, asleep: u64) {
    sleep_ms(if ASLEEP.load(core::sync::atomic::Ordering::Relaxed) { asleep } else { awake });
}
