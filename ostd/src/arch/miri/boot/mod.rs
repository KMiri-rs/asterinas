// SPDX-License-Identifier: MPL-2.0

//! The KMiri boot module defines the entrypoints of Asterinas.

pub(crate) mod smp;

use crate::{
    boot::{
        BootloaderAcpiArg, BootloaderFramebufferArg,
        memory_region::{MemoryRegion, MemoryRegionArray, MemoryRegionType},
    },
    mm::{Paddr, paddr_to_vaddr},
};

unsafe extern "Rust" {
    /// Returns the physical address of the kernel command line that the boot
    /// loader put in memory (a NUL byte ends it), or 0 if there is none; its
    /// length without the NUL goes to `len`.
    fn kern_miri_cmdline(len: *mut usize) -> usize;

    /// Returns the physical address of the initial RAM disk that the boot
    /// loader put in memory, or 0 if there is none; its length goes to `len`.
    fn kern_miri_initrd(len: *mut usize) -> usize;

    /// Returns the number of entries in the memory map of the machine.
    fn kern_miri_memory_map_len() -> usize;

    /// Reads the `index`-th entry of the memory map (`kind`: 1 for usable
    /// memory, 2 for reserved memory). Returns `false` if there is none.
    fn kern_miri_memory_map_entry(
        index: usize,
        base: *mut usize,
        len: *mut usize,
        kind: *mut u32,
    ) -> bool;

    /// Reads the `index`-th device of the machine: the physical address and
    /// the length of its registers, and its interrupt line. Bit 0 of `flags`
    /// tells whether its accesses to memory go through address translation.
    /// Returns `false` if there is none, and leaves the outputs unwritten.
    fn kern_miri_device_entry(
        index: usize,
        base: *mut usize,
        len: *mut usize,
        line: *mut u32,
        flags: *mut u32,
    ) -> bool;
}

/// A device of the machine, whose registers are laid out as VIRTIO over MMIO
/// specifies.
#[derive(Clone, Copy, Debug)]
pub struct MmioDevice {
    /// The physical address of the registers.
    pub base: Paddr,
    /// The size of the register window in bytes.
    pub size: usize,
    /// The interrupt line to which the device is connected.
    pub irq_line: u32,
    /// Whether the accesses of the device to memory go through address
    /// translation.
    pub(in crate::arch) has_dma_translation: bool,
}

/// Returns the devices of the machine.
pub fn mmio_devices() -> impl Iterator<Item = MmioDevice> {
    (0..).map_while(|index| {
        let (mut base, mut size, mut irq_line, mut flags) = (0, 0, 0, 0);
        // SAFETY: The outputs are valid for writes.
        let exists = unsafe {
            kern_miri_device_entry(index, &mut base, &mut size, &mut irq_line, &mut flags)
        };
        exists.then_some(MmioDevice {
            base,
            size,
            irq_line,
            has_dma_translation: flags & 1 != 0,
        })
    })
}

fn parse_bootloader_name() -> &'static str {
    "Unknown"
}

fn parse_kernel_commandline() -> &'static str {
    let mut len = 0;
    // SAFETY: `len` is valid for writes.
    let paddr = unsafe { kern_miri_cmdline(&mut len) };
    if paddr == 0 {
        return "";
    }

    // SAFETY: The boot loader put the command line in reserved memory, which
    // nothing else uses, so it will live as an immutable reference for `'static`.
    let bytes = unsafe { core::slice::from_raw_parts(paddr_to_vaddr(paddr) as *const u8, len) };
    core::str::from_utf8(bytes).unwrap()
}

fn parse_initramfs() -> Option<&'static [u8]> {
    let mut len = 0;
    // SAFETY: `len` is valid for writes.
    let paddr = unsafe { kern_miri_initrd(&mut len) };
    if paddr == 0 {
        return None;
    }

    // SAFETY: The boot loader put the initramfs in reserved memory, which
    // nothing else uses, so it will live as an immutable reference for `'static`.
    Some(unsafe { core::slice::from_raw_parts(paddr_to_vaddr(paddr) as *const u8, len) })
}

fn parse_framebuffer_info() -> Option<BootloaderFramebufferArg> {
    None
}

fn parse_memory_regions() -> MemoryRegionArray {
    let mut regions = MemoryRegionArray::new();

    // SAFETY: Reading the length of the memory map has no side effects.
    let num_entries = unsafe { kern_miri_memory_map_len() };
    for index in 0..num_entries {
        let (mut base, mut len, mut kind) = (0, 0, 0);
        // SAFETY: The outputs are valid for writes.
        let exists = unsafe { kern_miri_memory_map_entry(index, &mut base, &mut len, &mut kind) };
        if !exists || len == 0 {
            continue;
        }

        let typ = match kind {
            1 => MemoryRegionType::Usable,
            2 => MemoryRegionType::Reserved,
            _ => MemoryRegionType::Unknown,
        };
        regions.push(MemoryRegion::new(base, len, typ)).unwrap();
    }

    // Add the kernel region.
    regions.push(MemoryRegion::kernel()).unwrap();

    regions.into_non_overlapping()
}

/// The entry point of the Rust code portion of Asterinas.
///
/// The `main` that OSDK generates for KMiri calls this on the BSP.
// SAFETY: The name does not collide with other symbols.
#[unsafe(no_mangle)]
pub fn miri_boot() {
    use crate::boot::{EARLY_INFO, EarlyBootInfo};

    unsafe extern "C" {
        fn __cpu_local_start();
    }

    // The CPU-local storage of the BSP is the `.cpu_local` section itself.
    //
    // SAFETY: No CPU-local variable has been accessed.
    unsafe { crate::arch::cpu::local::set_base(__cpu_local_start as *const () as u64) };

    EARLY_INFO.call_once(|| EarlyBootInfo {
        bootloader_name: parse_bootloader_name(),
        kernel_cmdline: parse_kernel_commandline(),
        initramfs: parse_initramfs(),
        acpi_arg: BootloaderAcpiArg::NotProvided,
        framebuffer_arg: parse_framebuffer_info(),
        memory_regions: parse_memory_regions(),
    });

    unsafe extern "Rust" {
        // Defined by `ostd::main` or the test runner.
        fn __ostd_main();
    }

    // SAFETY: The function is called only once on the BSP.
    unsafe { crate::init() };

    // SAFETY: This external function is safe to call.
    unsafe { __ostd_main() };
}
