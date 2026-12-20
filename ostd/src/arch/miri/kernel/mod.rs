// SPDX-License-Identifier: MPL-2.0

//! Architecture kernel module.
//!
//! KMiri's machine is an x86 PC without a legacy PIC, which describes itself
//! in ACPI tables (`mirch/acpi.rs` in KMiri). This module is therefore the
//! x86 one (`arch/x86/kernel`) for the hardware the machine has: the ACPI
//! code reads KMiri's tables, the KVM clock code finds through CPUID that
//! the machine is no KVM guest, and the TSC code takes the TSC frequency
//! from CPUID or, on a CPU that does not enumerate it, measures the TSC
//! against the PIT (`mirch/pit.rs` in KMiri). The local APIC code drives the
//! xAPIC that each of KMiri's CPUs has (`mirch/lapic.rs` in KMiri), which
//! CPUID offers without x2APIC.

#[path = "../../x86/kernel/acpi/mod.rs"]
pub(super) mod acpi;
pub(super) mod apic;
#[path = "../../x86/kernel/kvm_clock.rs"]
pub(super) mod kvm_clock;
#[path = "../../x86/kernel/tsc.rs"]
pub(super) mod tsc;

pub use acpi::{ACPI_INFO, AcpiInfo};
pub use kvm_clock::{PvclockTimeSnapshot, read_pvclock_time_snapshot, read_wall_clock_epoch};

// `apic/mod.rs` is a copy of the x86 file: that file declares `mod xapic;`,
// which Rust looks up next to it, so a `#[path]` to it would bring the x86
// `xapic.rs` along. The copy must stay the x86 file with a few lines put in
// at one place, those that say where the sub-modules are.
const _: () = {
    let native = include_bytes!("../../x86/kernel/apic/mod.rs");
    let copy = include_bytes!("apic/mod.rs");
    assert!(copy.len() >= native.len() && copy.len() - native.len() < 512);

    let mut head = 0;
    while head < native.len() && native[head] == copy[head] {
        head += 1;
    }
    let mut tail = 0;
    while head + tail < native.len()
        && native[native.len() - 1 - tail] == copy[copy.len() - 1 - tail]
    {
        tail += 1;
    }
    assert!(
        head + tail == native.len(),
        "arch/miri/kernel/apic/mod.rs is no longer arch/x86/kernel/apic/mod.rs"
    );
};
