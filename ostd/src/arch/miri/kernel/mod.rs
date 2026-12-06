// SPDX-License-Identifier: MPL-2.0

//! Architecture kernel module.
//!
//! KMiri's machine is an x86 PC without a legacy PIC or ISA devices, which
//! describes itself in ACPI tables (`mirch/acpi.rs` in KMiri). This module is
//! therefore the x86 one (`arch/x86/kernel`) for the hardware the machine has:
//! the ACPI code reads KMiri's tables, and the KVM clock code finds through
//! CPUID that the machine is no KVM guest. The local APIC and the TSC are not
//! here; KMiri delivers interrupts and keeps time through its own primitives.

#[path = "../../x86/kernel/acpi/mod.rs"]
pub(super) mod acpi;
// `determine_tsc_freq` serves the x86 TSC code, which this arch does not have.
#[expect(dead_code)]
#[path = "../../x86/kernel/kvm_clock.rs"]
pub(super) mod kvm_clock;

pub use acpi::{ACPI_INFO, AcpiInfo};
pub use kvm_clock::{PvclockTimeSnapshot, read_pvclock_time_snapshot, read_wall_clock_epoch};
