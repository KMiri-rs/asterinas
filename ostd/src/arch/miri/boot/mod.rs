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

/// What KMiri tells the kernel when it starts it (KMiri's `src/mirch/boot_info.rs`).
/// It is valid and unchanged for good.
#[repr(C)]
pub(in crate::arch) struct BootInfo {
    version: usize,
    size: usize,
    pub(in crate::arch) cpus: usize,
    /// Bit 0: the devices see memory through address translation.
    pub(in crate::arch) flags: usize,
    memory: *const [usize; 3],
    memory_len: usize,
    devices: *const [usize; 3],
    devices_len: usize,
    cmdline: *const u8,
    cmdline_len: usize,
    pub(in crate::arch) initrd: usize,
    pub(in crate::arch) initrd_len: usize,
    console: *mut u8,
    root_page_table: usize,
}

// SAFETY: It does not change.
unsafe impl Send for BootInfo {}
unsafe impl Sync for BootInfo {}

static BOOT_INFO: spin::Once<&'static BootInfo> = spin::Once::new();

impl BootInfo {
    /// Keeps what follows the null pointer at the end of the arguments of `miri_start`.
    ///
    /// # Safety
    ///
    /// They are the arguments of `miri_start`.
    unsafe fn init(argc: isize, argv: *const *const u8) {
        // SAFETY: KMiri puts the pointer there.
        let info = unsafe { &*(*argv.offset(argc + 1)).cast::<BootInfo>() };
        assert_eq!(info.version, 1, "boot information of another KMiri");
        BOOT_INFO.call_once(|| info);
    }

    pub(in crate::arch) fn get() -> &'static Self {
        BOOT_INFO.get().unwrap()
    }

    /// The memory map: physical address, length and kind (1 usable, 2 reserved).
    pub(in crate::arch) fn memory(&self) -> &'static [[usize; 3]] {
        // SAFETY: The table says so.
        unsafe { core::slice::from_raw_parts(self.memory, self.memory_len) }
    }

    /// The devices: physical address and length of the registers, interrupt line.
    pub(in crate::arch) fn devices(&self) -> &'static [[usize; 3]] {
        // SAFETY: The table says so.
        unsafe { core::slice::from_raw_parts(self.devices, self.devices_len) }
    }

    /// Shows `bytes` on the console, a UART that is always ready. Nothing before the entry
    /// has kept the boot information.
    pub(in crate::arch) fn print(bytes: &[u8]) {
        let Some(info) = BOOT_INFO.get() else { return };
        for &byte in bytes {
            // SAFETY: It is the transmit register.
            unsafe { info.console.write_volatile(byte) };
        }
    }

    /// The command line, empty without one.
    pub(in crate::arch) fn cmdline(&self) -> &'static [u8] {
        if self.cmdline.is_null() {
            return &[];
        }
        // SAFETY: The table says so.
        unsafe { core::slice::from_raw_parts(self.cmdline, self.cmdline_len) }
    }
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
    let info = BootInfo::get();
    info.devices().iter().map(|&[base, size, line]| MmioDevice {
        base,
        size,
        irq_line: line as u32,
        has_dma_translation: info.flags & 1 != 0,
    })
}

fn parse_bootloader_name() -> &'static str {
    "Unknown"
}

fn parse_kernel_commandline() -> &'static str {
    core::str::from_utf8(BootInfo::get().cmdline()).unwrap()
}

fn parse_initramfs() -> Option<&'static [u8]> {
    let (paddr, len) = (BootInfo::get().initrd, BootInfo::get().initrd_len);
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

    for &[base, len, kind] in BootInfo::get().memory() {
        if len == 0 {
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
pub fn miri_boot(argc: isize, argv: *const *const u8) {
    use crate::boot::{EARLY_INFO, EarlyBootInfo};

    unsafe extern "C" {
        fn __cpu_local_start();
    }

    // The CPU-local storage of the BSP is the `.cpu_local` section itself.
    //
    // SAFETY: No CPU-local variable has been accessed.
    unsafe { crate::arch::cpu::local::set_base(__cpu_local_start as *const () as u64) };

    // SAFETY: `miri_start` passes its arguments on.
    unsafe { BootInfo::init(argc, argv) };
    crate::arch::mm::init_root(0, BootInfo::get().root_page_table);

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
