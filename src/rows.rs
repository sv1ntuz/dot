//! Row operations of the compositor. On the phone they use the vector unit, which the
//! kernel gives to backboardd alone (arch::set_space); the PC simulator uses plain Rust.

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    r#"
    .section .text.rows, "ax"
    .arch_extension fp
    .arch_extension simd
    // (dst, src, n / 8)
row_copy:
1:  ldp     q0, q1, [x1], #32
    stp     q0, q1, [x0], #32
    subs    x2, x2, #1
    b.ne    1b
    ret
    // (dst, src, n / 8, a, 256 - a): dst = src * a + dst * (256 - a)
row_blend:
    dup     v30.16b, w3
    dup     v31.16b, w4
1:  ldp     q0, q1, [x1], #32
    ldp     q2, q3, [x0]
    umull   v4.8h, v0.8b, v30.8b
    umull2  v5.8h, v0.16b, v30.16b
    umull   v6.8h, v1.8b, v30.8b
    umull2  v7.8h, v1.16b, v30.16b
    umlal   v4.8h, v2.8b, v31.8b
    umlal2  v5.8h, v2.16b, v31.16b
    umlal   v6.8h, v3.8b, v31.8b
    umlal2  v7.8h, v3.16b, v31.16b
    shrn    v4.8b, v4.8h, #8
    shrn2   v4.16b, v5.8h, #8
    shrn    v6.8b, v6.8h, #8
    shrn2   v6.16b, v7.8h, #8
    stp     q4, q6, [x0], #32
    subs    x2, x2, #1
    b.ne    1b
    ret
    // (dst, src, n / 8, k): dst = src * k, opaque
row_dim:
    dup     v30.16b, w3
1:  ldp     q0, q1, [x1], #32
    umull   v4.8h, v0.8b, v30.8b
    umull2  v5.8h, v0.16b, v30.16b
    umull   v6.8h, v1.8b, v30.8b
    umull2  v7.8h, v1.16b, v30.16b
    shrn    v4.8b, v4.8h, #8
    shrn2   v4.16b, v5.8h, #8
    shrn    v6.8b, v6.8h, #8
    shrn2   v6.16b, v7.8h, #8
    orr     v4.4s, #0xff, lsl #24
    orr     v6.4s, #0xff, lsl #24
    stp     q4, q6, [x0], #32
    subs    x2, x2, #1
    b.ne    1b
    ret
"#
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn row_copy(d: *mut u32, s: *const u32, n: usize);
    fn row_blend(d: *mut u32, s: *const u32, n: usize, a: u32, ia: u32);
    fn row_dim(d: *mut u32, s: *const u32, n: usize, k: u32);
}

/// Whole groups of eight done by the vector unit; the caller does the rest.
#[inline(always)]
fn fast(d: &mut [u32], s: &[u32], f: impl FnOnce(*mut u32, *const u32, usize)) -> usize {
    let n = d.len().min(s.len()) / 8;
    if cfg!(target_arch = "aarch64") && n > 0 {
        f(d.as_mut_ptr(), s.as_ptr(), n);
        n * 8
    } else {
        0
    }
}

pub fn copy(d: &mut [u32], s: &[u32]) {
    #[cfg(target_arch = "aarch64")]
    let k = fast(d, s, |d, s, n| unsafe { row_copy(d, s, n) });
    #[cfg(not(target_arch = "aarch64"))]
    let k = fast(d, s, |_, _, _| ());
    d[k..].copy_from_slice(&s[k..]);
}

/// `s` over `d`, a in 1..=254.
pub fn blend(d: &mut [u32], s: &[u32], a: u32) {
    let _w = a + (a >> 7);
    #[cfg(target_arch = "aarch64")]
    let k = fast(d, s, |d, s, n| unsafe { row_blend(d, s, n, _w, 256 - _w) });
    #[cfg(not(target_arch = "aarch64"))]
    let k = fast(d, s, |_, _, _| ());
    for (d, s) in d[k..].iter_mut().zip(&s[k..]) {
        *d = crate::ui::gfx::mix(*d, *s, a);
    }
}

/// `s` darkened by `dim` (1..=255).
pub fn dim(d: &mut [u32], s: &[u32], dim: u32) {
    #[cfg(target_arch = "aarch64")]
    let k = fast(d, s, |d, s, n| unsafe { row_dim(d, s, n, 256 - dim) });
    #[cfg(not(target_arch = "aarch64"))]
    let k = fast(d, s, |_, _, _| ());
    for (d, s) in d[k..].iter_mut().zip(&s[k..]) {
        *d = crate::bb::dimmed(*s, dim);
    }
}
