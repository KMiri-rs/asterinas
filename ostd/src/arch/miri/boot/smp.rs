// SPDX-License-Identifier: MPL-2.0

//! Multiprocessor Boot Support

use core::sync::atomic::{AtomicU32, Ordering};

use crate::{
    boot::smp::{AP_BOOT_STACK_SIZE, PerApRawInfo, ap_early_entry},
    mm::Paddr,
};

unsafe extern "Rust" {
    /// Returns the number of CPUs of the machine, whose IDs count from 0.
    fn kern_miri_cpu_count() -> usize;

    /// Starts CPU `cpu`, which runs `func(arg)` on the stack that ends at
    /// `stack_end`. Everything the caller did before happens before the CPU's
    /// first step.
    fn kern_miri_start_cpu(
        cpu: usize,
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    );
}

pub(crate) fn count_processors() -> Option<u32> {
    // SAFETY: Reading the number of CPUs has no side effects.
    let count = unsafe { kern_miri_cpu_count() };
    assert!(count <= crate::arch::cpu::local::MAX_NUM_CPUS);

    Some(count as u32)
}

/// Brings up all application processors.
///
/// # Safety
///
/// The caller must ensure that
///  1. we're in the boot context of the BSP,
///  2. all APs have not yet been booted, and
///  3. the arguments are valid to boot APs.
pub(crate) unsafe fn bringup_all_aps(info_ptr: *const PerApRawInfo, _pt_ptr: Paddr, num_cpus: u32) {
    for hw_cpu_id in 1..num_cpus as usize {
        // KMiri needs the stack of a CPU when it starts the CPU. Other
        // platforms let an AP choose its stack after it gets its CPU ID.
        // Either way, each AP has a boot stack of its own.
        //
        // SAFETY: The caller ensures that `info_ptr` points to an entry for
        // each AP.
        let stack_end = unsafe { (*info_ptr.add(hw_cpu_id - 1)).stack_top } as usize;

        // SAFETY: Each hardware CPU ID is iterated over exactly once here so
        // we won't boot up one CPU twice. The boot stack is only used by this
        // AP.
        unsafe {
            kern_miri_start_cpu(
                hw_cpu_id,
                miri_ap_early_entry,
                info_ptr as usize,
                stack_end,
                AP_BOOT_STACK_SIZE,
            )
        };
    }
}

/// The first function that an AP runs.
///
/// An AP gets its CPU ID when it arrives here. So the CPU ID may differ from
/// the hardware CPU ID.
fn miri_ap_early_entry(info_ptr: usize) {
    static NEXT_CPU_ID: AtomicU32 = AtomicU32::new(1);

    let cpu_id = NEXT_CPU_ID.fetch_add(1, Ordering::Relaxed);

    let info_ptr = info_ptr as *const PerApRawInfo;
    // SAFETY: `bringup_all_aps` passes a pointer to the entries for all APs,
    // whose CPU IDs start from 1.
    let cpu_local = unsafe { (*info_ptr.add(cpu_id as usize - 1)).cpu_local } as u64;

    // SAFETY: This is the CPU-local storage of this AP, and no CPU-local
    // variable has been accessed on it.
    unsafe { crate::arch::cpu::local::set_base(cpu_local) };

    // SAFETY: This is called only once on this AP, in its boot context, and
    // `cpu_id` is the CPU ID of this AP.
    unsafe { ap_early_entry(cpu_id) }
}
