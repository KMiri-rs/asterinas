// SPDX-License-Identifier: MPL-2.0

//! Architecture dependent CPU-local information utilities.

use core::sync::atomic::{AtomicU64, Ordering};

/// The maximum number of CPUs that this platform supports.
pub(in crate::arch) const MAX_NUM_CPUS: usize = 256;

/// The base addresses of the CPU-local storages of all CPUs, which other
/// platforms keep in a register of each CPU.
static BASES: [AtomicU64; MAX_NUM_CPUS] = [const { AtomicU64::new(0) }; MAX_NUM_CPUS];

/// Sets the base address for the CPU-local storage of the current CPU.
///
/// # Safety
///
/// The address must be that of the CPU-local storage of the current CPU, and
/// no CPU-local variable must have been accessed on this CPU.
pub(in crate::arch) unsafe fn set_base(addr: u64) {
    BASES[super::current_cpu()].store(addr, Ordering::Relaxed);
}

pub(crate) fn get_base() -> u64 {
    BASES[super::current_cpu()].load(Ordering::Relaxed)
}
