//! Line shell on the USB console. Read-only by design: nothing here writes to
//! hardware except `reboot`/`off` (PSCI).

use crate::sync::Global;
use crate::{arch, dtb, fb, kprint, kprintln, screen, usb};
use crate::proto::{self, Key};

const PROMPT: &str = "dot> ";

struct Shell {
    line: [u8; 256],
    len: usize,
    last_status: u64,
}

static SH: Global<Shell> = Global::new(Shell { line: [0; 256], len: 0, last_status: 0 });

pub fn init() {
    kprintln!("type `help` (screen mirrors the console)");
    kprint!("{}", PROMPT);
}

pub fn poll() {
    status_bar();
    while let Some(b) = usb::read_byte() {
        let sh = SH.get();
        match b {
            b'\r' | b'\n' => {
                if b == b'\n' && sh.len == 0 {
                    continue; // CRLF from terminals
                }
                kprintln!();
                let mut buf = [0u8; 256];
                let n = sh.len;
                buf[..n].copy_from_slice(&sh.line[..n]);
                sh.len = 0;
                if let Ok(s) = core::str::from_utf8(&buf[..n]) {
                    run(s.trim());
                }
                kprint!("{}", PROMPT);
            }
            0x08 | 0x7f => {
                if sh.len > 0 {
                    sh.len -= 1;
                    kprint!("\x08 \x08");
                }
            }
            0x03 => {
                sh.len = 0;
                kprint!("^C\n{}", PROMPT);
            }
            0x20..=0x7e if sh.len < sh.line.len() => {
                sh.line[sh.len] = b;
                sh.len += 1;
                kprint!("{}", b as char);
            }
            _ => {}
        }
    }
}

fn status_bar() {
    let sh = SH.get();
    let now = arch::now_us();
    if now - sh.last_status < 500_000 {
        return;
    }
    sh.last_status = now;
    let mut l = crate::log::LineBuf::new();
    let s = now / 1_000_000;
    let _ = core::fmt::write(
        &mut l,
        format_args!(" dot  |  {}  |  up {}:{:02}", usb::state(), s / 60, s % 60),
    );
    fb::status(l.as_str());
}

fn parse_num(s: &str) -> Option<usize> {
    match s.strip_prefix("0x") {
        Some(h) => usize::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn run(line: &str) {
    let mut args = line.split_whitespace();
    let Some(cmd) = args.next() else { return };
    match cmd {
        "help" => {
            kprintln!("help              this text");
            kprintln!("info              CPU, image, DTB");
            kprintln!("usb               USB controller state");
            kprintln!("peek ADDR [LEN]   hex dump memory/MMIO (32-bit reads; may fault)");
            kprintln!("dt PATH PROP      DTB property, e.g. `dt / model`");
            kprintln!("clear             clear the screen");
            kprintln!("crash             test the exception handler");
            kprintln!("key up|down|ok|back   press a phone button");
            kprintln!("tap X Y | swipe X0 Y0 X1 Y1 [MS]   touch the screen");
            kprintln!("touch             touch controller and drawing statistics");
            kprintln!("ui on|off         phone UI / text console on the panel");
            kprintln!("shot              dump the screen (tools/shot.py makes a PNG)");
            kprintln!("time UNIX [TZMIN] set the clock (tools/consoled.py does it on connect)");
            kprintln!("ps                threads, CPU load, ticks");
            kprintln!("disk              partitions and Dot's file system; `disk format yes`, `disk erase yes`");
            kprintln!("recovery | diag   kernel menu without (or instead of) the phone UI");
            kprintln!("spin [MS]         start a CPU-hog thread (preemption test)");
            kprintln!("load LEN CRC      receive + start a new kernel (tools/reload.sh)");
            kprintln!("update LEN CRC    receive new user processes, kernel keeps running (tools/live.sh)");
            kprintln!("install LEN CRC   a new kernel that stays after power off (tools/update.sh)");
            kprintln!("open N | home     start app N (0-11), go home");
            kprintln!("fault N           make app N crash (isolation test); s = springboard, b = backboardd");
            kprintln!("reboot | off      PSCI system reset / power off");
        }
        "info" => {
            let (b, e) = crate::image_range();
            kprintln!("{}", arch::cpu_summary());
            kprintln!("image {:#x}..{:#x}  uptime {} ms  PSCI {:#x}", b, e, arch::now_us() / 1000, arch::psci_version());
            kprintln!("dtb {} bytes, model {:?}", dtb::size(), dtb::model());
            kprintln!("screen {}x{} chars", fb::COLS, fb::ROWS);
        }
        "usb" => match args.next() {
            Some("restart") => usb::restart(),
            _ => usb::dump(),
        },
        "peek" => {
            let Some(a) = args.next().and_then(parse_num) else {
                kprintln!("usage: peek ADDR [LEN]");
                return;
            };
            let len = args.next().and_then(parse_num).unwrap_or(64).min(4096);
            peek(a & !3, len);
        }
        "dt" => {
            let (Some(path), Some(prop)) = (args.next(), args.next()) else {
                kprintln!("usage: dt PATH PROP");
                return;
            };
            match dtb::prop(path, prop) {
                None => kprintln!("not found"),
                Some(v) => {
                    if let Some(s) = dtb::prop_str(path, prop).filter(|s| !s.is_empty() && s.is_ascii()) {
                        kprintln!("\"{}\"", s);
                    } else {
                        for c in v.chunks(4) {
                            kprint!("{:02x?} ", c);
                        }
                        kprintln!();
                    }
                }
            }
        }
        "clear" => fb::clear(),
        "island" => {
            let mut n = || args.next().and_then(parse_num).unwrap_or(0) as i32;
            let m = crate::proto::msg(crate::proto::M_ISLAND, &[n(), n()]);
            crate::proc::post(crate::proto::BB, &m);
        }
        // every register of a PMIC peripheral, read only
        "pmic" => {
            let (Some(sid), Some(p)) = (args.next().and_then(parse_num), args.next().and_then(parse_num)) else {
                kprintln!("usage: pmic SID PERIPHERAL (0x00..0xff)");
                return;
            };
            let Some(apid) = crate::spmi::find_apid(sid as u8, p as u8) else { return kprintln!("no {:x}:{:02x}", sid, p) };
            for a in (0..256).step_by(16) {
                kprint!("PM {:x}:{:02x}{:02x}", sid, p, a);
                for b in 0..16 {
                    match crate::spmi::read8(apid, (a + b) as u8) {
                        Some(v) => kprint!(" {:02x}", v),
                        None => kprint!(" --"),
                    }
                }
                kprintln!();
            }
        }
        "key" => {
            let k = match args.next() {
                Some("up") => Key::Up,
                Some("down") => Key::Down,
                Some("ok") => Key::Ok,
                Some("back") => Key::Back,
                Some("home") => Key::Ok,
                _ => {
                    kprintln!("usage: key up|down|ok|back");
                    return;
                }
            };
            crate::keys::inject(k);
        }
        "tap" | "swipe" => {
            let mut v = [0i32; 5];
            let mut n = 0;
            for a in args.by_ref().take(5) {
                match a.parse() {
                    Ok(x) => v[n] = x,
                    Err(_) => break,
                }
                n += 1;
            }
            match (cmd, n) {
                ("tap", 2) => screen::gesture([v[0], v[1], v[0], v[1], 60]),
                ("swipe", 4) => screen::gesture([v[0], v[1], v[2], v[3], 200]),
                ("swipe", 5) => screen::gesture(v),
                _ => kprintln!("usage: tap X Y | swipe X0 Y0 X1 Y1 [MS]"),
            }
        }
        "touch" => {
            let s = crate::touch::stats();
            kprintln!(
                "touch {} chip {:04x} fw {:02x}: reads {} with fingers {} irq-low {} late {} crc {} status {} read {} us",
                if s.ok { "ok" } else { "OFF" }, s.chip, s.fw, s.reads, s.active, s.irq_low, s.missed, s.crc_err, s.status_err, s.read_us
            );
        }
        "ui" => match args.next() {
            Some("off") => screen::set(false),
            _ => screen::set(true),
        },
        "buzz" => {
            crate::haptic::play(args.next().and_then(|a| a.parse().ok()).unwrap_or(1));
            crate::haptic::status();
        }
        "shot" => screen::shot(),
        "ps" => crate::sched::ps(),
        "disk" => crate::storage::ask(match args.next() {
            Some("format") if args.next() == Some("yes") => crate::storage::FORMAT,
            Some("erase") if args.next() == Some("yes") => crate::storage::ERASE,
            Some("check") => crate::storage::CHECK,
            Some("log") => crate::storage::LOGS,
            Some("dump") => return crate::storage::dump_of(args.next().unwrap_or("")),
            _ => crate::storage::LIST,
        }),
        "recovery" => crate::mode::enter(crate::mode::Mode::Recovery),
        "diag" => crate::mode::enter(crate::mode::Mode::Diagnostics),
        "open" => {
            let n = args.next().and_then(|a| a.parse::<i32>().ok()).unwrap_or(0);
            crate::proc::post(proto::BB, &proto::msg(proto::M_OPEN, &[n]));
        }
        "home" => {
            crate::proc::post(proto::BB, &proto::msg(proto::M_HOME, &[]));
        }
        "fault" => {
            let j = match args.next() {
                Some("s") => proto::SB,
                Some("b") => proto::BB,
                Some(a) => proto::APP0 + a.parse::<usize>().unwrap_or(0).min(proto::NAPPS - 1),
                None => return,
            };
            if !crate::proc::post(j, &proto::msg(proto::M_CRASH, &[])) {
                kprintln!("{} is not running", proto::JOBS[j].name);
            }
        }
        "spin" => {
            let ms = args.next().and_then(|a| a.parse::<u64>().ok()).unwrap_or(3000);
            unsafe { SPIN_MS = ms };
            match crate::sched::spawn("spin", spin_thread) {
                Some(i) => {
                    crate::sched::set_prio(i, 1);
                    kprintln!("spin: thread {} burns the CPU for {} ms", i, ms)
                }
                None => kprintln!("spin: no free thread slot"),
            }
        }
        "load" | "update" | "install" | "package" => {
            let len = args.next().and_then(|a| a.parse::<usize>().ok());
            let crc = args.next().and_then(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok());
            match (len, crc) {
                (Some(l), Some(c)) => crate::kexec::load(l, c, match cmd {
                    "update" => crate::kexec::What::User,
                    "install" => crate::kexec::What::Install,
                    "package" => crate::kexec::What::Package,
                    _ => crate::kexec::What::Kernel,
                }),
                _ => kprintln!("usage: load|update LEN CRC32HEX (tools/reload.sh)"),
            }
        }
        "time" => {
            let Some(t) = args.next().and_then(|a| a.parse::<i64>().ok()) else {
                kprintln!("usage: time UNIX [TZMIN]");
                return;
            };
            let tz = args.next().and_then(|a| a.parse::<i32>().ok());
            crate::proc::set_clock(t * 1000 - (arch::now_us() / 1000) as i64, tz);
            kprintln!("clock set");
        }
        "crash" => unsafe { core::arch::asm!("brk #0x1") },
        "reboot" => {
            kprintln!("rebooting");
            flush_usb();
            arch::system_reset()
        }
        "off" => {
            kprintln!("power off");
            flush_usb();
            arch::system_off()
        }
        _ => kprintln!("unknown command `{}`, try `help`", cmd),
    }
}

static mut SPIN_MS: u64 = 0;

/// CPU hog without sleeping: the UI must stay smooth anyway (preemption).
fn spin_thread() -> ! {
    let end = arch::now_us() + unsafe { SPIN_MS } * 1000;
    let mut x = 0u64;
    while arch::now_us() < end {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        core::hint::black_box(x);
    }
    crate::sched::exit()
}

fn peek(addr: usize, len: usize) {
    let mut a = addr;
    while a < addr + len {
        let mut l = crate::log::LineBuf::new();
        let _ = core::fmt::write(&mut l, format_args!("{:010x}:", a));
        for i in 0..4 {
            let v = unsafe { ((a + i * 4) as *const u32).read_volatile() };
            let _ = core::fmt::write(&mut l, format_args!(" {:08x}", v));
        }
        kprintln!("{}", l.as_str());
        a += 16;
    }
}

/// Give the USB console a moment to deliver the last lines.
fn flush_usb() {
    let end = arch::now_us() + 300_000;
    while arch::now_us() < end {
        usb::poll();
    }
}
