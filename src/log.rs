//! Kernel log: every line goes to the screen and into a ring the USB console
//! drains. The ring keeps the whole early boot log until the PC opens the port.

use core::fmt::{self, Write};

use crate::sync::Global;
use crate::{arch, fb};

const RING: usize = 256 * 1024;

struct Ring {
    buf: [u8; RING],
    head: u64, // total bytes written
    tail: u64, // total bytes handed to USB
    dropped: bool,
}

static LOG: Global<Ring> = Global::new(Ring { buf: [0; RING], head: 0, tail: 0, dropped: false });

fn ring_write(bytes: &[u8]) {
    let r = LOG.get();
    for &b in bytes {
        if r.head - r.tail >= RING as u64 {
            r.tail += 1; // drop the oldest unsent byte
            r.dropped = true;
        }
        r.buf[(r.head % RING as u64) as usize] = b;
        r.head += 1;
    }
}

/// Copy up to `out.len()` unsent bytes; returns how many. Not consumed until `usb_ack`.
pub fn usb_peek(out: &mut [u8]) -> usize {
    let r = LOG.get();
    let n = ((r.head - r.tail) as usize).min(out.len());
    for (i, o) in out.iter_mut().take(n).enumerate() {
        *o = r.buf[((r.tail + i as u64) % RING as u64) as usize];
    }
    n
}

pub fn usb_ack(n: usize) {
    let r = LOG.get();
    r.tail = (r.tail + n as u64).min(r.head);
}

pub fn backlog() -> usize {
    let r = LOG.get();
    (r.head - r.tail) as usize
}

pub fn usb_pending() -> bool {
    let r = LOG.get();
    r.head != r.tail
}

/// The last whole lines that fit; returns the length.
pub fn tail(out: &mut [u8]) -> usize {
    let r = LOG.get();
    let n = (out.len() as u64).min(r.head).min(RING as u64);
    for i in 0..n {
        out[i as usize] = r.buf[((r.head - n + i) % RING as u64) as usize];
    }
    let n = n as usize;
    let cut = out[..n].iter().position(|&b| b == b'\n').map_or(0, |p| p + 1);
    out.copy_within(cut..n, 0);
    n - cut
}

/// Bytes for the PC only (screenshots): not on the text console, not in the log app.
/// The caller keeps `backlog` below the ring size.
pub fn raw(bytes: &[u8]) {
    arch::critical(|| ring_write(bytes));
}

pub struct Sink;

impl Write for Sink {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // the serial side wants CRLF
        for (i, part) in s.split('\n').enumerate() {
            if i > 0 {
                ring_write(b"\r\n");
            }
            ring_write(part.as_bytes());
        }
        fb::write_str(s);
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    // threads log at any time: whole lines, one at a time
    arch::critical(|| {
        let _ = Sink.write_fmt(args);
        fb::flush();
    })
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => { $crate::log::print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! kprintln {
    () => { $crate::log::print(format_args!("\n")) };
    ($($arg:tt)*) => {{
        $crate::log::print(format_args!($($arg)*));
        $crate::log::print(format_args!("\n"));
    }};
}

/// Fixed-size formatting buffer.
pub struct LineBuf {
    buf: [u8; 256],
    len: usize,
}

impl LineBuf {
    pub fn new() -> Self {
        Self { buf: [0; 256], len: 0 }
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("?")
    }
}

impl Write for LineBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let b = s.as_bytes();
        let n = b.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&b[..n]);
        self.len += n;
        Ok(())
    }
}

pub fn boot_banner() {
    crate::kprintln!("dot {} :: Nothing Phone (3a) :: t={}us", env!("CARGO_PKG_VERSION"), arch::now_us());
}
