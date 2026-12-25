//! Text console on ABL's continuous-splash framebuffer.
//!
//! The framebuffer is mapped non-cacheable, so we never read it back: a shadow
//! text grid is the source of truth and only dirty rows are redrawn. Scrolling
//! drops half a screen at a time to keep full redraws rare.

use crate::board::{FB_BASE, FB_HEIGHT, FB_STRIDE, FB_WIDTH};
use crate::sync::Global;

const GW: usize = 16;
const GH: usize = 32;
static FONT: &[u8] = include_bytes!("font.bin");
const NGLYPHS: usize = 95 + 96;

pub const COLS: usize = FB_WIDTH / GW;
pub const ROWS: usize = FB_HEIGHT / GH;
const TOP: usize = 1; // row 0 is the status bar

const BG: u32 = 0xff00_0000;
const FG: u32 = 0xffe8_e8e8;
const DIM: u32 = 0xff80_8080;
const RED: u32 = 0xffd7_1921; // Nothing red
const BAR_BG: u32 = 0xffd7_1921;
const BAR_FG: u32 = 0xffff_ffff;

#[derive(Clone, Copy)]
struct Cell {
    glyph: u8, // index into FONT, 0 = space
    color: u8, // 0 fg, 1 dim, 2 red
}

const BLANK: Cell = Cell { glyph: 0, color: 0 };

struct Console {
    grid: [[Cell; COLS]; ROWS],
    dirty: [bool; ROWS],
    row: usize,
    col: usize,
    line_color: u8,
    ready: bool,
    /// the phone UI owns the panel; the grid is still kept up to date
    hidden: bool,
}

static CON: Global<Console> = Global::new(Console {
    grid: [[BLANK; COLS]; ROWS],
    dirty: [false; ROWS],
    row: TOP,
    col: 0,
    line_color: 0,
    ready: false,
    hidden: false,
});

fn glyph_index(c: char) -> u8 {
    let c = c as u32;
    match c {
        0x20..=0x7e => (c - 0x20) as u8,
        0x400..=0x45f => (95 + c - 0x400) as u8,
        _ => b'?' - 0x20,
    }
}

fn fb() -> *mut u32 {
    FB_BASE as *mut u32
}

fn fill(x: usize, y: usize, w: usize, h: usize, color: u32) {
    for yy in y..y + h {
        let row = unsafe { fb().add(yy * FB_STRIDE / 4) };
        for xx in x..x + w {
            unsafe { row.add(xx).write_volatile(color) };
        }
    }
}

fn blend(bg: u32, fg: u32, a: u32) -> u32 {
    let ch = |s: u32| {
        let b = (bg >> s) & 0xff;
        let f = (fg >> s) & 0xff;
        ((f * a + b * (255 - a)) / 255) << s
    };
    0xff00_0000 | ch(16) | ch(8) | ch(0)
}

fn draw_glyph(col: usize, row: usize, glyph: u8, fg: u32, bg: u32) {
    let x0 = col * GW;
    let y0 = row * GH;
    if glyph == 0 {
        fill(x0, y0, GW, GH, bg);
        return;
    }
    let g = &FONT[glyph as usize * GW * GH..][..GW * GH];
    for y in 0..GH {
        let line = unsafe { fb().add((y0 + y) * FB_STRIDE / 4 + x0) };
        for x in 0..GW {
            let a = g[y * GW + x] as u32;
            let px = match a {
                0 => bg,
                255 => fg,
                _ => blend(bg, fg, a),
            };
            unsafe { line.add(x).write_volatile(px) };
        }
    }
}

fn color_of(c: u8) -> u32 {
    match c {
        1 => DIM,
        2 => RED,
        _ => FG,
    }
}

pub fn init() {
    let con = CON.get();
    fill(0, 0, FB_WIDTH, FB_HEIGHT, BG);
    con.ready = true;
    status("dot");
}

/// Draw the status bar (row 0).
pub fn status(text: &str) {
    let con = CON.get();
    if !con.ready || con.hidden {
        return;
    }
    let mut chars = text.chars();
    for col in 0..COLS {
        let g = chars.next().map(glyph_index).unwrap_or(0);
        draw_glyph(col, 0, g, BAR_FG, BAR_BG);
    }
}

fn scroll(con: &mut Console) {
    let keep = (ROWS - TOP) / 2;
    let drop = ROWS - TOP - keep;
    for r in TOP..TOP + keep {
        con.grid[r] = con.grid[r + drop];
    }
    for r in TOP + keep..ROWS {
        con.grid[r] = [BLANK; COLS];
    }
    for d in con.dirty.iter_mut().skip(TOP) {
        *d = true;
    }
    con.row = TOP + keep;
}

fn newline(con: &mut Console) {
    con.col = 0;
    con.row += 1;
    con.line_color = 0;
    if con.row >= ROWS {
        scroll(con);
    }
}

pub fn write_str(s: &str) {
    let con = CON.get();
    for c in s.chars() {
        match c {
            '\n' => newline(con),
            '\r' => con.col = 0,
            '\t' => {
                for _ in 0..(4 - con.col % 4) {
                    put(con, ' ');
                }
            }
            c => put(con, c),
        }
    }
}

fn put(con: &mut Console, c: char) {
    if con.col >= COLS {
        newline(con);
    }
    if con.col == 0 {
        con.line_color = match c {
            '!' => 2,
            '[' => 1,
            _ => 0,
        };
    }
    con.grid[con.row][con.col] = Cell { glyph: glyph_index(c), color: con.line_color };
    con.dirty[con.row] = true;
    con.col += 1;
}

pub fn clear() {
    let con = CON.get();
    for r in TOP..ROWS {
        con.grid[r] = [BLANK; COLS];
        con.dirty[r] = true;
    }
    con.row = TOP;
    con.col = 0;
    flush();
}

/// Draw the rows that changed.
pub fn flush() {
    let con = CON.get();
    if !con.ready || con.hidden {
        return;
    }
    for r in TOP..ROWS {
        if !con.dirty[r] {
            continue;
        }
        con.dirty[r] = false;
        for c in 0..COLS {
            let cell = con.grid[r][c];
            draw_glyph(c, r, cell.glyph, color_of(cell.color), BG);
        }
    }
}

/// Hand the panel to the phone UI (true) or take it back for the text console.
pub fn hide(h: bool) {
    if !h {
        crate::display::show(0); // the console lives in buffer 0
    }
    let con = CON.get();
    if con.hidden == h {
        return;
    }
    con.hidden = h;
    if !h && con.ready {
        fill(0, 0, FB_WIDTH, FB_HEIGHT, BG);
        for d in con.dirty.iter_mut() {
            *d = true;
        }
        status("dot");
        flush();
    }
}

const _: () = assert!(NGLYPHS * GW * GH == 97792);
