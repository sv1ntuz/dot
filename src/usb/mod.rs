//! Polled DWC3 device-mode driver + CDC-ACM serial function.
//!
//! ABL's fastboot leaves the controller's power, clocks, eUSB2 PHY and repeater
//! configured, so we only soft-reset the device core and program it from
//! scratch, forced to High-Speed (the SuperSpeed PHY/orientation mux is never
//! touched). No interrupts: `poll()` drains the event buffer from the main loop.
//!
//! Register/TRB/event layout follows the DWC3 databook as used by Linux
//! drivers/usb/dwc3 (core.h, gadget.c, ep0.c).

mod desc;
mod phy;
mod power;

use crate::sync::Global;
use crate::{arch, board, kprintln};

// ------------------------------------------------------------ registers

const GCTL: usize = 0xc110;
const GSTS: usize = 0xc118;
const GSNPSID: usize = 0xc120;
const GHWPARAMS3: usize = 0xc14c;
const GVERSIONID: usize = 0xc1a0;
const GUSB2PHYCFG: usize = 0xc200;
const GUSB3PIPECTL: usize = 0xc2c0;
const GEVNTADRLO: usize = 0xc400;
const GEVNTADRHI: usize = 0xc404;
const GEVNTSIZ: usize = 0xc408;
const GEVNTCOUNT: usize = 0xc40c;
const DCFG: usize = 0xc700;
const DCTL: usize = 0xc704;
const DEVTEN: usize = 0xc708;
const DSTS: usize = 0xc70c;
const DALEPENA: usize = 0xc720;
const fn depcmdpar2(n: usize) -> usize { 0xc800 + n * 0x10 }
const fn depcmdpar1(n: usize) -> usize { 0xc804 + n * 0x10 }
const fn depcmdpar0(n: usize) -> usize { 0xc808 + n * 0x10 }
const fn depcmd(n: usize) -> usize { 0xc80c + n * 0x10 }

const DCTL_RUN_STOP: u32 = 1 << 31;
const DCTL_CSFTRST: u32 = 1 << 30;
const DCTL_ULSTCHNGREQ: u32 = 0xf << 5;
const DSTS_DEVCTRLHLT: u32 = 1 << 22;

const CMD_SETEPCONFIG: u32 = 1;
const CMD_SETTRANSFRESOURCE: u32 = 2;
const CMD_SETSTALL: u32 = 4;
const CMD_CLEARSTALL: u32 = 5;
const CMD_STARTTRANSFER: u32 = 6;
const CMD_ENDTRANSFER: u32 = 8;
const CMD_DEPSTARTCFG: u32 = 9;
const CMD_IOC: u32 = 1 << 8;
const CMD_ACT: u32 = 1 << 10;
const CMD_FORCERM: u32 = 1 << 11;
const fn cmd_param(x: u32) -> u32 { x << 16 }

const CFG_XFERCOMPLETE: u32 = 1 << 8;
const CFG_XFERNOTREADY: u32 = 1 << 10;
const ACTION_INIT: u32 = 0;
const ACTION_MODIFY: u32 = 2;

const EP_CONTROL: u32 = 0;
const EP_BULK: u32 = 2;
const EP_INT: u32 = 3;

// TRB control
const TRB_HWO: u32 = 1 << 0;
const TRB_LST: u32 = 1 << 1;
const TRB_ISP_IMI: u32 = 1 << 10;
const TRB_IOC: u32 = 1 << 11;
const fn trbctl(t: u32) -> u32 { t << 4 }
const TRBCTL_NORMAL: u32 = 1;
const TRBCTL_SETUP: u32 = 2;
const TRBCTL_STATUS2: u32 = 3;
const TRBCTL_STATUS3: u32 = 4;
const TRBCTL_DATA: u32 = 5;

// physical endpoints: (num << 1) | in
const EP0_OUT: usize = 0;
const EP0_IN: usize = 1;
const EP_RX: usize = 2; // 0x01 bulk OUT
const EP_TX: usize = 3; // 0x81 bulk IN
const EP_NOTIFY: usize = 7; // 0x83 interrupt IN

fn rd(off: usize) -> u32 {
    unsafe { ((board::USB_BASE + off) as *const u32).read_volatile() }
}

fn wr(off: usize, v: u32) {
    unsafe { ((board::USB_BASE + off) as *mut u32).write_volatile(v) }
}

// Qualcomm wrapper ("qscratch") at controller base + 0xf8800 (a6f8800)
const QSCRATCH: usize = 0xf8800;
const QSCRATCH_HS_PHY_CTRL: usize = 0x10;
const QSCRATCH_SS_PHY_CTRL: usize = 0x30;
const UTMI_OTG_VBUS_VALID: u32 = 1 << 20;
const SW_SESSVLD_SEL: u32 = 1 << 28;
const LANE0_PWR_PRESENT: u32 = 1 << 24;

fn rd_q(off: usize) -> u32 {
    rd(QSCRATCH + off)
}

fn wr_q(off: usize, v: u32) {
    wr(QSCRATCH + off, v)
}

fn wait(mut cond: impl FnMut() -> bool, timeout_us: u64) -> bool {
    let end = arch::now_us() + timeout_us;
    loop {
        if cond() {
            return true;
        }
        if arch::now_us() > end {
            return false;
        }
    }
}

// ------------------------------------------------------------ DMA memory

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Trb {
    bpl: u32,
    bph: u32,
    size: u32,
    ctrl: u32,
}

#[repr(C, align(64))]
struct Buf<const N: usize>([u8; N]);

#[repr(C, align(4096))]
struct Dma {
    ev: [u32; EV_WORDS],
    ep0_trb: Trb,
    rx_trb: Trb,
    tx_trb: Trb,
    ep0_buf: Buf<512>,
    rx_buf: Buf<512>,
    tx_buf: Buf<4096>,
}

const EV_BYTES: usize = 4096;
const EV_WORDS: usize = EV_BYTES / 4;

const TRB0: Trb = Trb { bpl: 0, bph: 0, size: 0, ctrl: 0 };
static DMA: Global<Dma> = Global::new(Dma {
    ev: [0; EV_WORDS],
    ep0_trb: TRB0,
    rx_trb: TRB0,
    tx_trb: TRB0,
    ep0_buf: Buf([0; 512]),
    rx_buf: Buf([0; 512]),
    tx_buf: Buf([0; 4096]),
});

fn addr<T>(p: &T) -> usize {
    p as *const T as usize
}

// ------------------------------------------------------------ state

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ep0 {
    Setup,
    DataIn,
    DataOut,
    WaitStatus { in_dir: bool, three: bool },
    Status,
}

const RXQ: usize = 8192;

struct Usb {
    up: bool,
    ev_pos: usize,
    ep0: Ep0,
    req: [u8; 8],
    configured: bool,
    speed: u32,
    dtr: bool,
    dtr_at: u64,
    rx_armed: bool,
    tx_busy: bool,
    tx_len: usize,
    rsc: [u32; 8],
    rxq: [u8; RXQ],
    rx_head: usize,
    rx_tail: usize,
    line_coding: [u8; 7],
    events: u64,
    resets: u32,
    last_err: u32,
}

static USB: Global<Usb> = Global::new(Usb {
    up: false,
    ev_pos: 0,
    ep0: Ep0::Setup,
    req: [0; 8],
    configured: false,
    speed: 0,
    dtr: false,
    dtr_at: 0,
    rx_armed: false,
    tx_busy: false,
    tx_len: 0,
    rsc: [0; 8],
    rxq: [0; RXQ],
    rx_head: 0,
    rx_tail: 0,
    line_coding: [0x00, 0xc2, 0x01, 0x00, 0, 0, 8], // 115200 8N1
    events: 0,
    resets: 0,
    last_err: 0,
});

// ------------------------------------------------------------ endpoint commands

fn ep_cmd(phys: usize, cmd: u32, p0: u32, p1: u32, p2: u32) -> Result<u32, u32> {
    wr(depcmdpar0(phys), p0);
    wr(depcmdpar1(phys), p1);
    wr(depcmdpar2(phys), p2);
    wr(depcmd(phys), cmd | CMD_ACT);
    if !wait(|| rd(depcmd(phys)) & CMD_ACT == 0, 20_000) {
        kprintln!("[usb] ep{} cmd {:#x} timeout", phys, cmd & 0xf);
        USB.get().last_err = cmd;
        return Err(0xff);
    }
    let v = rd(depcmd(phys));
    match (v >> 12) & 0xf {
        0 => Ok(v),
        s => {
            kprintln!("[usb] ep{} cmd {:#x} status {}", phys, cmd & 0xf, s);
            USB.get().last_err = cmd | s << 12;
            Err(s)
        }
    }
}

fn set_ep_config(phys: usize, ty: u32, mps: u32, action: u32, ints: u32, interval_m1: u32) {
    let is_in = phys & 1 == 1;
    let fifo = if is_in { (phys as u32 >> 1) << 17 } else { 0 };
    let p0 = ty << 1 | mps << 3 | fifo | action << 30;
    let p1 = ints | interval_m1 << 16 | (phys as u32) << 25;
    let _ = ep_cmd(phys, CMD_SETEPCONFIG, p0, p1, 0);
}

fn enable_ep(phys: usize, ty: u32, mps: u32, ints: u32, interval_m1: u32) {
    set_ep_config(phys, ty, mps, ACTION_INIT, ints, interval_m1);
    let _ = ep_cmd(phys, CMD_SETTRANSFRESOURCE, 1, 0, 0);
    wr(DALEPENA, rd(DALEPENA) | 1 << phys);
}

fn start_xfer(phys: usize, trb: &mut Trb, buf: usize, len: u32, ctrl: u32) {
    trb.bpl = buf as u32;
    trb.bph = (buf >> 32) as u32;
    trb.size = len;
    trb.ctrl = ctrl | TRB_HWO | TRB_LST | TRB_IOC;
    let ta = addr(trb);
    arch::dcache_clean(ta, 16);
    if let Ok(v) = ep_cmd(phys, CMD_STARTTRANSFER, (ta >> 32) as u32, ta as u32, 0) {
        USB.get().rsc[phys] = (v >> 16) & 0x7f;
    }
}

fn end_xfer(phys: usize) {
    let rsc = USB.get().rsc[phys];
    let _ = ep_cmd(phys, CMD_ENDTRANSFER | CMD_FORCERM | CMD_IOC | cmd_param(rsc), 0, 0, 0);
    arch::delay_us(1000);
}

// ------------------------------------------------------------ init

fn is_dwc3(id: u32) -> bool {
    matches!(id >> 16, 0x5533 | 0x3331 | 0x3332)
}

pub fn init() {
    let v = power::variant();
    kprintln!("[usb] power variant {} (DOT_USB_PWR)", v);
    // Never read the controller before checking its power in GCC: an unclocked
    // DWC3 answers with an external abort, not with zeros.
    power::dump("before");
    if !power::is_on() {
        if v == 0 {
            kprintln!("!!! [usb] controller unpowered and DOT_USB_PWR=0, USB disabled");
            return;
        }
        let ok = power::on(v);
        power::dump(if ok { "after" } else { "after (timeouts)" });
        if !power::is_on() {
            kprintln!("!!! [usb] controller still unpowered, USB disabled");
            return;
        }
    }
    power::speed_up();
    phy::dump("found");
    start(true);
}

pub fn idle() -> bool {
    !USB.get().configured
}

/// Try again with a freshly initialised PHY.
pub fn restart() {
    if power::is_on() {
        USB.get().up = false;
        start(true);
    }
}

fn start(new_phy: bool) {
    let id = rd(GSNPSID);
    let ver = rd(GVERSIONID);
    kprintln!(
        "[usb] dwc3 id {:#x} ver {:#x} GCTL {:#x} DCTL {:#x} DSTS {:#x} DCFG {:#x}",
        id, ver, rd(GCTL), rd(DCTL), rd(DSTS), rd(DCFG)
    );
    kprintln!(
        "[usb] USB2PHY {:#x} PIPE {:#x} GSTS {:#x} HWPARAMS3 {:#x}",
        rd(GUSB2PHYCFG), rd(GUSB3PIPECTL), rd(GSTS), rd(GHWPARAMS3)
    );
    if !is_dwc3(id) {
        kprintln!("!!! [usb] no DWC3 at {:#x}, console over USB disabled", board::USB_BASE);
        return;
    }

    // stop whatever ABL left running
    if rd(DCTL) & DCTL_RUN_STOP != 0 {
        wr(DCTL, rd(DCTL) & !(DCTL_RUN_STOP | DCTL_ULSTCHNGREQ));
        if !wait(|| rd(DSTS) & DSTS_DEVCTRLHLT != 0, 100_000) {
            kprintln!("[usb] controller did not halt");
        }
    }

    if new_phy {
        phy::init();
        phy::dump("initialised");
    }

    // device core soft reset (DWC_usb31 >= 1.90a can take > 50 ms)
    wr(DCTL, (rd(DCTL) | DCTL_CSFTRST) & !(DCTL_RUN_STOP | DCTL_ULSTCHNGREQ));
    let t0 = arch::now_us();
    if wait(|| rd(DCTL) & DCTL_CSFTRST == 0, 500_000) {
        kprintln!("[usb] soft reset done in {} us", arch::now_us() - t0);
    } else {
        kprintln!("!!! [usb] soft reset timeout, continuing anyway");
    }
    arch::delay_us(50_000);

    // Qualcomm glue: tell the controller VBUS is present (Linux dwc3-qcom
    // vbus_override_enable). ABL clears it when fastboot ends, which leaves the
    // link "disconnected" forever (DSTS link state 4, no events).
    let hs = rd_q(QSCRATCH_HS_PHY_CTRL);
    let ss = rd_q(QSCRATCH_SS_PHY_CTRL);
    wr_q(QSCRATCH_HS_PHY_CTRL, hs | UTMI_OTG_VBUS_VALID | SW_SESSVLD_SEL);
    wr_q(QSCRATCH_SS_PHY_CTRL, ss | LANE0_PWR_PRESENT);
    kprintln!(
        "[usb] qscratch HS_PHY_CTRL {:#x} -> {:#x}, SS_PHY_CTRL {:#x} -> {:#x}",
        hs, rd_q(QSCRATCH_HS_PHY_CTRL), ss, rd_q(QSCRATCH_SS_PHY_CTRL)
    );

    // device mode, PHYs never suspended (DT: dis_u2/u3_susphy_quirk)
    wr(GCTL, (rd(GCTL) & !(3 << 12)) | 2 << 12);
    wr(GUSB2PHYCFG, rd(GUSB2PHYCFG) & !(1 << 6));
    wr(GUSB3PIPECTL, rd(GUSB3PIPECTL) & !(1 << 17));

    // event buffer, interrupt line masked (we poll)
    let d = DMA.get();
    let ev = addr(&d.ev);
    arch::dcache_invalidate(ev, EV_BYTES);
    wr(GEVNTADRLO, ev as u32);
    wr(GEVNTADRHI, (ev >> 32) as u32);
    wr(GEVNTSIZ, (1 << 31) | EV_BYTES as u32);
    wr(GEVNTCOUNT, rd(GEVNTCOUNT));

    // High-Speed, address 0, no LPM
    wr(DCFG, rd(DCFG) & !(0x7 | 0x7f << 3 | 1 << 22));
    wr(DEVTEN, 0b111); // disconnect, reset, connect done

    let _ = ep_cmd(EP0_OUT, CMD_DEPSTARTCFG | cmd_param(0), 0, 0, 0);
    wr(DALEPENA, 0);
    enable_ep(EP0_OUT, EP_CONTROL, 512, CFG_XFERCOMPLETE | CFG_XFERNOTREADY, 0);
    enable_ep(EP0_IN, EP_CONTROL, 512, CFG_XFERCOMPLETE | CFG_XFERNOTREADY, 0);
    ep0_setup();

    wr(DCTL, (rd(DCTL) | DCTL_RUN_STOP) & !(DCTL_CSFTRST | DCTL_ULSTCHNGREQ));
    if !wait(|| rd(DSTS) & DSTS_DEVCTRLHLT == 0, 100_000) {
        kprintln!("[usb] controller still halted after run");
    }
    let u = USB.get();
    (u.up, u.ev_pos, u.ep0, u.configured, u.rx_armed, u.tx_busy) = (true, 0, Ep0::Setup, false, false, false);
    kprintln!("[usb] evbuf {:#x} GEVNTSIZ {:#x} DCFG {:#x} GCTL {:#x}", ev, rd(GEVNTSIZ), rd(DCFG), rd(GCTL));
    kprintln!("[usb] running, waiting for host (VID:PID {:04x}:{:04x})", desc::VID, desc::PID);
}

// ------------------------------------------------------------ events

/// While no host has configured us: one compact register line in the log
/// whenever it changes (checked every 2 s), readable on the phone's Журнал.
fn diag() {
    static LAST: crate::sync::Global<(u64, [u32; 5])> = crate::sync::Global::new((0, [0; 5]));
    let u = USB.get();
    let now = arch::now_us();
    let l = LAST.get();
    if u.configured || now - l.0 < 2_000_000 {
        return;
    }
    l.0 = now;
    let d = DMA.get();
    let ev0 = unsafe { (addr(&d.ev) as *const u32).read_volatile() };
    let v = [rd(DSTS), rd(GSTS), rd(GEVNTCOUNT), rd(DCTL), ev0];
    if v == l.1 {
        return;
    }
    l.1 = v;
    kprintln!(
        "[usbdbg] DSTS {:x} GSTS {:x} EVC {:x} DCTL {:x} ev0 {:x} n{} r{}",
        v[0], v[1], v[2], v[3], v[4], u.events, u.resets
    );
}

/// The host resets us again and again but never gets an answer: the PHY is at fault.
/// Also once if nothing at all has come from it in the first seconds.
fn retry() -> bool {
    static T: crate::sync::Global<(u32, u32, u64)> = crate::sync::Global::new((0, 0, 0)); // tries, resets then, when
    let (u, t) = (USB.get(), T.get());
    if u.configured {
        *t = (0, u.resets, arch::now_us());
        return false;
    }
    let quiet = arch::now_us() - t.2 > 4_000_000;
    if !quiet || t.0 >= 5 || (u.resets - t.1 < 3 && t.0 > 0) {
        return false;
    }
    if t.2 == 0 {
        t.2 = arch::now_us(); // the four seconds start here
        return false;
    }
    *t = (t.0 + 1, u.resets, arch::now_us());
    kprintln!("[usb] no answer from the host, resets {}: PHY again, try {}", u.resets, t.0);
    true
}

pub fn poll() {
    let u = USB.get();
    if !u.up {
        return;
    }
    diag();
    if retry() {
        restart();
        return;
    }
    let count = rd(GEVNTCOUNT) & 0xfffc;
    if count != 0 {
        let ev = addr(&DMA.get().ev);
        arch::dcache_invalidate(ev, EV_BYTES);
        let mut left = count as usize;
        while left > 0 {
            let pos = USB.get().ev_pos;
            let e = unsafe { (ev as *const u32).add(pos / 4).read_volatile() };
            USB.get().ev_pos = (pos + 4) % EV_BYTES;
            USB.get().events += 1;
            event(e);
            left -= 4;
        }
        wr(GEVNTCOUNT, count);
    }
    tx_kick();
}

fn event(e: u32) {
    if e & 1 == 0 {
        let phys = ((e >> 1) & 0x1f) as usize;
        let ty = (e >> 6) & 0xf;
        let status = (e >> 12) & 0xf;
        match (phys, ty) {
            (EP0_OUT | EP0_IN, 1) => ep0_complete(phys),
            (EP0_OUT | EP0_IN, 3) => ep0_not_ready(phys, status),
            (EP_RX, 1) => rx_complete(),
            (EP_TX, 1) => tx_complete(),
            _ => {}
        }
    } else if (e >> 1) & 0x7f == 0 {
        match (e >> 8) & 0xf {
            0 => disconnect(),
            1 => reset(),
            2 => conndone(),
            _ => {}
        }
    }
}

fn disconnect() {
    kprintln!("[usb] disconnect");
    deconfigure();
    USB.get().dtr = false;
}

fn reset() {
    let u = USB.get();
    u.resets += 1;
    deconfigure();
    u.dtr = false;
    wr(DCFG, rd(DCFG) & !(0x7f << 3));
    if u.ep0 != Ep0::Setup {
        ep0_stall_restart();
    }
}

fn conndone() {
    let speed = rd(DSTS) & 7;
    USB.get().speed = speed;
    let mps0 = if speed >= 4 { 512 } else { 64 };
    set_ep_config(EP0_OUT, EP_CONTROL, mps0, ACTION_MODIFY, CFG_XFERCOMPLETE | CFG_XFERNOTREADY, 0);
    set_ep_config(EP0_IN, EP_CONTROL, mps0, ACTION_MODIFY, CFG_XFERCOMPLETE | CFG_XFERNOTREADY, 0);
    kprintln!("[usb] connected, {}", speed_name(speed));
}

fn speed_name(s: u32) -> &'static str {
    match s {
        0 => "high-speed",
        1 | 2 => "full-speed",
        4 => "superspeed",
        5 => "superspeed+",
        _ => "?",
    }
}

// ------------------------------------------------------------ control endpoint

fn ep0_setup() {
    let d = DMA.get();
    let buf = addr(&d.ep0_buf);
    arch::dcache_invalidate(buf, 64);
    start_xfer(EP0_OUT, &mut d.ep0_trb, buf, 8, trbctl(TRBCTL_SETUP) | TRB_ISP_IMI);
    USB.get().ep0 = Ep0::Setup;
}

fn ep0_stall_restart() {
    let _ = ep_cmd(EP0_OUT, CMD_SETSTALL, 0, 0, 0);
    ep0_setup();
}

fn ep0_send(data: &[u8]) {
    let u = USB.get();
    let wlen = u16::from_le_bytes([u.req[6], u.req[7]]) as usize;
    let n = data.len().min(wlen).min(512);
    let d = DMA.get();
    d.ep0_buf.0[..n].copy_from_slice(&data[..n]);
    let buf = addr(&d.ep0_buf);
    arch::dcache_clean(buf, n.max(1));
    start_xfer(EP0_IN, &mut d.ep0_trb, buf, n as u32, trbctl(TRBCTL_DATA) | TRB_ISP_IMI);
    u.ep0 = Ep0::DataIn;
}

fn ep0_recv(len: usize) {
    let d = DMA.get();
    let buf = addr(&d.ep0_buf);
    let rounded = len.div_ceil(64).max(1) * 64;
    arch::dcache_invalidate(buf, rounded);
    start_xfer(EP0_OUT, &mut d.ep0_trb, buf, rounded as u32, trbctl(TRBCTL_DATA) | TRB_ISP_IMI);
    USB.get().ep0 = Ep0::DataOut;
}

fn ep0_no_data() {
    USB.get().ep0 = Ep0::WaitStatus { in_dir: true, three: false };
}

fn ep0_complete(phys: usize) {
    let d = DMA.get();
    arch::dcache_invalidate(addr(&d.ep0_trb), 16);
    let st = USB.get().ep0;
    match st {
        Ep0::Setup if phys == EP0_OUT => {
            arch::dcache_invalidate(addr(&d.ep0_buf), 64);
            let mut req = [0u8; 8];
            req.copy_from_slice(&d.ep0_buf.0[..8]);
            USB.get().req = req;
            setup(req);
        }
        Ep0::DataIn => USB.get().ep0 = Ep0::WaitStatus { in_dir: false, three: true },
        Ep0::DataOut => {
            let asked = d.ep0_trb.size & 0xff_ffff;
            let req = USB.get().req;
            let wlen = u16::from_le_bytes([req[6], req[7]]) as usize;
            let total = wlen.div_ceil(64).max(1) * 64;
            let got = (total - asked as usize).min(wlen);
            arch::dcache_invalidate(addr(&d.ep0_buf), total);
            if req[0] & 0x60 == 0x20 && req[1] == 0x20 && got >= 7 {
                USB.get().line_coding.copy_from_slice(&d.ep0_buf.0[..7]);
            }
            USB.get().ep0 = Ep0::WaitStatus { in_dir: true, three: true };
        }
        Ep0::Status => ep0_setup(),
        _ => {}
    }
}

fn ep0_not_ready(phys: usize, status: u32) {
    if let Ep0::WaitStatus { in_dir, three } = USB.get().ep0 {
        if status & 3 == 2 && (phys == EP0_IN) == in_dir {
            let d = DMA.get();
            let buf = addr(&d.ep0_buf);
            let ctl = trbctl(if three { TRBCTL_STATUS3 } else { TRBCTL_STATUS2 });
            start_xfer(phys, &mut d.ep0_trb, buf, 0, ctl);
            USB.get().ep0 = Ep0::Status;
        }
    }
}

fn setup(r: [u8; 8]) {
    let (bm, req) = (r[0], r[1]);
    let val = u16::from_le_bytes([r[2], r[3]]);
    let idx = u16::from_le_bytes([r[4], r[5]]);
    let wlen = u16::from_le_bytes([r[6], r[7]]);
    match (bm & 0x60, req) {
        // ---- standard
        (0x00, 6) => {
            let mut tmp = [0u8; 64];
            match (val >> 8) as u8 {
                1 => ep0_send(&desc::DEVICE),
                2 => ep0_send(&desc::CONFIG),
                3 => match desc::string(val as u8, &mut tmp) {
                    Some(n) => ep0_send(&tmp[..n]),
                    None => ep0_stall_restart(),
                },
                6 => ep0_send(&desc::QUALIFIER),
                _ => ep0_stall_restart(),
            }
        }
        (0x00, 5) => {
            wr(DCFG, (rd(DCFG) & !(0x7f << 3)) | ((val as u32 & 0x7f) << 3));
            ep0_no_data();
        }
        (0x00, 9) => {
            deconfigure();
            if val == 1 {
                configure();
            }
            ep0_no_data();
        }
        (0x00, 8) => ep0_send(&[USB.get().configured as u8]),
        (0x00, 0) => ep0_send(&[0, 0]),
        (0x00, 1) | (0x00, 3) => {
            if bm & 0x1f == 2 && val == 0 {
                let phys = ((idx as usize & 0xf) << 1) | (idx as usize >> 7 & 1);
                let cmd = if req == 3 { CMD_SETSTALL } else { CMD_CLEARSTALL };
                let _ = ep_cmd(phys, cmd, 0, 0, 0);
            }
            ep0_no_data();
        }
        (0x00, 11) => ep0_no_data(),
        (0x00, 10) => ep0_send(&[0]),
        // ---- CDC class
        (0x20, 0x20) if wlen > 0 => ep0_recv(wlen as usize),
        (0x20, 0x21) => {
            let lc = USB.get().line_coding;
            ep0_send(&lc);
        }
        (0x20, 0x22) => {
            let u = USB.get();
            let dtr = val & 1 != 0;
            if dtr && !u.dtr {
                u.dtr_at = arch::now_us();
            }
            u.dtr = dtr;
            ep0_no_data();
        }
        (0x20, 0x23) => ep0_no_data(),
        _ => ep0_stall_restart(),
    }
}

// ------------------------------------------------------------ data endpoints

fn configure() {
    let _ = ep_cmd(EP0_OUT, CMD_DEPSTARTCFG | cmd_param(2), 0, 0, 0);
    let mps = desc::BULK_MPS_HS as u32;
    enable_ep(EP_RX, EP_BULK, mps, CFG_XFERCOMPLETE, 0);
    enable_ep(EP_TX, EP_BULK, mps, CFG_XFERCOMPLETE, 0);
    enable_ep(EP_NOTIFY, EP_INT, desc::NOTIFY_MPS as u32, CFG_XFERCOMPLETE, 8);
    let u = USB.get();
    u.configured = true;
    u.tx_busy = false;
    rx_arm();
    kprintln!("[usb] configured: /dev/ttyACM* is up");
}

fn deconfigure() {
    let u = USB.get();
    if !u.configured {
        return;
    }
    if u.rx_armed {
        end_xfer(EP_RX);
    }
    if u.tx_busy {
        end_xfer(EP_TX);
    }
    let u = USB.get();
    u.rx_armed = false;
    u.tx_busy = false;
    u.configured = false;
    wr(DALEPENA, rd(DALEPENA) & 0b11);
}

fn rx_arm() {
    let d = DMA.get();
    let buf = addr(&d.rx_buf);
    arch::dcache_invalidate(buf, 512);
    start_xfer(EP_RX, &mut d.rx_trb, buf, 512, trbctl(TRBCTL_NORMAL) | TRB_ISP_IMI);
    USB.get().rx_armed = true;
}

fn rx_complete() {
    let d = DMA.get();
    arch::dcache_invalidate(addr(&d.rx_trb), 16);
    arch::dcache_invalidate(addr(&d.rx_buf), 512);
    let n = 512 - (d.rx_trb.size & 0xff_ffff) as usize;
    let u = USB.get();
    for &b in &d.rx_buf.0[..n.min(512)] {
        let next = (u.rx_head + 1) % RXQ;
        if next != u.rx_tail {
            u.rxq[u.rx_head] = b;
            u.rx_head = next;
        }
    }
    u.rx_armed = false;
    rx_maybe_arm();
}

/// Flow control: only take the next packet when it fits in the queue, otherwise
/// the host is NAKed until the reader catches up (no bytes are ever dropped).
fn rx_maybe_arm() {
    let u = USB.get();
    let used = (u.rx_head + RXQ - u.rx_tail) % RXQ;
    if u.configured && !u.rx_armed && RXQ - 1 - used >= 512 {
        rx_arm();
    }
}

/// Stop the controller (no more DMA) before memory is handed to a new kernel.
pub fn shutdown() {
    let u = USB.get();
    if !u.up {
        return;
    }
    deconfigure();
    wr(DCTL, rd(DCTL) & !DCTL_RUN_STOP);
    let _ = wait(|| rd(DSTS) & DSTS_DEVCTRLHLT != 0, 100_000);
    wr(DCTL, rd(DCTL) | DCTL_CSFTRST);
    let _ = wait(|| rd(DCTL) & DCTL_CSFTRST == 0, 500_000);
    wr(GEVNTSIZ, 1 << 31);
    USB.get().up = false;
}

/// Next byte typed on the PC side, if any.
pub fn read_byte() -> Option<u8> {
    let u = USB.get();
    if u.rx_tail == u.rx_head {
        return None;
    }
    let b = u.rxq[u.rx_tail];
    u.rx_tail = (u.rx_tail + 1) % RXQ;
    rx_maybe_arm();
    Some(b)
}

fn tx_kick() {
    let u = USB.get();
    // wait a moment after the port opens so the host tty is in raw mode before we talk
    if !u.configured || u.tx_busy || !u.dtr || arch::now_us() - u.dtr_at < 200_000 {
        return;
    }
    if !crate::log::usb_pending() {
        return;
    }
    let d = DMA.get();
    let mut n = crate::log::usb_peek(&mut d.tx_buf.0[..4095]);
    if n % 512 == 0 {
        n -= 1; // never end on a full packet: the host would wait for more
    }
    let buf = addr(&d.tx_buf);
    arch::dcache_clean(buf, n);
    let u = USB.get();
    u.tx_len = n;
    u.tx_busy = true;
    start_xfer(EP_TX, &mut d.tx_trb, buf, n as u32, trbctl(TRBCTL_NORMAL));
}

fn tx_complete() {
    let u = USB.get();
    if u.tx_busy {
        crate::log::usb_ack(u.tx_len);
    }
    u.tx_busy = false;
}

// ------------------------------------------------------------ status

pub fn configured() -> bool {
    USB.get().configured
}

pub fn state() -> &'static str {
    let u = USB.get();
    match (u.up, u.configured, u.dtr) {
        (false, _, _) => "usb off",
        (true, false, _) => "usb: waiting for host",
        (true, true, false) => "usb: ready, port closed",
        (true, true, true) => "usb: console open",
    }
}

pub fn dump() {
    let u = USB.get();
    kprintln!(
        "GCTL {:#x} DCTL {:#x} DSTS {:#x} DCFG {:#x} DALEPENA {:#x} EVCOUNT {:#x}",
        rd(GCTL), rd(DCTL), rd(DSTS), rd(DCFG), rd(DALEPENA), rd(GEVNTCOUNT)
    );
    kprintln!(
        "up {} configured {} speed {} dtr {} ep0 {:?} events {} resets {} last_err {:#x}",
        u.up, u.configured, speed_name(u.speed), u.dtr, u.ep0, u.events, u.resets, u.last_err
    );
}
