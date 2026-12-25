//! USB descriptors: one CDC-ACM function (comm interface 0 + data interface 1).
//! Shows up on Linux as /dev/ttyACM*, no driver needed.

pub const VID: u16 = 0x1209; // pid.codes
pub const PID: u16 = 0x0001; // pid.codes test PID (private use)

pub const EP_NOTIFY_IN: u8 = 0x83;
pub const EP_DATA_IN: u8 = 0x81;
pub const EP_DATA_OUT: u8 = 0x01;
pub const NOTIFY_MPS: u16 = 16;
pub const BULK_MPS_HS: u16 = 512;

pub const DEVICE: [u8; 18] = [
    18, 1, // bLength, DEVICE
    0x00, 0x02, // bcdUSB 2.00
    0x02, 0x00, 0x00, // CDC at device level
    64, // bMaxPacketSize0
    (VID & 0xff) as u8, (VID >> 8) as u8,
    (PID & 0xff) as u8, (PID >> 8) as u8,
    0x01, 0x00, // bcdDevice
    1, 2, 3, // iManufacturer, iProduct, iSerial
    1, // bNumConfigurations
];

pub const QUALIFIER: [u8; 10] = [10, 6, 0x00, 0x02, 0x02, 0x00, 0x00, 64, 1, 0];

const CFG_LEN: u16 = 9 + 9 + 5 + 5 + 4 + 5 + 7 + 9 + 7 + 7;

pub const CONFIG: [u8; CFG_LEN as usize] = [
    // configuration
    9, 2, (CFG_LEN & 0xff) as u8, (CFG_LEN >> 8) as u8, 2, 1, 0, 0x80, 250,
    // interface 0: CDC communication, ACM, no AT protocol (keeps ModemManager away)
    9, 4, 0, 0, 1, 0x02, 0x02, 0x00, 0,
    5, 0x24, 0x00, 0x10, 0x01, // header, CDC 1.10
    5, 0x24, 0x01, 0x00, 0x01, // call management: data on interface 1
    4, 0x24, 0x02, 0x02,       // ACM: line coding + control line state
    5, 0x24, 0x06, 0x00, 0x01, // union: master 0, slave 1
    7, 5, EP_NOTIFY_IN, 0x03, (NOTIFY_MPS & 0xff) as u8, (NOTIFY_MPS >> 8) as u8, 9,
    // interface 1: CDC data
    9, 4, 1, 0, 2, 0x0a, 0x00, 0x00, 0,
    7, 5, EP_DATA_IN, 0x02, (BULK_MPS_HS & 0xff) as u8, (BULK_MPS_HS >> 8) as u8, 0,
    7, 5, EP_DATA_OUT, 0x02, (BULK_MPS_HS & 0xff) as u8, (BULK_MPS_HS >> 8) as u8, 0,
];

pub const STRINGS: [&str; 4] = ["", "Dot", "Dot OS console", "asteroids"];

/// String descriptor `idx` encoded as UTF-16LE into `out`; returns its length.
pub fn string(idx: u8, out: &mut [u8]) -> Option<usize> {
    if idx == 0 {
        out[..4].copy_from_slice(&[4, 3, 0x09, 0x04]);
        return Some(4);
    }
    let s = STRINGS.get(idx as usize)?;
    let mut n = 2;
    for u in s.encode_utf16() {
        out[n..n + 2].copy_from_slice(&u.to_le_bytes());
        n += 2;
    }
    out[0] = n as u8;
    out[1] = 3;
    Some(n)
}
