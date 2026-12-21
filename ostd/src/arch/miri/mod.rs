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

// The primitives with which the memory allocators and page tables tell KMiri
// what their memory is used for.
unsafe extern "Rust" {
    /// Informs KMiri to allocate `page_count` pages at `paddr`.
    ///
    /// Kernel should not allocate a page at the same address twice.
    /// If an address that has already been allocated is allocated again
    /// before being deallocated, KMiri will treat it as UB.
    pub(crate) fn kern_miri_alloc_pages(paddr: usize, page_count: usize);

    /// Informs KMiri to deallocate `page_count` pages at `paddr`.
    ///
    /// The kernel should only deallocate an address that
    /// has already been allocated by `kern_miri_alloc_pages`;
    /// otherwise, such behavior will be considered UB.
    pub(crate) fn kern_miri_dealloc_pages(paddr: usize, page_count: usize);

    /// Informs KMiri that the heap allocator hands out a block of `size` bytes
    /// aligned to `align` at `ptr`, in a slab slot or on untyped frames.
    /// Returns the pointer to the new object for the caller.
    pub(crate) fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;

    /// Informs KMiri that the heap object at `ptr`, of `size` bytes aligned to
    /// `align`, goes back to the heap allocator. A different layout than the
    /// object's is reported. Returns a pointer that only carries the address,
    /// for the allocator to reach the slot or frames.
    pub(crate) fn kern_miri_object_died_layout(ptr: *mut u8, size: usize, align: usize) -> *mut u8;

    /// Informs KMiri that the `size` bytes at `ptr`, on page frames that the
    /// kernel allocated, are one block of Rust memory from now on: an access
    /// to it is checked as an access to one allocation. The block keeps the
    /// bytes that the frames hold, and ends when its frames are deallocated
    /// or when `kern_miri_pool_died` says so. A range that overlaps a live
    /// block is reported as undefined behavior.
    pub(crate) fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);

    /// Copies the link section named by the `name_len` bytes at `name` to the
    /// virtual address `dst`, as a byte copy would, but keeping each variable
    /// of the section a separate object. KMiri does this for `.cpu_local`.
    pub(crate) fn kern_miri_link_section_copy(name: *const u8, name_len: usize, dst: *mut u8);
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
