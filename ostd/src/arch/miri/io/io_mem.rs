// SPDX-License-Identifier: MPL-2.0

//! I/O memory utilities.

use crate::{arch::mm::__memcpy_fallible, mm::PodOnce};

/// Reads from a pointer with a non-tearing memory load.
///
/// This function is semantically equivalent to `core::ptr::read_volatile`,
/// which KMiri performs as a single load.
///
/// # Safety
///
/// Same as the safety requirement of `core::ptr::read_volatile`.
pub(crate) unsafe fn read_once<T: PodOnce>(ptr: *const T) -> T {
    debug_assert!(ptr.is_aligned());

    // SAFETY: The caller upholds the safety requirements.
    unsafe {
        match size_of::<T>() {
            1 | 2 | 4 | 8 => core::ptr::read_volatile(ptr),
            _ => core::hint::unreachable_unchecked(),
        }
    }
}

/// Writes to a pointer with a non-tearing memory store.
///
/// This function is semantically equivalent to `core::ptr::write_volatile`,
/// which KMiri performs as a single store.
///
/// # Safety
///
/// Same as the safety requirement of `core::ptr::write_volatile`.
pub(crate) unsafe fn write_once<T: PodOnce>(ptr: *mut T, val: T) {
    debug_assert!(ptr.is_aligned());

    // SAFETY: The caller upholds the safety requirements.
    unsafe {
        match size_of::<T>() {
            1 | 2 | 4 | 8 => core::ptr::write_volatile(ptr, val),
            _ => core::hint::unreachable_unchecked(),
        }
    }
}

/// Copies from MMIO to regular memory.
///
/// # Safety
///
/// - `dst_ptr` must be valid for writes of `count` bytes.
/// - `src_io_ptr` must be valid for MMIO reads of `count` bytes.
pub(crate) unsafe fn copy_from_mmio(dst_ptr: *mut u8, src_io_ptr: *const u8, count: usize) {
    // SAFETY: The safety is upheld by the caller.
    unsafe { core::intrinsics::volatile_copy_memory(dst_ptr, src_io_ptr, count) };
}

/// Copies from regular memory to MMIO.
///
/// # Safety
///
/// - `src_ptr` must be valid for reads of `count` bytes.
/// - `dst_io_ptr` must be valid for MMIO writes of `count` bytes.
pub(crate) unsafe fn copy_to_mmio(src_ptr: *const u8, dst_io_ptr: *mut u8, count: usize) {
    // SAFETY: The safety is upheld by the caller.
    unsafe { core::intrinsics::volatile_copy_memory(dst_io_ptr, src_ptr, count) };
}

/// Copies from MMIO to fallible memory and returns bytes copied.
///
/// # Safety
///
/// - `dst_ptr` must be valid or in user space for writes of `count` bytes.
/// - `src_io_ptr` must be valid for MMIO reads of `count` bytes.
pub(crate) unsafe fn copy_from_mmio_fallible(
    dst_ptr: *mut u8,
    src_io_ptr: *const u8,
    count: usize,
) -> usize {
    // SAFETY: The safety is upheld by the caller.
    let failed_bytes = unsafe { __memcpy_fallible(dst_ptr, src_io_ptr, count) };
    count - failed_bytes
}

/// Copies from fallible memory to MMIO and returns bytes copied.
///
/// # Safety
///
/// - `src_ptr` must be valid or in user space for reads of `count` bytes.
/// - `dst_io_ptr` must be valid for MMIO writes of `count` bytes.
pub(crate) unsafe fn copy_to_mmio_fallible(
    src_ptr: *const u8,
    dst_io_ptr: *mut u8,
    count: usize,
) -> usize {
    // SAFETY: The safety is upheld by the caller.
    let failed_bytes = unsafe { __memcpy_fallible(dst_io_ptr, src_ptr, count) };
    count - failed_bytes
}

/// Fills MMIO with `value` for `count` bytes.
///
/// # Safety
///
/// - `dst_io_ptr` must be valid for MMIO writes of `count` bytes.
pub(crate) unsafe fn memset_mmio(dst_io_ptr: *mut u8, value: u8, count: usize) {
    // SAFETY: The safety is upheld by the caller.
    unsafe { core::intrinsics::volatile_set_memory(dst_io_ptr, value, count) };
}
