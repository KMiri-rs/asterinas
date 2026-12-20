// SPDX-License-Identifier: MPL-2.0

//! Multiprocessor Boot Support

use core::sync::atomic::{AtomicU32, Ordering};

use acpi::madt::MadtEntry;

use crate::{
    arch::{kern_miri_start_cpu, kernel::acpi::get_acpi_tables},
    boot::smp::{AP_BOOT_STACK_SIZE, PerApRawInfo},
    prelude::Paddr,
};

/// Counts the number of processors.
///
/// This is `count_processors` of `arch/x86/boot/smp.rs`: the usable local APICs
/// that the MADT lists. KMiri's MADT has one for each CPU of the machine.
///
/// This function needs to be called after the OS initializes the ACPI table.
pub(crate) fn count_processors() -> Option<u32> {
    let acpi_tables = get_acpi_tables()?;
    let madt_table = acpi_tables.find_table::<acpi::madt::Madt>().ok()?;

    // According to ACPI spec [1], "If this bit [the Enabled bit] is set the processor is ready for
    // use. If this bit is clear and the Online Capable bit is set, system hardware supports
    // enabling this processor during OS runtime."
    // [1]: https://uefi.org/htmlspecs/ACPI_Spec_6_4_html/05_ACPI_Software_Programming_Model/ACPI_Software_Programming_Model.html#local-apic-flags
    fn is_usable(flags: u32) -> bool {
        const ENABLED: u32 = 0b01;
        const ONLINE_CAPABLE: u32 = 0b10;

        (flags & ENABLED) != 0 || (flags & ONLINE_CAPABLE) != 0
    }

    // According to ACPI spec [1], "Logical processors with APIC ID values less than 255 (whether
    // in XAPIC or X2APIC mode) must use the Processor Local APIC structure to convey their APIC
    // information to OSPM [..] Logical processors with APIC ID values 255 and greater must use the
    // Processor Local x2APIC structure [..]"
    // [1]: https://uefi.org/htmlspecs/ACPI_Spec_6_4_html/05_ACPI_Software_Programming_Model/ACPI_Software_Programming_Model.html#processor-local-x2apic-structure
    let is_dup_apic = |id: u32| -> bool {
        // Check if the APIC entry also shows up as an x2APIC entry.
        if madt_table.get().entries().any(|e| {
            matches!(e, MadtEntry::LocalX2Apic(e)
                if e.x2apic_id == id && is_usable(e.flags))
        }) {
            crate::warn!(
                "Firmware bug: In MADT, APIC ID {} is also listed as an x2APIC ID",
                id,
            );
            true
        } else {
            false
        }
    };

    let local_apic_counts = madt_table
        .get()
        .entries()
        .filter(|e| match e {
            MadtEntry::LocalX2Apic(entry) => {
                crate::debug!("Found a local x2APIC entry in MADT: {:?}", entry);
                is_usable(entry.flags)
            }
            MadtEntry::LocalApic(entry) => {
                crate::debug!("Found a local APIC entry in MADT: {:?}", entry);
                is_usable(entry.flags) && !is_dup_apic(entry.apic_id as u32)
            }
            _ => false,
        })
        .count();

    Some(local_apic_counts as u32)
}

/// The next CPU ID to hand out to an AP that starts, like the counter in
/// `arch/x86/boot/ap_boot.S`: the APs take their IDs in the order they arrive.
static AP_NEXT_CPU_ID: AtomicU32 = AtomicU32::new(1);

/// Starts all APs. Each runs [`ap_trampoline`], which stands in for the
/// assembly in `arch/x86/boot/ap_boot.S`.
pub(crate) unsafe fn bringup_all_aps(info_ptr: *const PerApRawInfo, _pt_ptr: Paddr, num_cpus: u32) {
    for hw_cpu in 1..num_cpus as usize {
        // On x86 an AP takes its boot stack after it has taken its CPU ID. A
        // KMiri CPU needs its stack when it starts, so CPU `hw_cpu` runs on the
        // `hw_cpu`-th stack. Each boot stack is still used by exactly one AP.
        // SAFETY: `info_ptr` points to `num_cpus - 1` entries.
        let stack_top = unsafe { (*info_ptr.add(hw_cpu - 1)).stack_top } as usize;
        // SAFETY: The CPU has not been started, and its boot stack is not used
        // by anything else.
        unsafe {
            kern_miri_start_cpu(
                hw_cpu,
                ap_trampoline,
                info_ptr as usize,
                stack_top,
                AP_BOOT_STACK_SIZE,
            )
        };
    }
}

/// What `ap_boot.S` does after the mode switches: take a CPU ID, set the
/// CPU-local base to this CPU's copy of the CPU-local storage, and enter Rust.
fn ap_trampoline(info_ptr: usize) {
    let cpu_id = AP_NEXT_CPU_ID.fetch_add(1, Ordering::Relaxed);
    let info_ptr = info_ptr as *const PerApRawInfo;
    // SAFETY: There is one entry for each AP, and the CPU IDs of the APs are
    // `1..num_cpus`.
    let cpu_local = unsafe { (*info_ptr.add(cpu_id as usize - 1)).cpu_local } as u64;
    // SAFETY: This is this AP's copy of the CPU-local storage.
    unsafe { crate::arch::cpu::local::set_base(cpu_local) };
    // SAFETY: This is the boot context of an AP, and `cpu_id` is its ID.
    unsafe { crate::boot::smp::ap_early_entry(cpu_id) }
}
