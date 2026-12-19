// SPDX-License-Identifier: MPL-2.0

use core::ops::Range;

use x86_64::{VirtAddr, instructions::tlb, structures::paging::PhysFrame};

#[path = "../../x86/mm/pat.rs"]
mod pat;
use ostd_pod::Pod;

use self::pat::{cache_policy_to_flags, flags_to_cache_policy};
use crate::mm::{
    PAGE_SIZE, Paddr, PagingConstsTrait, PagingLevel, PodOnce, Vaddr,
    page_prop::{PageFlags, PageProperty, PageTableFlags, PrivilegedPageFlags as PrivFlags},
    page_table::{PteScalar, PteTrait},
};

#[derive(Clone, Debug, Default)]
pub(crate) struct PagingConsts {}

impl PagingConstsTrait for PagingConsts {
    const BASE_PAGE_SIZE: usize = 4096;
    const NR_LEVELS: PagingLevel = 4;
    const ADDRESS_WIDTH: usize = 48;
    const VA_SIGN_EXT: bool = true;
    const HIGHEST_TRANSLATION_LEVEL: PagingLevel = 2;
    const PTE_SIZE: usize = size_of::<PageTableEntry>();
}

bitflags::bitflags! {
    /// Possible flags for a page table entry.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct PteFlags: usize {
        /// Specifies whether the mapped frame or page table is loaded in memory.
        const PRESENT =         1 << 0;
        /// Controls whether writes to the mapped frames are allowed.
        const WRITABLE =        1 << 1;
        /// Controls whether accesses from userspace (i.e. ring 3) are permitted.
        const USER =            1 << 2;
        /// If this bit is set, a “write-through” policy is used for the cache, else a “write-back”
        /// policy is used.
        const WRITE_THROUGH =   1 << 3;
        /// Disables caching for the pointed entry is cacheable.
        const NO_CACHE =        1 << 4;
        /// Whether this entry has been used for linear-address translation.
        const ACCESSED =        1 << 5;
        /// Whether the memory area represented by this entry is modified.
        const DIRTY =           1 << 6;
        /// In level 2 or 3 it indicates that it map to a huge page.
        /// In level 1, it is the PAT (page attribute table) bit.
        /// We use this bit in level 1, 2 and 3 to indicate that this entry is
        /// "valid". For levels above 3, `PRESENT` is used for "valid".
        const HUGE =            1 << 7;
        /// Indicates that the mapping is present in all address spaces, so it isn't flushed from
        /// the TLB on an address space switch.
        const GLOBAL =          1 << 8;
        /// TDX shared bit.
        #[cfg(feature = "cvm_guest")]
        const SHARED =          1 << 51;

        /// Ignored by the hardware. Free to use.
        const HIGH_IGN1 =       1 << 52;
        /// Ignored by the hardware. Free to use.
        const HIGH_IGN2 =       1 << 53;

        /// Forbid execute codes on the page. The NXE bits in EFER msr must be set.
        const NO_EXECUTE =      1 << 63;
    }
}

/// Flush any TLB entry that contains the map of the given virtual address.
///
/// This flush performs regardless of the global-page bit. So it can flush both global
/// and non-global entries.
pub(crate) fn tlb_flush_addr(vaddr: Vaddr) {
    // SAFETY: Dropping a cached translation does not affect memory safety.
    unsafe { kern_miri_tlb_flush_addr(vaddr) };
}

/// Flush any TLB entry that intersects with the given address range.
pub(crate) fn tlb_flush_addr_range(range: &Range<Vaddr>) {
    for vaddr in range.clone().step_by(PAGE_SIZE) {
        tlb_flush_addr(vaddr);
    }
}

/// Flush all TLB entries except for the global-page entries.
pub(crate) fn tlb_flush_all_excluding_global() {
    // SAFETY: Dropping cached translations does not affect memory safety.
    unsafe { kern_miri_tlb_flush_all(false) };
}

/// Flush all TLB entries, including global-page entries.
pub(crate) fn tlb_flush_all_including_global() {
    // SAFETY: Dropping cached translations does not affect memory safety.
    unsafe { kern_miri_tlb_flush_all(true) };
}

pub(crate) fn can_sync_dma() -> bool {
    true
}

/// # Safety
///
/// The caller must ensure that
///  - the virtual address range and DMA direction correspond correctly to a
///    DMA region;
///  - `can_sync_dma()` is `true`.
pub(crate) unsafe fn sync_dma_range(_range: Range<Vaddr>, _is_from_device: bool) {
    // The streaming DMA mapping in x86_64 is cache coherent, and does not
    // require synchronization.
    // Reference: <https://lwn.net/Articles/855328/>, <https://lwn.net/Articles/2265/>.
}

unsafe extern "Rust" {
    /// Tells KMiri that the kernel hands the `len` bytes at `ptr` to devices
    /// until `kern_miri_dma_unmap(ptr, len)`: to read (`direction` 0), to
    /// write (1) or both (2). KMiri reports a device that accesses RAM
    /// otherwise.
    fn kern_miri_dma_map(ptr: *const u8, len: usize, direction: usize);

    /// Tells KMiri that the kernel takes back what
    /// `kern_miri_dma_map(ptr, len, _)` handed to devices.
    fn kern_miri_dma_unmap(ptr: *const u8, len: usize);
}

/// Tells KMiri that devices may access the frames of `pa_range` from now on:
/// read them if `device_reads`, write them if `device_writes`.
///
/// Each frame is handed over on its own, as `iommu::map` maps each: a DMA
/// object can be split at a page boundary and its parts dropped apart.
pub(crate) fn dma_handed_over(pa_range: &Range<Paddr>, device_reads: bool, device_writes: bool) {
    let direction = match (device_reads, device_writes) {
        (true, false) => 0,
        (false, true) => 1,
        _ => 2,
    };
    for paddr in pa_range.clone().step_by(PAGE_SIZE) {
        let ptr = crate::mm::paddr_to_vaddr(paddr) as *const u8;
        // SAFETY: KMiri records the range and accesses nothing.
        unsafe { kern_miri_dma_map(ptr, PAGE_SIZE, direction) };
    }
}

/// Tells KMiri that devices may no longer access the frames of `pa_range`,
/// which [`dma_handed_over`] handed to them.
pub(crate) fn dma_taken_back(pa_range: &Range<Paddr>) {
    for paddr in pa_range.clone().step_by(PAGE_SIZE) {
        let ptr = crate::mm::paddr_to_vaddr(paddr) as *const u8;
        // SAFETY: KMiri drops its record of the range and accesses nothing.
        unsafe { kern_miri_dma_unmap(ptr, PAGE_SIZE) };
    }
}

unsafe extern "Rust" {
    /// Activates the page table with the root physical address `root_paddr`
    /// as the currently used page table. When `miri` performs this operation,
    /// it will recursively traverse the page table nodes starting from `root_paddr`.
    /// If any intermediate node points to a page that does not have
    /// the expected page state for a page table node, it will be treated as UB.
    fn kern_miri_set_root_page_table(root_paddr: Paddr);

    /// Obtains the root_paddr of the currently active page table.
    fn kern_miri_get_root_page_table() -> Paddr;

    /// Drops what the TLB of the current CPU holds for the page at `vaddr`,
    /// like `invlpg`.
    fn kern_miri_tlb_flush_addr(vaddr: Vaddr);

    /// Drops what the TLB of the current CPU holds; the entries of global
    /// pages only with `global`.
    fn kern_miri_tlb_flush_all(global: bool);
}

/// Activates the given root-level page table.
///
/// The cache policy of the root page table node is controlled by `root_pt_cache`.
///
/// # Safety
///
/// Changing the root-level page table is unsafe, because it's possible to violate memory safety by
/// changing the page mapping.
pub(crate) unsafe fn activate_page_table(root_paddr: Paddr) {
    kern_miri_set_root_page_table(root_paddr);
    // On x86, writing CR3 also flushes the TLB entries that are not global.
    kern_miri_tlb_flush_all(false);
}

pub(crate) fn current_page_table_paddr() -> Paddr {
    unsafe { kern_miri_get_root_page_table() }
}

#[derive(Debug, Clone, Copy, Pod)]
#[repr(C)]
pub(crate) struct PageTableEntry(usize);

/// Parses a bit-flag bits `val` in the representation of `from` to `to` in bits.
macro_rules! parse_flags {
    ($val:expr, $from:expr, $to:expr) => {
        (($val as usize & $from.bits() as usize) >> $from.bits().ilog2() << $to.bits().ilog2())
    };
}

impl PageTableEntry {
    cfg_select! {
        feature = "cvm_guest" => {
            const PHYS_ADDR_MASK_LVL1: usize = 0x7_ffff_ffff_f000;
            const PHYS_ADDR_MASK_LVL2: usize = 0x7_ffff_ffe0_0000;
            const PHYS_ADDR_MASK_LVL3: usize = 0x7_ffff_c000_0000;
        }
        _ => {
            const PHYS_ADDR_MASK_LVL1: usize = 0xf_ffff_ffff_f000;
            const PHYS_ADDR_MASK_LVL2: usize = 0xf_ffff_ffe0_0000;
            const PHYS_ADDR_MASK_LVL3: usize = 0xf_ffff_c000_0000;
        }
    }

    const CHILD_PT_ADDR_MASK: usize = Self::PHYS_ADDR_MASK_LVL1;

    fn pa_mask_at_level(level: PagingLevel) -> usize {
        match level {
            1 => Self::PHYS_ADDR_MASK_LVL1,
            2 => Self::PHYS_ADDR_MASK_LVL2,
            3 => Self::PHYS_ADDR_MASK_LVL3,
            _ => panic!("invalid level {} for page entry", level),
        }
    }

    fn is_present(&self) -> bool {
        // For PT child, `PRESENT` should be set; for huge page, `HUGE` should
        // be set; for the leaf child page, `PAT`, which is the same bit as
        // the `HUGE` bit in upper levels, should be set.
        self.0 & PteFlags::PRESENT.bits() != 0 || self.0 & PteFlags::HUGE.bits() != 0
    }

    fn prop(&self) -> PageProperty {
        let flags = parse_flags!(self.0, PteFlags::PRESENT, PageFlags::R)
            | parse_flags!(self.0, PteFlags::WRITABLE, PageFlags::W)
            | parse_flags!(!self.0, PteFlags::NO_EXECUTE, PageFlags::X)
            | parse_flags!(self.0, PteFlags::ACCESSED, PageFlags::ACCESSED)
            | parse_flags!(self.0, PteFlags::DIRTY, PageFlags::DIRTY)
            | parse_flags!(self.0, PteFlags::HIGH_IGN2, PageFlags::AVAIL2);

        let priv_flags = parse_flags!(self.0, PteFlags::USER, PrivFlags::USER)
            | parse_flags!(self.0, PteFlags::GLOBAL, PrivFlags::GLOBAL)
            | parse_flags!(self.0, PteFlags::HIGH_IGN1, PrivFlags::AVAIL1);

        #[cfg(feature = "cvm_guest")]
        let priv_flags = priv_flags | parse_flags!(self.0, PteFlags::SHARED, PrivFlags::SHARED);

        // Determine cache policy from PCD, PWT bits.
        let cache = flags_to_cache_policy(PteFlags::from_bits_truncate(self.0));

        PageProperty {
            flags: PageFlags::from_bits(flags as u8).unwrap(),
            cache,
            priv_flags: PrivFlags::from_bits(priv_flags as u8).unwrap(),
        }
    }

    fn pt_flags(&self) -> PageTableFlags {
        let bits = PageTableFlags::empty().bits() as usize
            | parse_flags!(self.0, PteFlags::HIGH_IGN1, PageTableFlags::AVAIL1)
            | parse_flags!(self.0, PteFlags::HIGH_IGN2, PageTableFlags::AVAIL2);
        PageTableFlags::from_bits(bits as u8).unwrap()
    }

    fn new_page(paddr: Paddr, level: PagingLevel, prop: PageProperty) -> Self {
        let mut flags = PteFlags::HUGE.bits();

        flags |= parse_flags!(prop.flags.bits(), PageFlags::R, PteFlags::PRESENT)
            | parse_flags!(prop.flags.bits(), PageFlags::W, PteFlags::WRITABLE)
            | parse_flags!(!prop.flags.bits(), PageFlags::X, PteFlags::NO_EXECUTE)
            | parse_flags!(prop.flags.bits(), PageFlags::ACCESSED, PteFlags::ACCESSED)
            | parse_flags!(prop.flags.bits(), PageFlags::DIRTY, PteFlags::DIRTY)
            | parse_flags!(
                prop.priv_flags.bits(),
                PrivFlags::AVAIL1,
                PteFlags::HIGH_IGN1
            )
            | parse_flags!(prop.flags.bits(), PageFlags::AVAIL2, PteFlags::HIGH_IGN2)
            | parse_flags!(prop.priv_flags.bits(), PrivFlags::USER, PteFlags::USER)
            | parse_flags!(prop.priv_flags.bits(), PrivFlags::GLOBAL, PteFlags::GLOBAL);
        #[cfg(feature = "cvm_guest")]
        {
            flags |= parse_flags!(prop.priv_flags.bits(), PrivFlags::SHARED, PteFlags::SHARED);
        }

        flags |= cache_policy_to_flags(prop.cache).bits();

        assert_eq!(
            paddr & !Self::pa_mask_at_level(level),
            0,
            "page physical address contains invalid bits"
        );
        Self(paddr | flags)
    }

    fn new_pt(paddr: Paddr, flags: PageTableFlags) -> Self {
        // In x86 if it's an intermediate PTE, it's better to have the same permissions
        // as the most permissive child (to reduce hardware page walk accesses). But we
        // don't have a mechanism to keep it generic across architectures, thus just
        // setting it to be the most permissive.
        let flags = PteFlags::PRESENT.bits()
            | PteFlags::WRITABLE.bits()
            | PteFlags::USER.bits()
            | parse_flags!(flags.bits(), PageTableFlags::AVAIL1, PteFlags::HIGH_IGN1)
            | parse_flags!(flags.bits(), PageTableFlags::AVAIL2, PteFlags::HIGH_IGN2);

        assert_eq!(
            paddr & !Self::CHILD_PT_ADDR_MASK,
            0,
            "page table physical address contains invalid bits"
        );
        Self(paddr | flags)
    }
}

impl PodOnce for PageTableEntry {}

/// SAFETY: The implementation is safe because:
///  - `from_usize` and `into_usize` are not overridden;
///  - `from_repr` and `repr` are correctly implemented;
///  - a zeroed PTE represents an absent entry.
unsafe impl PteTrait for PageTableEntry {
    fn from_repr(repr: &PteScalar, level: PagingLevel) -> Self {
        match repr {
            PteScalar::Absent => PageTableEntry(0),
            PteScalar::PageTable(paddr, flags) => Self::new_pt(*paddr, *flags),
            PteScalar::Mapped(paddr, prop) => Self::new_page(*paddr, level, *prop),
        }
    }

    fn to_repr(&self, level: PagingLevel) -> PteScalar {
        if !self.is_present() {
            return PteScalar::Absent;
        }

        if self.0 & PteFlags::HUGE.bits() != 0 {
            let paddr = self.0 & Self::pa_mask_at_level(level);
            PteScalar::Mapped(paddr, self.prop())
        } else {
            let paddr = self.0 & Self::CHILD_PT_ADDR_MASK;
            PteScalar::PageTable(paddr, self.pt_flags())
        }
    }
}

// The fallible routines of `ostd/src/arch/x86/mm/*.S` translated to Rust.
//
// Natively each routine has an instruction that may page-fault (a user page
// not mapped yet, or a read-only one being written) and registers it in the
// exception table with the instruction to resume at if the fault cannot be
// resolved. The CPU delivers the fault to `trap_handler`, whose page fault
// handler either maps the page and returns to the faulting instruction, which
// runs again, or moves the trap frame's instruction pointer to the recovery
// instruction. Here the access is a KMiri access that stops at the fault
// (the primitives below, given a place to describe it), the fault is
// delivered by `raise_page_fault` as the CPU would, and the routine goes on
// wherever the trap frame says.

unsafe extern "Rust" {
    /// Copies `len` bytes from `src` to `dst` up to the first byte whose read
    /// or write page-faults. Returns the number of bytes copied and describes
    /// the fault in `fault` (see [`PageFault`]).
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;

    /// Sets bytes to `value` up to the first byte whose write page-faults.
    /// Returns the number of bytes set and describes the fault in `fault`.
    fn kern_miri_fill(dst: *mut u8, value: u8, len: usize, fault: *mut [usize; 2]) -> usize;

    /// Atomically loads the `u32` at `ptr`, as one step of the machine, unless
    /// the read page-faults (then the value is meaningless). Describes the fault
    /// in `fault`.
    fn kern_miri_atomic_load_u32(ptr: *const u32, fault: *mut [usize; 2]) -> u32;

    /// Atomically compares the `u32` at `ptr` with `old_val` and, if they are
    /// equal, replaces it with `new_val`, as one step of the machine, unless the
    /// access page-faults; it writes, also when the values differ, as
    /// `lock cmpxchg` does. Returns the value read and describes the fault in
    /// `fault`.
    fn kern_miri_atomic_cmpxchg_u32(
        ptr: *mut u32,
        old_val: u32,
        new_val: u32,
        fault: *mut [usize; 2],
    ) -> u32;
}

/// A page fault as the primitives above describe it: the faulting
/// address, then flags that are 0 for no fault, else have bit 0 set, bit 1 if
/// the page was present and bit 2 if the access wrote.
struct PageFault([usize; 2]);

impl PageFault {
    const fn none() -> Self {
        Self([0; 2])
    }

    /// Delivers the fault, if there is one, to `trap_handler` as raised by the
    /// instruction at `ip`. Returns where the instruction pointer is afterwards:
    /// still `ip` if there was no fault or it was resolved, else the recovery
    /// instruction from the exception table.
    fn raise_at(&self, ip: Vaddr) -> Vaddr {
        let [addr, flags] = self.0;
        if flags == 0 {
            return ip;
        }
        // The x86 page fault error code: P (bit 0) for a protection violation,
        // W/R (bit 1) for a write; U/S (bit 2) is clear, as the kernel made the
        // access.
        let error_code = ((flags >> 1) & 1) | (((flags >> 2) & 1) << 1);
        crate::arch::trap::raise_page_fault(ip, addr, error_code)
    }
}

/// The instructions that may fault and their recovery instructions, standing
/// for the labels of the assembly routines. KMiri runs no machine code, so they
/// get addresses of their own, in the non-canonical hole of x86-64 address
/// space, which no instruction can be at.
mod label {
    use crate::mm::Vaddr;

    const BASE: Vaddr = 0x0000_8000_0000_0000;
    pub(super) const MEMCPY_MOVE: Vaddr = BASE;
    pub(super) const MEMCPY_EXIT: Vaddr = BASE + 1;
    pub(super) const MEMSET_SET: Vaddr = BASE + 2;
    pub(super) const MEMSET_EXIT: Vaddr = BASE + 3;
    pub(super) const LOAD: Vaddr = BASE + 4;
    pub(super) const LOAD_FAULT: Vaddr = BASE + 5;
    pub(super) const CMPXCHG: Vaddr = BASE + 6;
    pub(super) const CMPXCHG_FAULT: Vaddr = BASE + 7;

    // The exception table entries of the routines, as their `.pushsection
    // .ex_table` blocks emit them: the faulting instruction, then the recovery
    // instruction (`crate::mm::fault::ex_table`).
    #[used]
    #[unsafe(link_section = ".ex_table")]
    static MEMCPY: [Vaddr; 2] = [MEMCPY_MOVE, MEMCPY_EXIT];
    #[used]
    #[unsafe(link_section = ".ex_table")]
    static MEMSET: [Vaddr; 2] = [MEMSET_SET, MEMSET_EXIT];
    #[used]
    #[unsafe(link_section = ".ex_table")]
    static ATOMIC_LOAD: [Vaddr; 2] = [LOAD, LOAD_FAULT];
    #[used]
    #[unsafe(link_section = ".ex_table")]
    static ATOMIC_CMPXCHG: [Vaddr; 2] = [CMPXCHG, CMPXCHG_FAULT];
}

/// Copies `size` bytes from `src` to `dst` and returns the number of bytes that
/// failed to copy, as `ostd/src/arch/x86/mm/memcpy_fallible.S` does.
pub(crate) fn __memcpy_fallible(dst: *mut u8, src: *const u8, size: usize) -> usize {
    // `rcx` counts the bytes left; `rep movsb` moves `dst` and `src` along.
    let (mut dst, mut src, mut rcx) = (dst, src, size);
    // .move: rep movsb
    while rcx > 0 {
        let mut fault = PageFault::none();
        // SAFETY: The caller guarantees that the ranges are valid for the copy,
        // as for the native version; a byte that is not mapped faults.
        let done = unsafe { kern_miri_copy(dst, src, rcx, &mut fault.0) };
        (dst, src, rcx) = (dst.wrapping_add(done), src.wrapping_add(done), rcx - done);
        if fault.raise_at(label::MEMCPY_MOVE) == label::MEMCPY_EXIT {
            break;
        }
    }
    // .memcpy_exit: mov rax, rcx
    rcx
}

/// Sets `size` bytes at `dst` to `value` and returns the number of bytes that
/// failed to set, as `ostd/src/arch/x86/mm/memset_fallible.S` does.
pub(crate) fn __memset_fallible(dst: *mut u8, value: u8, size: usize) -> usize {
    let (mut dst, mut rcx) = (dst, size);
    // .set: rep stosb
    while rcx > 0 {
        let mut fault = PageFault::none();
        // SAFETY: The caller guarantees that the range is valid for writes, as for
        // the native version; a byte that is not mapped faults.
        let done = unsafe { kern_miri_fill(dst, value, rcx, &mut fault.0) };
        (dst, rcx) = (dst.wrapping_add(done), rcx - done);
        if fault.raise_at(label::MEMSET_SET) == label::MEMSET_EXIT {
            break;
        }
    }
    // .memset_exit: mov rax, rcx
    rcx
}

/// Sets `count` bytes at `dst` to `val`, as `core::ptr::write_bytes` does. It
/// also reaches a frame that is not Rust memory yet (one fresh from the frame
/// allocator), which a Rust write cannot under KMiri.
///
/// # Safety
///
/// The range must be valid for writes, as for `core::ptr::write_bytes`.
pub(crate) unsafe fn write_bytes(dst: *mut u8, val: u8, count: usize) {
    // SAFETY: The caller guarantees that the range is valid for writes. With
    // no place to describe a fault, none may happen.
    unsafe { kern_miri_fill(dst, val, count, core::ptr::null_mut()) };
}

/// Atomically loads a `u32` from `ptr` and zero-extends it, or returns `!0` if
/// the load faults and the fault cannot be resolved, as
/// `ostd/src/arch/x86/mm/atomic_load_fallible.S` does.
pub(crate) fn __atomic_load_fallible(ptr: *const u32) -> u64 {
    loop {
        let mut fault = PageFault::none();
        // .load: mov eax, [rdi]
        // SAFETY: The caller guarantees that `ptr` is valid for reads, as for the
        // native version; a page that is not mapped faults.
        let value = unsafe { kern_miri_atomic_load_u32(ptr, &mut fault.0) };
        match fault.raise_at(label::LOAD) {
            // .load_fault: mov rax, -1
            label::LOAD_FAULT => return !0,
            _ if fault.0[1] == 0 => return value as u64,
            // Resolved: the instruction runs again.
            _ => {}
        }
    }
}

/// Atomically compares and exchanges the `u32` at `ptr` and returns the old
/// value zero-extended, or `!0` if the access faults and the fault cannot be
/// resolved, as `ostd/src/arch/x86/mm/atomic_cmpxchg_fallible.S` does.
pub(crate) fn __atomic_cmpxchg_fallible(ptr: *mut u32, old_val: u32, new_val: u32) -> u64 {
    loop {
        let mut fault = PageFault::none();
        // .cmpxchg: lock; cmpxchg [rdi], edx
        // SAFETY: The caller guarantees that `ptr` is valid for reads and writes,
        // as for the native version; a page that is not mapped faults.
        let value = unsafe { kern_miri_atomic_cmpxchg_u32(ptr, old_val, new_val, &mut fault.0) };
        match fault.raise_at(label::CMPXCHG) {
            // .cmpxchg_fault: mov rax, -1
            label::CMPXCHG_FAULT => return !0,
            _ if fault.0[1] == 0 => return value as u64,
            _ => {}
        }
    }
}
