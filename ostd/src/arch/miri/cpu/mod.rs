// SPDX-License-Identifier: MPL-2.0

//! CPU context & state control and CPU local memory.

pub mod context;
pub mod local;

unsafe extern "Rust" {
    /// Returns the ID of the CPU that runs the caller.
    fn kern_miri_current_cpu() -> usize;
}

/// Returns the ID of the current CPU.
pub(in crate::arch) fn current_cpu() -> usize {
    // SAFETY: Reading the ID of the current CPU has no side effects.
    unsafe { kern_miri_current_cpu() }
}
