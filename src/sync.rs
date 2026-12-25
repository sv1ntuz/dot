//! Single core, no interrupts: a global is just an UnsafeCell.

use core::cell::UnsafeCell;

pub struct Global<T>(UnsafeCell<T>);

unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(v: T) -> Self {
        Self(UnsafeCell::new(v))
    }

    /// Callers never hold two references to the same global at once.
    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }

    pub fn ptr(&self) -> *mut T {
        self.0.get()
    }
}
