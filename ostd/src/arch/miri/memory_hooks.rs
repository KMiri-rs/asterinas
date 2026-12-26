// SPDX-License-Identifier: MPL-2.0

//! The memory hooks of the kernel (`mm/memory_hooks.rs`, which says when each
//! is called) for KMiri.
//!
//! KMiri keeps track of what the kernel uses its memory for, and checks every
//! access of the kernel and of the devices against that. Its reports name the
//! callers of the hooks, not the hooks, which are `#[track_caller]`.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::mm::{Daddr, PAGE_SIZE, Paddr, memory_hooks::DmaDirection};

unsafe extern "Rust" {
    /// Informs KMiri to allocate `page_count` pages at `paddr`.
    ///
    /// Kernel should not allocate a page at the same address twice.
    /// If an address that has already been allocated is allocated again
    /// before being deallocated, KMiri will treat it as UB.
    fn kern_miri_alloc_pages(paddr: usize, page_count: usize);

    /// Informs KMiri to deallocate `page_count` pages at `paddr`.
    ///
    /// The kernel should only deallocate an address that
    /// has already been allocated by `kern_miri_alloc_pages`;
    /// otherwise, such behavior will be considered UB.
    fn kern_miri_dealloc_pages(paddr: usize, page_count: usize);

    /// Informs KMiri that the heap allocator hands out a block of `size` bytes
    /// aligned to `align` at `ptr`, in a slab slot or on untyped frames.
    /// Returns the pointer to the new object for the caller.
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;

    /// Informs KMiri that the heap object at `ptr`, of `size` bytes aligned to
    /// `align`, goes back to the heap allocator. A different layout than the
    /// object's is reported. Returns a pointer that only carries the address,
    /// for the allocator to reach the slot or frames.
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;

    /// Informs KMiri that the `size` bytes at `ptr`, on page frames that the
    /// kernel allocated, are one block of Rust memory from now on: an access
    /// to it is checked as an access to one allocation. The block keeps the
    /// bytes that the frames hold, and ends when its frames are deallocated
    /// or when `kern_miri_pool_died` says so. A range that overlaps a live
    /// block is reported as undefined behavior.
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);

    /// Copies the link section named by the `name_len` bytes at `name` to the
    /// virtual address `dst`, as a byte copy would, but keeping each variable
    /// of the section a separate object. KMiri does this for `.cpu_local`.
    fn kern_miri_link_section_copy(name: *const u8, name_len: usize, dst: *mut u8);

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

/// Whether [`frame_metadata_ready`] was called.
static METADATA_READY: AtomicBool = AtomicBool::new(false);

#[track_caller]
pub(crate) fn early_frames_allocated(paddr: Paddr, count: usize) {
    // SAFETY: The early allocator hands out each frame once.
    unsafe { kern_miri_alloc_pages(paddr, count) };
}

pub(crate) fn frame_metadata_ready() {
    METADATA_READY.store(true, Ordering::Release);
}

#[track_caller]
pub(crate) fn frames_allocated(paddr: Paddr, count: usize) {
    if METADATA_READY.load(Ordering::Acquire) {
        // SAFETY: Every frame that is claimed now is a usable RAM page that was
        // never allocated, or was deallocated by `frames_freed`.
        unsafe { kern_miri_alloc_pages(paddr, count) };
    }
}

#[track_caller]
pub(crate) fn frames_freed(paddr: Paddr, count: usize) {
    if METADATA_READY.load(Ordering::Acquire) {
        // SAFETY: The caller is the sole owner of the frames and releases them
        // only afterwards, so nobody else can have claimed them yet.
        unsafe { kern_miri_dealloc_pages(paddr, count) };
    }
}

#[track_caller]
pub(crate) fn block_created(ptr: *mut u8, size: usize, align: usize) {
    // SAFETY: The block is on allocated frames that are in no block yet.
    unsafe { kern_miri_pool_born(ptr, size, align) };
}

#[track_caller]
pub(crate) fn object_allocated(ptr: *mut u8, size: usize, align: usize) -> *mut u8 {
    if ptr.is_null() {
        return ptr;
    }
    // SAFETY: The caller just handed out these bytes, for one object.
    unsafe { kern_miri_object_born(ptr, size, align) }
}

/// What KMiri takes for both size and alignment if they are unknown.
const LAYOUT_UNKNOWN: (usize, usize) = (usize::MAX, usize::MAX);

/// KMiri reports a `layout` other than the one the object was allocated with.
#[track_caller]
pub(crate) fn object_freed(ptr: *mut u8, layout: Option<(usize, usize)>) -> *mut u8 {
    let (size, align) = layout.unwrap_or(LAYOUT_UNKNOWN);
    // SAFETY: The caller frees the object at `ptr`.
    unsafe { kern_miri_object_died(ptr, size, align) }
}

/// Copies the variables one by one rather than as one block of bytes: each
/// stays a separate object. KMiri knows where the section is.
///
/// # Safety
///
/// `dst` must be valid for writes of the size of the section.
#[track_caller]
pub(crate) unsafe fn copy_cpu_local_section(_src: *const u8, dst: *mut u8, _size: usize) {
    let section = ".cpu_local";
    // SAFETY: The caller upholds the safety requirements.
    unsafe { kern_miri_link_section_copy(section.as_ptr(), section.len(), dst) };
}

/// Hands over each frame on its own, as `iommu::map` maps each: a DMA object
/// can be split at a page boundary and its parts dropped apart.
#[track_caller]
pub(crate) fn dma_mapped(daddr: Daddr, ptr: *mut u8, len: usize, direction: DmaDirection) {
    let dir = match direction {
        DmaDirection::ToDevice => 0,
        DmaDirection::FromDevice => 1,
        DmaDirection::Bidirectional => 2,
    };
    for offset in (0..len).step_by(PAGE_SIZE) {
        // SAFETY: KMiri records the range and accesses nothing.
        unsafe { kern_miri_dma_map(daddr + offset, ptr.wrapping_add(offset), PAGE_SIZE, dir) };
    }
}

#[track_caller]
pub(crate) fn dma_unmapped(daddr: Daddr, len: usize) {
    for offset in (0..len).step_by(PAGE_SIZE) {
        // SAFETY: KMiri drops its record of the range and accesses nothing.
        unsafe { kern_miri_dma_unmap(daddr + offset, PAGE_SIZE) };
    }
}
