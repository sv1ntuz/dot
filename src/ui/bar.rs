//! Status bar in the places of iOS: time left of the island, signal and battery right of it.

use super::gfx::{rect, Canvas, Font};

pub const HEIGHT: i32 = 120;
/// The island at rest: 126 x 37 points around the camera.
pub const ISLAND: (i32, i32) = (346, 100);
pub const ISLAND_Y: i32 = 19;

/// `battery`: percent, below 0 = unknown.
pub fn draw(cv: &mut Canvas, ink: u32, time: &str, battery: i32) {
    cv.text_c(Font::Bold, 206, 39, time, ink);

    // iOS-style cellular bars. They stay subdued until a modem driver can
    // provide a real signal level; showing full-strength reception would lie.
    const HEIGHTS: [i32; 4] = [12, 20, 28, 36];
    for (i, h) in HEIGHTS.iter().enumerate() {
        let x = 814 + i as i32 * 15;
        cv.rrect(rect(x, 82 - h, 9, *h), 3, ink, 100);
    }

    let r = rect(908, 50, 74, 38);
    cv.rrect(r, 12, ink, 90);
    cv.rrect(rect(985, 62, 6, 14), 3, ink, 90);
    if battery >= 0 {
        let n = battery.min(100);
        let c = if n <= 20 { 0xffff3b30 } else { ink };
        let keep = cv.clip;
        cv.clip = keep.and(rect(r.x, r.y, (r.w * n / 100).max(8), r.h));
        cv.rrect(r, 12, c, 255);
        cv.clip = keep;
        let dark = (ink >> 8 & 255) < 128;
        cv.text_in(Font::Small, r, crate::sfmt!(4, "{}", n).as_str(), if dark { 0xffffffff } else { 0xff000000 });
    }
}
