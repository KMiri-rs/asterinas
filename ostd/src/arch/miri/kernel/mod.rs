// SPDX-License-Identifier: MPL-2.0

//! Architecture kernel module.
//!
//! KMiri's machine is an x86 PC without a legacy PIC, which describes itself
//! in ACPI tables (`mirch/acpi.rs` in KMiri). This module is therefore the
//! x86 one (`arch/x86/kernel`) for the hardware the machine has: the ACPI
//! code reads KMiri's tables, the KVM clock code finds through CPUID that
//! the machine is no KVM guest, and the TSC code takes the TSC frequency
//! from CPUID or, on a CPU that does not enumerate it, measures the TSC
//! against the PIT (`mirch/pit.rs` in KMiri). The local APIC is not here;
//! KMiri delivers interrupts through its own primitives.

#[path = "../../x86/kernel/acpi/mod.rs"]
pub(super) mod acpi;
#[path = "../../x86/kernel/kvm_clock.rs"]
pub(super) mod kvm_clock;
#[path = "../../x86/kernel/tsc.rs"]
pub(super) mod tsc;

pub use acpi::{ACPI_INFO, AcpiInfo};
pub use kvm_clock::{PvclockTimeSnapshot, read_pvclock_time_snapshot, read_wall_clock_epoch};
