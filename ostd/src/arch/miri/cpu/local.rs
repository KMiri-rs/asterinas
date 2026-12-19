// SPDX-License-Identifier: MPL-2.0

//! Architecture dependent CPU-local information utilities.

use crate::arch::{kern_miri_cpu_reg_read, kern_miri_cpu_reg_write};

/// The kind of the model-specific registers in KMiri's register file.
const MSR: u32 = 0;
/// `IA32_GS_BASE`, the base of the GS segment: the kernel points it to the
/// CPU-local storage of the CPU.
const IA32_GS_BASE: u32 = 0xC000_0101;

/// Sets the base address for the CPU local storage by writing the GS base
/// model-specific register, as `wrgsbase` does on x86.
pub(crate) unsafe fn set_base(addr: u64) {
    // SAFETY: The register file of KMiri stores the value and does nothing else.
    unsafe { kern_miri_cpu_reg_write(MSR, IA32_GS_BASE, addr) }
}

/// Gets the base address for the CPU local storage by reading the GS base model-specific register.
pub(crate) fn get_base() -> u64 {
    // SAFETY: Reading the register file of KMiri has no side effect.
    unsafe { kern_miri_cpu_reg_read(MSR, IA32_GS_BASE) }
}
