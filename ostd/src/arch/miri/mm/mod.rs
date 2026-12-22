// SPDX-License-Identifier: MPL-2.0

mod util;

use core::{
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(crate) use util::{
    __atomic_cmpxchg_fallible, __atomic_load_fallible, __memcpy_fallible, __memset_fallible,
    write_bytes,
};

use crate::mm::{
    Daddr, PAGE_SIZE, Paddr, PagingConstsTrait, PagingLevel, PodOnce, Vaddr, paddr_to_vaddr,
    page_prop::{
        CachePolicy, PageFlags, PageProperty, PageTableFlags, PrivilegedPageFlags as PrivFlags,
    },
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
    ///
    /// KMiri walks the page tables, so it defines what the bits mean. The ones
    /// documented as ignored are free to use.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct PteFlags: usize {
        /// Specifies whether the mapped frame or page table is loaded in memory.
        const PRESENT =         1 << 0;
        /// Controls whether writes to the mapped frames are allowed.
        const WRITABLE =        1 << 1;
        /// Controls whether accesses from userspace are permitted.
        const USER =            1 << 2;
        /// Ignored. Together with `NO_CACHE`, it records the cache policy.
        const WRITE_THROUGH =   1 << 3;
        /// Ignored. Together with `WRITE_THROUGH`, it records the cache policy.
        const NO_CACHE =        1 << 4;
        /// Whether this entry has been used for address translation.
        const ACCESSED =        1 << 5;
        /// Whether the memory area represented by this entry is modified.
        const DIRTY =           1 << 6;
        /// In level 2 or 3 it indicates that it map to a huge page.
        /// In level 1, it is ignored.
        /// We use this bit in level 1, 2 and 3 to indicate that this entry is
        /// "valid". For levels above 3, `PRESENT` is used for "valid".
        const HUGE =            1 << 7;
        /// Indicates that the mapping is present in all address spaces, so it isn't flushed from
        /// the TLB on an address space switch.
        const GLOBAL =          1 << 8;

        /// Ignored. Free to use.
        const HIGH_IGN1 =       1 << 52;
        /// Ignored. Free to use.
        const HIGH_IGN2 =       1 << 53;

        /// Forbid execute codes on the page.
        const NO_EXECUTE =      1 << 63;
    }
}

unsafe extern "Rust" {
    /// Activates the page table with the root physical address `root_paddr`
    /// as the currently used page table. When KMiri performs this operation,
    /// it will recursively traverse the page table nodes starting from `root_paddr`.
    /// If any intermediate node points to a page that does not have
    /// the expected page state for a page table node, it will be treated as UB.
    fn kern_miri_set_root_page_table(root_paddr: Paddr);

    /// Drops what the TLB of the current CPU holds for the page at `vaddr`.
    fn kern_miri_tlb_flush_addr(vaddr: Vaddr);

    /// Drops what the TLB of the current CPU holds; the entries of global
    /// pages only with `global`.
    fn kern_miri_tlb_flush_all(global: bool);

    /// Tells KMiri that the kernel hands the `len` bytes at `ptr` to devices
    /// until `kern_miri_dma_unmap(daddr, len)`, which reach them at the device
    /// address `daddr`: to read (`dir` 0), to write (1) or both (2). KMiri
    /// reports a device that accesses memory otherwise.
    ///
    /// Without address translation, `daddr` is the physical address.
    fn kern_miri_dma_map(daddr: usize, ptr: *mut u8, len: usize, dir: usize);

    /// Tells KMiri that the kernel takes back what
    /// `kern_miri_dma_map(daddr, _, len, _)` handed to devices.
    fn kern_miri_dma_unmap(daddr: usize, len: usize);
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
    // The devices of KMiri's machine access the same memory as the CPUs do.
}

/// Tells KMiri that devices may access the frames of `pa_range` from now on:
/// read them if `device_reads`, write them if `device_writes`.
///
/// `map_daddr` is the device address at which the range starts, or `None` if
/// it is the physical address.
///
/// Each frame is handed over on its own, as `iommu::map` maps each: a DMA
/// object can be split at a page boundary and its parts dropped apart.
pub(crate) fn dma_handed_over(
    pa_range: &Range<Paddr>,
    map_daddr: Option<Daddr>,
    device_reads: bool,
    device_writes: bool,
) {
    let dir = match (device_reads, device_writes) {
        (true, false) => 0,
        (false, true) => 1,
        _ => 2,
    };
    let daddr = map_daddr.unwrap_or(pa_range.start as Daddr);
    for offset in (0..pa_range.len()).step_by(PAGE_SIZE) {
        let ptr = paddr_to_vaddr(pa_range.start + offset) as *mut u8;
        // SAFETY: KMiri records the range and accesses nothing.
        unsafe { kern_miri_dma_map(daddr + offset, ptr, PAGE_SIZE, dir) };
    }
}

/// Tells KMiri that devices may no longer access the frames of `pa_range`,
/// which [`dma_handed_over`] handed to them at `map_daddr`.
pub(crate) fn dma_taken_back(pa_range: &Range<Paddr>, map_daddr: Option<Daddr>) {
    let daddr = map_daddr.unwrap_or(pa_range.start as Daddr);
    for offset in (0..pa_range.len()).step_by(PAGE_SIZE) {
        // SAFETY: KMiri drops its record of the range and accesses nothing.
        unsafe { kern_miri_dma_unmap(daddr + offset, PAGE_SIZE) };
    }
}

#[derive(Clone, Copy, Debug, Default, Pod)]
#[repr(C)]
pub(crate) struct PageTableEntry(usize);

/// The root page table of each CPU, which other platforms read back from a register.
static ROOTS: [AtomicUsize; crate::arch::cpu::local::MAX_NUM_CPUS] =
    [const { AtomicUsize::new(0) }; crate::arch::cpu::local::MAX_NUM_CPUS];

/// Notes that the CPU `cpu` starts with the root page table at `root_paddr`.
pub(in crate::arch) fn init_root(cpu: usize, root_paddr: Paddr) {
    ROOTS[cpu].store(root_paddr, Ordering::Relaxed);
}

/// Activates the given root-level page table.
///
/// The TLB entries of the previous page table are flushed, except for the
/// global-page entries.
///
/// # Safety
///
/// Changing the root-level page table is unsafe, because it's possible to violate memory safety by
/// changing the page mapping.
pub(crate) unsafe fn activate_page_table(root_paddr: Paddr) {
    // An interrupt handler must not see `ROOTS` and the CPU disagree.
    let irq_enabled = crate::arch::irq::is_local_enabled();
    crate::arch::irq::disable_local();
    // SAFETY: The caller upholds the safety requirements.
    unsafe { kern_miri_set_root_page_table(root_paddr) };
    ROOTS[crate::arch::cpu::current_cpu()].store(root_paddr, Ordering::Relaxed);
    if irq_enabled {
        crate::arch::irq::enable_local();
    }
    tlb_flush_all_excluding_global();
}

pub(crate) fn current_page_table_paddr() -> Paddr {
    ROOTS[crate::arch::cpu::current_cpu()].load(Ordering::Relaxed)
}

/// Parses a bit-flag bits `val` in the representation of `from` to `to` in bits.
macro_rules! parse_flags {
    ($val:expr, $from:expr, $to:expr) => {
        (($val as usize & $from.bits() as usize) >> $from.bits().ilog2() << $to.bits().ilog2())
    };
}

const fn flags_to_cache_policy(flags: PteFlags) -> CachePolicy {
    match (
        flags.contains(PteFlags::NO_CACHE),
        flags.contains(PteFlags::WRITE_THROUGH),
    ) {
        (false, false) => CachePolicy::Writeback,
        (false, true) => CachePolicy::Writethrough,
        (true, false) => CachePolicy::WriteCombining,
        (true, true) => CachePolicy::Uncacheable,
    }
}

const fn cache_policy_to_flags(cache_policy: CachePolicy) -> PteFlags {
    match cache_policy {
        CachePolicy::Writeback => PteFlags::empty(),
        CachePolicy::Writethrough => PteFlags::WRITE_THROUGH,
        CachePolicy::WriteCombining => PteFlags::NO_CACHE,
        CachePolicy::Uncacheable => PteFlags::NO_CACHE.union(PteFlags::WRITE_THROUGH),
        _ => panic!("unsupported cache policy"),
    }
}

impl PageTableEntry {
    const PHYS_ADDR_MASK_LVL1: usize = 0xf_ffff_ffff_f000;
    const PHYS_ADDR_MASK_LVL2: usize = 0xf_ffff_ffe0_0000;
    const PHYS_ADDR_MASK_LVL3: usize = 0xf_ffff_c000_0000;

    const CHILD_PT_ADDR_MASK: usize = Self::PHYS_ADDR_MASK_LVL1;

    fn pa_mask_at_level(level: PagingLevel) -> usize {
        match level {
            1 => Self::PHYS_ADDR_MASK_LVL1,
            2 => Self::PHYS_ADDR_MASK_LVL2,
            3 => Self::PHYS_ADDR_MASK_LVL3,
            _ => panic!("invalid level {} for page entry", level),
        }
    }

    pub(in crate::arch) fn is_present(&self) -> bool {
        // For PT child, `PRESENT` should be set; for huge page or the leaf
        // child page, `HUGE` should be set.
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

        flags |= cache_policy_to_flags(prop.cache).bits();

        assert_eq!(
            paddr & !Self::pa_mask_at_level(level),
            0,
            "page physical address contains invalid bits"
        );
        Self(paddr | flags)
    }

    fn new_pt(paddr: Paddr, flags: PageTableFlags) -> Self {
        // The permissions of an intermediate PTE restrict those of its
        // children, so it has the most permissive ones.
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
