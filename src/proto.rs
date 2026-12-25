//! What the kernel and the user processes share: jobs, rights, messages, system calls,
//! address space. No code with side effects.
#![allow(dead_code)]

pub const W: usize = 1080;
pub const H: usize = 2392;
pub const PIXELS: usize = W * H;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Up,
    Down,
    Ok,
    Back,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pt {
    pub id: u8,
    pub x: i32,
    pub y: i32,
}

/// All fingers on the glass at one moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Touches {
    pub n: usize,
    pub p: [Pt; 10],
}

impl Touches {
    pub const NONE: Touches = Touches { n: 0, p: [Pt { id: 0, x: 0, y: 0 }; 10] };
    pub fn one(x: i32, y: i32) -> Self {
        let mut t = Self::NONE;
        t.n = 1;
        t.p[0] = Pt { id: 0, x, y };
        t
    }
    pub fn list(&self) -> &[Pt] {
        &self.p[..self.n]
    }
    pub fn find(&self, id: u8) -> Option<Pt> {
        self.list().iter().copied().find(|p| p.id == id)
    }
    pub fn msg(&self) -> Msg {
        let mut m = [0; 32];
        m[0] = M_TOUCH;
        m[2] = self.n.min(9) as i32;
        for (i, p) in self.list().iter().take(9).enumerate() {
            m[3 + i * 3] = p.id as i32;
            m[4 + i * 3] = p.x;
            m[5 + i * 3] = p.y;
        }
        m
    }
    pub fn from_msg(m: &Msg) -> Self {
        let mut t = Self::NONE;
        t.n = m[2].clamp(0, 9) as usize;
        for i in 0..t.n {
            t.p[i] = Pt { id: m[3 + i * 3] as u8, x: m[4 + i * 3], y: m[5 + i * 3] };
        }
        t
    }
}

// ---------------------------------------------------------------- jobs

/// Rights of a job. The kernel checks them on every system call.
pub const E_LAUNCH: u32 = 1 << 0; // start and stop processes
pub const E_DISPLAY: u32 = 1 << 1; // framebuffer and everybody's surfaces, input
pub const E_PREFS: u32 = 1 << 2; // change system settings and the clock
pub const E_POWER: u32 = 1 << 3; // restart, power off
pub const E_INFO: u32 = 1 << 4; // task list, device details
pub const E_LOG: u32 = 1 << 5; // system log
pub const E_SHOTS: u32 = 1 << 6; // see the screenshots

pub struct Job {
    pub name: &'static str,
    pub ent: u32,
    /// private pixel buffers besides the window (each W * H); the last one is where an app
    /// draws before the finished picture goes to the window; a scrolling page has 2 or 3
    pub bufs: usize,
    /// started at boot and again whenever it dies
    pub keep: bool,
}

const fn app(name: &'static str, ent: u32, bufs: usize) -> Job {
    Job { name, ent, bufs, keep: false }
}

pub const LAUNCHD: usize = 0;
pub const BB: usize = 1;
pub const SB: usize = 2;
/// Job of app 0; apps are in the order of the home grid and icons.bin.
pub const APP0: usize = 3;
/// Built-in apps, then places for installed programs.
pub const NBUILT: usize = 18;
pub const NEXT: usize = 4;
pub const NAPPS: usize = NBUILT + NEXT;
pub const NJOBS: usize = APP0 + NAPPS;
pub const PAINT_JOB: usize = APP0 + 4;

pub const JOBS: [Job; NJOBS] = [
    Job { name: "launchd", ent: E_LAUNCH, bufs: 0, keep: true },
    Job { name: "backboardd", ent: E_DISPLAY | E_PREFS | E_POWER | E_INFO, bufs: 6, keep: true },
    Job { name: "springboard", ent: E_INFO, bufs: 2, keep: true },
    app("calendar", 0, 1),
    app("timer", 0, 1),
    app("stopwatch", 0, 1),
    app("calc", 0, 1),
    app("paint", 0, 2),
    app("snake", 0, 1),
    app("bricks", 0, 1),
    app("screentest", E_INFO | E_LOG, 1),
    app("log", E_LOG, 4),
    app("tasks", E_INFO, 1),
    app("about", E_INFO | E_POWER, 1),
    app("settings", E_PREFS | E_POWER, 3),
    app("phone", 0, 1),
    app("messages", 0, 1),
    app("safari", 0, 1),
    app("appstore", E_PREFS, 3),
    app("camera", 0, 1),
    app("photos", E_PREFS | E_SHOTS, 1),
    app("program1", 0, 1),
    app("program2", 0, 1),
    app("program3", 0, 1),
    app("program4", 0, 1),
];

// ---------------------------------------------------------------- messages

/// [0] type, [1] sender (filled in by the kernel), [2..] arguments
pub type Msg = [i32; 32];

pub const M_TOUCH: i32 = 1; // n, then id x y
pub const M_KEY: i32 = 2; // Key as i32
pub const M_ACTIVE: i32 = 3; // 1 on screen, 0 in the background
pub const M_DAMAGE: i32 = 4; // x y w h of the window changed
pub const M_OPEN: i32 = 5; // app or job
pub const M_KILL: i32 = 6; // job
pub const M_DIED: i32 = 7; // job, reason
pub const M_STARTED: i32 = 8; // job
pub const M_PREFS: i32 = 9; // settings or clock changed
pub const M_NOTIFY: i32 = 10; // notification kind
pub const M_CRASH: i32 = 11; // test: touch memory that is not yours
pub const M_HOME: i32 = 12;
pub const M_ISLAND: i32 = 14; // w h: the app on screen resizes the island, 0 0 = at rest
pub const M_PANEL: i32 = 13; // 1 the display is yours, 0 text console

pub fn msg(kind: i32, args: &[i32]) -> Msg {
    let mut m = [0; 32];
    m[0] = kind;
    m[2..2 + args.len()].copy_from_slice(args);
    m
}

// ---------------------------------------------------------------- system calls

pub const SYS_WAIT: u64 = 1; // (ms): until a message is queued
pub const SYS_POLL: u64 = 2; // (*Msg) -> 1 if one was taken
pub const SYS_SEND: u64 = 3; // (job, *Msg) -> 0
pub const SYS_LOG: u64 = 4; // (ptr, len)
pub const SYS_EXIT: u64 = 5;
pub const SYS_SPAWN: u64 = 6; // (job)
pub const SYS_KILL: u64 = 7; // (job)
pub const SYS_READ: u64 = 8; // (ptr, len, which) own file, or PREFS
pub const SYS_WRITE: u64 = 9; // (ptr, len, which)
pub const SYS_STAT: u64 = 10; // (*[i32; 16])
pub const SYS_TASKS: u64 = 11; // (ptr, len) -> bytes of text
pub const SYS_LOGTAIL: u64 = 12; // (ptr, len) -> bytes
pub const SYS_ABOUT: u64 = 13; // (ptr, len) -> bytes
pub const SYS_CLOCK: u64 = 14; // -> unix ms at boot, 0 = unknown
pub const SYS_SETCLOCK: u64 = 15; // (unix ms at boot)
pub const SYS_POWER: u64 = 16; // (0 restart, 1 off)
pub const SYS_ALIVE: u64 = 17; // -> bit per job
pub const SYS_FLIP: u64 = 18; // (buffer, moving): on the panel from the next frame on; -> frame number
pub const SYS_FRAME: u64 = 19; // -> frame number | buffers << 32
pub const SYS_HAPTIC: u64 = 20; // (kind)

pub const SYS_PKGS: u64 = 21; // (ptr, len): installed programs, 64 bytes each
pub const SYS_GRANT: u64 = 22; // (place, P_* allowed)
pub const SYS_UNINSTALL: u64 = 23; // (place)
pub const SYS_ASLEEP: u64 = 24; // (1 the screen is off, 0 on)

/// Version of the calls and messages a program may use. Numbers above are never reused.
pub const ABI: u32 = 1;

/// Rights an installed program can ask for.
pub const P_HAPTIC: u32 = 1 << 0;
pub const P_NOTIFY: u32 = 1 << 1;
pub const P_BACKGROUND: u32 = 1 << 2; // timers go on while it is not on screen
pub const P_LOG: u32 = 1 << 3;
pub const P_INFO: u32 = 1 << 4;

pub const HAP_LIGHT: usize = 0; // key, end of a list
pub const HAP_CLICK: usize = 1; // switch
pub const HAP_HEAVY: usize = 2; // something big changed
pub const HAP_LONG: usize = 3; // alarm

pub const F_OWN: u64 = 0;
pub const F_PREFS: u64 = 1;
pub const F_CLIP: u64 = 2; // clipboard, up to 64 KiB, shared by all

/// Settings: [magic, dark, accent, wallpaper, timezone minutes, bit 0 less motion + bit 1 no vibration,
/// installed extra apps (bit per app), screenshots taken]
pub type Prefs = [i32; 8];
pub const PREFS_MAGIC: i32 = 0x646f_7431;
pub const PREFS0: Prefs = [PREFS_MAGIC, 1, 3, 0, 240, 0, 0, 0];

// SYS_STAT
pub const ST_BUSY: usize = 0; // per mille
pub const ST_MHZ: usize = 1;
pub const ST_PROCS: usize = 2;
pub const ST_USB: usize = 3; // 0 off 1 waiting 2 port closed 3 open
pub const ST_TOUCH: usize = 4;
pub const ST_TOUCHES: usize = 5;
pub const ST_BAD: usize = 6;
pub const ST_READ_US: usize = 7;
pub const ST_CPU: usize = 8;
pub const ST_BATTERY: usize = 9; // percent, -1 unknown

// ---------------------------------------------------------------- user address space

pub const UBASE: usize = 0x40_0000_0000; // code and assets, shared, read-only
pub const UDATA: usize = UBASE + 0x0100_0000; // private: data, bss, stack (one 2 MiB block)
pub const UBUFS: usize = UBASE + 0x0200_0000; // private pixel buffers
pub const UWIN: usize = UBASE + 0x0600_0000; // own window
pub const UFB: usize = UBASE + 0x0800_0000; // framebuffer (backboardd)
pub const UALL: usize = UBASE + 0x1000_0000; // window of job n at + n * USTEP (backboardd)
pub const FB_STEP: usize = 10 << 20; // from one picture of the panel to the next
/// All of Dot's own image (for its fonts), only in installed programs.
pub const USHARED: usize = UBASE + 0x0400_0000;
pub const USTEP: usize = 0x0100_0000;
pub const USHOTS: usize = UBASE + 0x3000_0000; // screenshots, newest at [taken - 1] % NSHOTS
pub const NSHOTS: usize = 8;
pub const SHOT_W: usize = W / 2;
pub const SHOT_H: usize = H / 2;
pub const BLOCK: usize = 2 << 20;

/// First bytes of out/user.bin (tools/build.sh writes it).
#[repr(C)]
pub struct UserHead {
    pub magic: u32,
    pub text: u32,
    pub data: u32,
    pub mem: u32,
    pub entry: u64,
}
pub const USER_MAGIC: u32 = 0x5542_4f44;
