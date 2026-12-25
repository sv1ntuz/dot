//! Nothing Phone (3a) "asteroids", SM7635 "volcano". Values from ABL's DTB and probe runs.

/// Continuous-splash framebuffer ABL leaves scanning out (splash_region), a8r8g8b8.
pub const FB_BASE: usize = 0xE394_0000;
pub const FB_WIDTH: usize = 1080;
pub const FB_HEIGHT: usize = 2392;
pub const FB_STRIDE: usize = 1080 * 4;

/// DWC3 USB controller (ssusb@a600000 / dwc3@a600000), left powered by ABL's fastboot.
pub const USB_BASE: usize = 0x0A60_0000;

/// Everything below 2 GiB is MMIO; it gets Device mappings (never accessed speculatively).
pub const MMIO_END: usize = 0x8000_0000;
