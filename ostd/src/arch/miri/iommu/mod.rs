// SPDX-License-Identifier: MPL-2.0

//! The IOMMU support.
//!
//! Whether the devices of KMiri's machine access memory through address
//! translation is up to the configuration of the machine. If they do, the
//! translation is the table of what `kern_miri_dma_map` registers, for which
//! see [`dma_handed_over`]. KMiri keeps that table, so there are no IOMMU page
//! tables in memory.
//!
//! [`dma_handed_over`]: super::mm::dma_handed_over

use core::{marker::PhantomData, ops::Range};

use spin::Once;

use crate::{
    arch::mm::PageTableEntry,
    mm::{
        Daddr, Paddr, PagingConstsTrait, PagingLevel, page_prop::PageProperty,
        page_table::PageTableConfig,
    },
};

/// An enumeration representing possible errors related to IOMMU.
#[derive(Debug)]
pub(crate) enum IommuError {
    /// No IOMMU is available.
    NoIommu,
}

/// # Safety
///
/// While the physical address is mapped as the device address (i.e. from calling this method to
/// calling [`unmap`]), it must point to an untyped memory page. Otherwise, the device may corrupt
/// kernel data, which could lead to memory safety issues.
pub(crate) unsafe fn map(_daddr: Daddr, _paddr: Paddr) -> Result<(), IommuError> {
    if !has_dma_remapping() {
        return Err(IommuError::NoIommu);
    }

    // `dma_handed_over` registers the mapping along with its direction.
    Ok(())
}

pub(crate) fn unmap(_daddr: Daddr) -> Result<(), IommuError> {
    if !has_dma_remapping() {
        return Err(IommuError::NoIommu);
    }

    // `dma_taken_back` removes the mapping.
    Ok(())
}

pub(crate) fn has_dma_remapping() -> bool {
    static HAS_DMA_REMAPPING: Once<bool> = Once::new();

    // The machine has address translation for either all devices or none.
    *HAS_DMA_REMAPPING.call_once(|| {
        super::boot::mmio_devices()
            .next()
            .is_some_and(|device| device.has_dma_translation)
    })
}

/// The configuration that specifies the range of device addresses.
#[derive(Clone, Debug)]
pub(crate) struct IommuPtConfig {}

// SAFETY: `item_raw_info`, `item_into_raw`, `item_from_raw`, and
// `item_ref_from_raw` are correctly implemented with respect to the `Item` and
// `ItemRef` types.
unsafe impl PageTableConfig for IommuPtConfig {
    /// The lower half of the device address space, i.e., 256 GiB.
    const TOP_LEVEL_INDEX_RANGE: Range<usize> = 0..256;

    type E = PageTableEntry;
    type C = PagingConsts;

    /// All mappings are untracked.
    type Item = (Paddr, PagingLevel, PageProperty);
    type ItemRef<'a> = PhantomData<&'a ()>;

    fn item_raw_info(item: &Self::Item) -> (Paddr, PagingLevel, PageProperty) {
        *item
    }

    unsafe fn item_from_raw(paddr: Paddr, level: PagingLevel, prop: PageProperty) -> Self::Item {
        (paddr, level, prop)
    }

    unsafe fn item_ref_from_raw<'a>(
        _paddr: Paddr,
        _level: PagingLevel,
        _prop: PageProperty,
    ) -> Self::ItemRef<'a> {
        PhantomData
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PagingConsts {}

impl PagingConstsTrait for PagingConsts {
    const BASE_PAGE_SIZE: usize = 4096;
    const NR_LEVELS: PagingLevel = 3;
    const ADDRESS_WIDTH: usize = 39;
    const VA_SIGN_EXT: bool = true;
    const HIGHEST_TRANSLATION_LEVEL: PagingLevel = 1;
    const PTE_SIZE: usize = size_of::<PageTableEntry>();
}
