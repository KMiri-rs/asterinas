// SPDX-License-Identifier: MPL-2.0

//! The xAPIC driver of x86 (`arch/x86/kernel/apic/xapic.rs`), as it is.
//!
//! The driver reads and writes `IA32_APIC_BASE` with `rdmsr` and `wrmsr` of
//! the `x86` crate, which are inline assembly. KMiri keeps the model-specific
//! registers of each CPU in a register file, so `x86::msr` names that file
//! here: the module below shadows the crate for the driver.

mod x86 {
    pub(super) use ::x86::apic;

    pub(super) mod msr {
        pub(in super::super) use ::x86::msr::IA32_APIC_BASE;

        use crate::arch::{kern_miri_cpu_reg_read, kern_miri_cpu_reg_write};

        /// The model-specific registers in KMiri's register file.
        const MSR: u32 = 0;

        /// Reads the model-specific register `msr` of the current CPU.
        pub(in super::super) unsafe fn rdmsr(msr: u32) -> u64 {
            // SAFETY: Reading the register file has no side effect.
            unsafe { kern_miri_cpu_reg_read(MSR, msr) }
        }

        /// Writes the model-specific register `msr` of the current CPU.
        pub(in super::super) unsafe fn wrmsr(msr: u32, value: u64) {
            // SAFETY: The register file stores the value; the caller upholds
            // what the register requires on x86.
            unsafe { kern_miri_cpu_reg_write(MSR, msr, value) }
        }
    }
}

include!("../../../x86/kernel/apic/xapic.rs");
