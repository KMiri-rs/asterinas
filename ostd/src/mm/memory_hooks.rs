// SPDX-License-Identifier: MPL-2.0

//! Hooks at the points where the kernel hands out memory and takes it back,
//! and where it hands memory to devices.
//!
//! An architecture can use them to keep track of what the memory is used for.
//! Hardware does not, so by default a hook does nothing and returns the pointer
//! that it is given. The allocators decide where memory goes either way.
//!
//! The hooks are safe to call, as none of them changes memory, except
//! `copy_cpu_local_section`, which does the copy itself. A call that does not
//! fit what the kernel does may only make the architecture report an error that
//! is not there.
//!
//! What the hooks are called for:
//! - frames: what the early allocator hands out, and each frame whose metadata
//!   slot is claimed or released;
//! - blocks: the frames that the kernel accesses as one piece of Rust memory,
//!   such as a slab, a page table node or the metadata slots;
//! - objects: what the heap hands out, and what the kernel places in a block
//!   itself;
//! - DMA: the frames of the objects in [`dma`](super::dma);
//! - the copies of the CPU-local variables, one for each CPU.

/// What devices may do with memory that is handed to them.
#[derive(Clone, Copy, Debug)]
pub(crate) enum DmaDirection {
    /// They read it.
    ToDevice,
    /// They write it.
    FromDevice,
    /// They read and write it.
    Bidirectional,
}

/// Does nothing but the copy that is asked for: for hardware.
#[cfg(not(miri))]
mod no_op {
    use super::DmaDirection;
    use crate::mm::{Daddr, Paddr};

    /// The early allocator handed out the `count` frames at `paddr`.
    #[inline(always)]
    pub(crate) fn early_frames_allocated(_paddr: Paddr, _count: usize) {}

    /// The metadata of all frames is initialized.
    ///
    /// Until then, the frames whose metadata slots are claimed are not newly
    /// allocated: the early allocator handed them out, or they are unusable.
    #[inline(always)]
    pub(crate) fn frame_metadata_ready() {}

    /// The metadata slots of the `count` frames at `paddr` were claimed.
    #[inline(always)]
    pub(crate) fn frames_allocated(_paddr: Paddr, _count: usize) {}

    /// The metadata slots of the `count` frames at `paddr` are about to be
    /// released.
    #[inline(always)]
    pub(crate) fn frames_freed(_paddr: Paddr, _count: usize) {}

    /// The `size` bytes at `ptr`, aligned to `align`, on allocated frames, are
    /// one block of memory from now on. The block keeps the bytes that the
    /// frames hold, and ends when its frames are freed.
    #[inline(always)]
    pub(crate) fn block_created(_ptr: *mut u8, _size: usize, _align: usize) {}

    /// An object of `size` bytes aligned to `align` was placed at `ptr`.
    /// Returns the pointer to use for the object.
    #[inline(always)]
    pub(crate) fn object_allocated(ptr: *mut u8, _size: usize, _align: usize) -> *mut u8 {
        ptr
    }

    /// The object at `ptr` is about to go back to its allocator. `layout` is
    /// its size and alignment, `None` if the caller does not know them. Returns
    /// the pointer to give to the allocator.
    #[inline(always)]
    pub(crate) fn object_freed(ptr: *mut u8, _layout: Option<(usize, usize)>) -> *mut u8 {
        ptr
    }

    /// Copies the `size` bytes of the link section `.cpu_local`, which starts
    /// at `src`, to `dst`.
    ///
    /// # Safety
    ///
    /// `src` must be valid for reads and `dst` for writes of `size` bytes, and
    /// the two must not overlap.
    #[inline(always)]
    pub(crate) unsafe fn copy_cpu_local_section(src: *const u8, dst: *mut u8, size: usize) {
        // SAFETY: The caller upholds the safety requirements.
        unsafe { core::ptr::copy_nonoverlapping(src, dst, size) };
    }

    /// Devices may access the `len` bytes at `ptr` from now on. They see them
    /// at the address `daddr`.
    #[inline(always)]
    pub(crate) fn dma_mapped(_daddr: Daddr, _ptr: *mut u8, _len: usize, _direction: DmaDirection) {}

    /// Devices may no longer access the `len` bytes that they see at `daddr`:
    /// whole frames of what `dma_mapped` was called for.
    #[inline(always)]
    pub(crate) fn dma_unmapped(_daddr: Daddr, _len: usize) {}
}

// The only place that chooses between the two.
#[cfg(not(miri))]
pub(crate) use no_op::*;

#[cfg(miri)]
pub(crate) use crate::arch::memory_hooks::*;
