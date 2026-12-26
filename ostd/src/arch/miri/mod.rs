// SPDX-License-Identifier: MPL-2.0

//! Platform-specific code for the machine that KMiri models.
//!
//! KMiri interprets the kernel instead of running it on a CPU, so there are
//! no registers, instructions or interrupt controllers to program. What the
//! other platforms do with those is asked of KMiri here, through the
//! `kern_miri_*` primitives that this module and its submodules declare.

pub mod boot;
pub mod cpu;
pub mod device;
pub(crate) mod io;
pub(crate) mod iommu;
pub mod irq;
pub(crate) mod memory_hooks;
pub(crate) mod mm;
pub mod power;
pub mod serial;
pub mod task;
mod timer;
pub mod trap;

use core::fmt::{self, Arguments, Write};

/// Architecture-specific initialization on the bootstrapping processor.
///
/// It should be called when the heap and frame allocators are available.
///
/// # Safety
///
/// 1. This function must be called only once in the boot context of the
///    bootstrapping processor.
/// 2. This function must be called after the kernel page table is activated on
///    the bootstrapping processor.
pub(crate) unsafe fn late_init_on_bsp() {
    // SAFETY: This is only called once on this BSP in the boot context.
    unsafe { trap::init_on_bsp() };

    // SAFETY: The caller ensures that this function is only called once on BSP,
    // after the kernel page table is activated.
    let io_mem_builder = unsafe { io::construct_io_mem_allocator_builder() };

    irq::chip::init_on_bsp();

    // SAFETY: This is called on the BSP and before any IPI-related operation is
    // performed.
    unsafe { irq::ipi::init_on_bsp() };

    // SAFETY: This function is called once and at most once at a proper timing
    // in the boot context of the BSP, with no timer-related operations having
    // been performed.
    unsafe { timer::init_on_bsp() };

    // SAFETY: We're on the BSP and we're ready to boot all APs.
    unsafe { crate::boot::smp::boot_all_aps() };

    // SAFETY:
    // 1. No system device is accessed via memory-mapped I/O.
    // 2. KMiri's machine does not have port I/O.
    unsafe { crate::io::init(io_mem_builder) };
}

/// Initializes application-processor-specific state.
///
/// # Safety
///
/// 1. This function must be called only once on each application processor.
/// 2. This function must be called after the BSP's call to [`late_init_on_bsp`]
///    and before any other architecture-specific code in this module is called
///    on this AP.
pub(crate) unsafe fn init_on_ap() {
    // SAFETY: The caller ensures that this is only called once on this AP.
    unsafe { timer::init_on_ap() };
}

/// Returns the frequency of TSC. The unit is Hz.
///
/// The clock of KMiri's machine counts nanoseconds.
pub fn tsc_freq() -> u64 {
    timer::NANOS_PER_SEC
}

/// Reads the current value of the processor's time-stamp counter (TSC).
pub fn read_tsc() -> u64 {
    timer::now()
}

/// Reads a hardware generated 64-bit random value.
///
/// Returns `None` because KMiri's machine does not have an entropy source.
pub fn read_random() -> Option<u64> {
    None
}

pub(crate) fn enable_cpu_features() {
    // KMiri's CPUs do not have optional features.
}

/// Prints the formatted arguments to the console of KMiri.
#[doc(hidden)]
pub fn _miri_print(args: Arguments) {
    struct Console;

    impl Write for Console {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            serial::console_write(s.as_bytes());
            Ok(())
        }
    }

    Console.write_fmt(args).unwrap();
}

/// Copied from Rust std: <https://github.com/rust-lang/rust/blob/master/library/std/src/macros.rs>
#[macro_export]
macro_rules! miri_print {
    ($($arg:tt)*) => {{
        $crate::arch::_miri_print(format_args!($($arg)*));
    }};
}
