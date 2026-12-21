// SPDX-License-Identifier: MPL-2.0

//! The console I/O.

use core::fmt;

use spin::Once;

use crate::{
    boot::EarlyCmdline,
    sync::{LocalIrqDisabled, SpinLock},
};

unsafe extern "Rust" {
    /// Writes the `len` bytes at `ptr` to the console.
    fn kern_miri_console_write(ptr: *const u8, len: usize);
}

/// The primary serial port, which serves as an early console.
pub static SERIAL_PORT: Once<SpinLock<Serial, LocalIrqDisabled>> =
    Once::initialized(SpinLock::new(Serial::new()));

/// A serial port that is implemented via the console of KMiri.
///
/// It is output-only.
pub struct Serial {
    _private: (),
}

impl Serial {
    const fn new() -> Self {
        Self { _private: () }
    }

    /// Sends a byte.
    pub fn send(&mut self, byte: u8) {
        console_write(&[byte]);
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        console_write(s.as_bytes());
        Ok(())
    }
}

/// Initializes the serial port.
pub(crate) fn init(_early_cmdline: &EarlyCmdline) {}

pub(super) fn console_write(bytes: &[u8]) {
    // SAFETY: The bytes are valid for reads.
    unsafe { kern_miri_console_write(bytes.as_ptr(), bytes.len()) };
}
