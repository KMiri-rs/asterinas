// SPDX-License-Identifier: MPL-2.0

//! Platform-specific code for the machine that KMiri models, an x86 PC.

pub mod boot;
pub mod cpu;
pub mod device;
pub mod io;
// The IOMMU code is x86's. It looks for the DMAR table in ACPI; KMiri's machine
// has none, so the kernel finds that there is no IOMMU, as on such a PC.
#[path = "../x86/iommu/mod.rs"]
pub(crate) mod iommu;
pub mod irq;
pub mod kernel;
pub mod mm;
pub mod power;
pub mod qemu;
// The serial port is x86's COM1, a 16550 at I/O port 0x3F8, which KMiri models
// when the config has a `[[uart16550]]` with `port_base = 0x3f8`.
#[path = "../x86/serial.rs"]
pub mod serial;
pub mod task;
// The TDX guest code is x86's. `if_tdx_enabled!` below never takes the TDX
// branch, so nothing here runs.
#[cfg(feature = "cvm_guest")]
#[path = "../x86/tdx_guest.rs"]
pub(crate) mod tdx_guest;
pub mod timer;
pub mod trap;
pub mod vm;

use core::{
    fmt::{self, Arguments, Write},
    sync::atomic::Ordering,
};

pub(crate) unsafe fn late_init_on_bsp() {
    // SAFETY: We're on the BSP and this is called only once.
    let io_mem_builder = unsafe { io::construct_io_mem_allocator_builder() };

    irq::init();
    irq::chip::init(&io_mem_builder);
    irq::init_ipi();

    kernel::tsc::init_tsc_freq();
    timer::init();

    // SAFETY: We're on the BSP and we're ready to boot all APs.
    unsafe { crate::boot::smp::boot_all_aps() };

    if_tdx_enabled!({
    } else {
        match iommu::init(&io_mem_builder) {
            Ok(_) => {}
            Err(err) => crate::warn!("IOMMU initialization error: {:?}", err),
        }
    });

    // SAFETY: The I/O APICs, the only system devices this arch drives through
    // MMIO, have been removed from the builder by `irq::chip::init`. Its
    // console is a KMiri shim, and sensitive ports are collected from their
    // linker section.
    unsafe { crate::io::init(io_mem_builder) };

    kernel::acpi::init();
}

///
pub fn read_random() -> Option<u64> {
    use core::arch::x86_64::_rdrand64_step;

    use cpu::extension::{IsaExtensions, has_extensions};

    if !has_extensions(IsaExtensions::RDRAND) {
        return None;
    }

    // Recommendation from "Intel(R) Digital Random Number Generator (DRNG) Software
    // Implementation Guide" - Section 5.2.1 and "Intel(R) 64 and IA-32 Architectures
    // Software Developer's Manual" - Volume 1 - Section 7.3.17.1.
    const RETRY_LIMIT: usize = 10;

    for _ in 0..RETRY_LIMIT {
        let mut val = 0;
        let generated = unsafe { _rdrand64_step(&mut val) };
        if generated == 1 {
            return Some(val);
        }
    }
    None
}

pub(crate) unsafe fn init_on_ap() {
    // On x86 this starts the AP's local timer. KMiri's timer interrupts are not
    // per CPU yet, so there is nothing to start.
}

/// Returns the frequency of TSC. The unit is Hz.
pub fn tsc_freq() -> u64 {
    kernel::tsc::TSC_FREQ.load(Ordering::Acquire)
}

/// Reads the current value of the processor's time-stamp counter (TSC).
pub fn read_tsc() -> u64 {
    use core::arch::x86_64::_rdtsc;

    // SAFETY: It is safe to read a time-related counter.
    unsafe { _rdtsc() }
}

pub(crate) fn enable_cpu_features() {
    // As on x86; KMiri does not model the control registers that x86 sets up
    // next.
    cpu::extension::init();
}

unsafe extern "Rust" {
    /// Informs KernMiri to alloc `page_count` pages at `paddr`.
    ///
    /// Kernel should not allocate a page at the same address twice.
    /// If an address that has already been allocated is allocated again
    /// before being deallocated, KernMiri will treat it as UB.
    pub(crate) fn kern_miri_alloc_pages(paddr: usize, page_count: usize);

    /// Informs KernMiri to dealloc `page_count` pages at `paddr`.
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
    pub(crate) fn kern_miri_object_died_layout(
        ptr: *mut u8,
        size: usize,
        align: usize,
    ) -> *mut u8;

    /// Informs KernMiri to retype `page_count` pages at `paddr` to `page_type`.
    /// Each slot in the page has both size and alignment being `slot_size`.
    ///
    /// After retyping, the page will become a typed page,
    /// and the memory on the page will be converted into
    /// a contiguous series of slots of the same size.
    /// The kernel can only retype a page that has been allocated,
    /// and the same page cannot be retyped twice, otherwise,
    /// it will be considered UB.
    pub(crate) fn kern_miri_retype_pages(
        paddr: usize,
        page_count: usize,
        page_type: PageType,
        slot_size: usize,
    );

    /// Zero `page_count` of pages out. The first page starts at `paddr`.
    pub(crate) fn kern_miri_zero(paddr: usize, page_count: usize);

    pub(crate) fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize);

    /// Returns the number of CPUs of the machine.
    pub(crate) fn kern_miri_cpu_count() -> usize;

    /// Returns the hardware ID of the current CPU (`0..kern_miri_cpu_count()`).
    pub(crate) fn kern_miri_current_cpu() -> usize;

    /// Starts CPU `cpu`, which runs `func(arg)` on the stack that ends at
    /// `stack_end`. Everything the caller did before happens before the CPU's
    /// first step.
    pub(crate) fn kern_miri_start_cpu(
        cpu: usize,
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    );

    /// Copies the CPU-local section to the virtual address `dst`, as a byte copy
    /// would, but keeping each variable a separate object.
    pub(crate) fn kern_miri_copy_cpu_local_section(dst: *mut u8);

    fn miri_write_to_stdout(bytes: &[u8]);

    pub(crate) fn kern_miri_get_cpu_local_base() -> usize;

    pub(crate) fn kern_miri_set_cpu_local_base(base_vaddr: usize);

    /// Reads `size` (1, 2 or 4) bytes from the x86 I/O port `port` on
    /// KMiri's port bus.
    pub(crate) fn kern_miri_port_read(port: u16, size: usize) -> u32;

    /// Writes the low `size` (1, 2 or 4) bytes of `value` to the x86 I/O port
    /// `port` on KMiri's port bus.
    pub(crate) fn kern_miri_port_write(port: u16, size: usize, value: u32);

    /// Reads `size` (1, 2, 4 or 8) bytes of MMIO at `ptr`, zero-extended.
    ///
    /// RAM is read like any other memory. KernMiri models no device outside
    /// RAM, so there the bus floats and the read returns all ones.
    pub(crate) fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;

    /// Writes the low `size` (1, 2, 4 or 8) bytes of `value` to MMIO at `ptr`.
    ///
    /// RAM is written like any other memory. Outside RAM the write is dropped.
    pub(crate) fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);

    /// Returns a pointer to the `index`-th static in the linker section
    /// `name`, or null past the last one.
    pub(crate) fn kern_miri_link_section_item(
        name: *const u8,
        name_len: usize,
        index: usize,
    ) -> *const ();
}

/// The type of the typed page, used to inform miri which
/// type of typed page the current page should be retyped into.
#[repr(usize)]
#[derive(Clone, Copy)]
pub(crate) enum PageType {
    Slab = 1,
    PageTable = 2,
    Stack = 3,
    Interpreter = 4,
}

pub(crate) struct MiriStdout;

impl Write for MiriStdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        unsafe {
            miri_write_to_stdout(s.as_bytes());
        }
        Ok(())
    }
}

/// Prints the formatted arguments to the standard output.
pub fn _miri_print(args: Arguments) {
    MiriStdout.write_fmt(args).unwrap();
}

/// Copied from Rust std: <https://github.com/rust-lang/rust/blob/master/library/std/src/macros.rs>
#[macro_export]
macro_rules! miri_print {
    ($($arg:tt)*) => {{
        $crate::arch::miri::_miri_print(format_args!($($arg)*));
    }};
}

/// Inserts a TDX-specific code block.
///
/// The KMiri machine is an x86 machine without TDX, so this is the x86 macro
/// (`arch/x86/mod.rs`) with `::tdx_guest::tdx_is_enabled()` fixed to `false`:
/// the `else_block`, if any, is executed and the `if_block` never is. This is
/// what a native x86 kernel does when the `cvm_guest` feature is enabled but
/// TDX is not detected at runtime.
#[macro_export]
macro_rules! if_tdx_enabled {
    // Match when there is an else block
    ($if_block:block else $else_block:block) => {{ $else_block }};
    // Match when there is no else block
    ($if_block:block) => {{}};
}

pub use if_tdx_enabled;
