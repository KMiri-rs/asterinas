// SPDX-License-Identifier: MPL-2.0

//! The fallible routines.
//!
//! On the other platforms each routine is written in assembly, and has an
//! instruction that may page-fault (a user page not mapped yet, or a read-only
//! one being written) and registers it in the exception table with the
//! instruction to resume at if the fault cannot be resolved. The CPU delivers
//! the fault to `trap_handler`, whose page fault handler either maps the page
//! and returns to the faulting instruction, which runs again, or moves the trap
//! frame's instruction pointer to the recovery instruction. Here the access is
//! one of the primitives below, which stops at the fault and describes it; the
//! fault is delivered by `raise_page_fault`, and the routine goes on wherever
//! the trap frame says.

use crate::{
    arch::{cpu::context::RawPageFaultInfo, trap::raise_page_fault},
    mm::{PAGE_SIZE, Vaddr},
};

unsafe extern "Rust" {
    /// Copies `len` bytes from `src` to `dst` up to the first byte whose read
    /// or write page-faults. Returns the number of bytes copied and describes
    /// the fault in `fault` (see [`PageFault`]).
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;

    /// Sets bytes to `value` up to the first byte whose write page-faults.
    /// Returns the number of bytes set and describes the fault in `fault`.

    /// Atomically loads the `u32` at `ptr`, as one step of the machine, unless
    /// the read page-faults (then the value is meaningless). Describes the fault
    /// in `fault`.
    fn kern_miri_atomic_load_u32(ptr: *const u32, fault: *mut [usize; 2]) -> u32;

    /// Atomically compares the `u32` at `ptr` with `old_val` and, if they are
    /// equal, replaces it with `new_val`, as one step of the machine, unless the
    /// access page-faults; it needs write access also when the values differ.
    /// Returns the value read and describes the fault in `fault`.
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

    fn is_none(&self) -> bool {
        self.0[1] == 0
    }

    /// Delivers the fault, if there is one, as raised by the instruction at
    /// `pc`. Returns where the program counter is afterwards: still `pc` if
    /// there was no fault or it was resolved, else the recovery instruction
    /// from the exception table.
    fn raise_at(&self, pc: Vaddr) -> Vaddr {
        if self.is_none() {
            return pc;
        }

        let [addr, flags] = self.0;
        let info = RawPageFaultInfo {
            addr,
            is_write: flags & (1 << 2) != 0,
            is_present: flags & (1 << 1) != 0,
        };
        raise_page_fault(pc, info)
    }
}

/// The instructions that may fault and their recovery instructions.
///
/// KMiri runs no machine code, so they get addresses of their own, between the
/// lower and the upper half of the address space, where nothing can be.
mod label {
    use crate::mm::Vaddr;

    const BASE: Vaddr = 0x0000_8000_0000_0000;
    pub(super) const MEMCPY_COPY: Vaddr = BASE;
    pub(super) const MEMCPY_EXIT: Vaddr = BASE + 1;
    pub(super) const MEMSET_SET: Vaddr = BASE + 2;
    pub(super) const MEMSET_EXIT: Vaddr = BASE + 3;
    pub(super) const LOAD: Vaddr = BASE + 4;
    pub(super) const LOAD_FAULT: Vaddr = BASE + 5;
    pub(super) const CMPXCHG: Vaddr = BASE + 6;
    pub(super) const CMPXCHG_FAULT: Vaddr = BASE + 7;

    // The exception table entries of the routines: the faulting instruction,
    // then the recovery instruction (`crate::mm::fault::ex_table`).
    #[used]
    #[unsafe(link_section = ".ex_table")]
    static MEMCPY: [Vaddr; 2] = [MEMCPY_COPY, MEMCPY_EXIT];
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

/// Copies `size` bytes from `src` to `dst`. This function works with exception
/// handling and can recover from page faults. The number of bytes that failed
/// to copy is returned.
///
/// # Safety
///
/// Both ranges must be valid for the copy, or in user space.
pub(crate) unsafe fn __memcpy_fallible(dst: *mut u8, src: *const u8, size: usize) -> usize {
    let (mut dst, mut src, mut remaining) = (dst, src, size);
    while remaining > 0 {
        let mut fault = PageFault::none();
        // SAFETY: The caller ensures that the ranges are valid for the copy or
        // in user space, where a byte that is not mapped faults.
        let copied = unsafe { kern_miri_copy(dst, src, remaining, &mut fault.0) };
        dst = dst.wrapping_add(copied);
        src = src.wrapping_add(copied);
        remaining -= copied;
        if fault.raise_at(label::MEMCPY_COPY) == label::MEMCPY_EXIT {
            break;
        }
    }
    remaining
}

/// Zeros to fill memory from.
static ZEROS: [u8; PAGE_SIZE] = [0; PAGE_SIZE];

/// Calls `copy` with a page of bytes that are all `value`.
fn with_page_of<R>(value: u8, copy: impl FnOnce(&[u8; PAGE_SIZE]) -> R) -> R {
    if value == 0 {
        copy(&ZEROS)
    } else {
        copy(&[value; PAGE_SIZE])
    }
}

/// Fills `size` bytes at `dst` with the specified `value`. This function works
/// with exception handling and can recover from page faults. The number of
/// bytes that failed to set is returned.
///
/// # Safety
///
/// The range must be valid for writes, or in user space.
pub(crate) unsafe fn __memset_fallible(dst: *mut u8, value: u8, size: usize) -> usize {
    let (mut dst, mut remaining) = (dst, size);
    with_page_of(value, |page| {
        while remaining > 0 {
            let mut fault = PageFault::none();
            // SAFETY: The caller ensures that the range is valid for writes or in
            // user space, where a byte that is not mapped faults.
            let set = unsafe {
                kern_miri_copy(dst, page.as_ptr(), remaining.min(PAGE_SIZE), &mut fault.0)
            };
            dst = dst.wrapping_add(set);
            remaining -= set;
            if fault.raise_at(label::MEMSET_SET) == label::MEMSET_EXIT {
                break;
            }
        }
        remaining
    })
}

/// Sets `count` bytes at `dst` to `val`, as `core::ptr::write_bytes` does. It
/// also reaches a frame that is not Rust memory yet (one fresh from the frame
/// allocator), which a Rust write cannot under KMiri.
///
/// # Safety
///
/// The range must be valid for writes, as for `core::ptr::write_bytes`.
pub(crate) unsafe fn write_bytes(dst: *mut u8, val: u8, count: usize) {
    with_page_of(val, |page| {
        for done in (0..count).step_by(PAGE_SIZE) {
            let len = (count - done).min(PAGE_SIZE);
            // SAFETY: The caller guarantees that the range is valid for writes. With
            // no place to describe a fault, none may happen.
            unsafe {
                kern_miri_copy(
                    dst.wrapping_add(done),
                    page.as_ptr(),
                    len,
                    core::ptr::null_mut(),
                )
            };
        }
    })
}

/// Atomically loads a 32-bit integer value. This function works with exception
/// handling and can recover from page faults. The loaded value is
/// zero-extended, and `!0` is returned if the load fails.
///
/// # Safety
///
/// `ptr` must be valid for reads, or in user space.
pub(crate) unsafe fn __atomic_load_fallible(ptr: *const u32) -> u64 {
    loop {
        let mut fault = PageFault::none();
        // SAFETY: The caller ensures that `ptr` is valid for reads or in user
        // space, where a page that is not mapped faults.
        let value = unsafe { kern_miri_atomic_load_u32(ptr, &mut fault.0) };
        if fault.is_none() {
            return value as u64;
        }
        if fault.raise_at(label::LOAD) == label::LOAD_FAULT {
            return !0;
        }
    }
}

/// Atomically compares and exchanges a 32-bit integer value. This function
/// works with exception handling and can recover from page faults. The previous
/// value is zero-extended, and `!0` is returned if the access fails.
///
/// # Safety
///
/// `ptr` must be valid for reads and writes, or in user space.
pub(crate) unsafe fn __atomic_cmpxchg_fallible(ptr: *mut u32, old_val: u32, new_val: u32) -> u64 {
    loop {
        let mut fault = PageFault::none();
        // SAFETY: The caller ensures that `ptr` is valid for reads and writes
        // or in user space, where a page that is not mapped faults.
        let value = unsafe { kern_miri_atomic_cmpxchg_u32(ptr, old_val, new_val, &mut fault.0) };
        if fault.is_none() {
            return value as u64;
        }
        if fault.raise_at(label::CMPXCHG) == label::CMPXCHG_FAULT {
            return !0;
        }
    }
}
