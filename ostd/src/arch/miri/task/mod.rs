// SPDX-License-Identifier: MPL-2.0

//! The architecture support of context switch.
//!
//! On the other platforms the context of a task that is not running is in its
//! [`TaskContext`]: the callee-saved registers and the address to resume at.
//! Under KMiri that context is a KMiri thread, suspended in the switch away from
//! the task, and the `TaskContext` names the thread. A task that has not run has
//! no thread yet: its context only says where it starts and on which stack, and
//! the switch that first runs it makes the thread.
//!
//! A context that is never switched to again (that of a task that exited, or
//! the boot context of a CPU) stays suspended, as its registers would stay in a
//! `TaskContext` that nobody reads. The thread of a task ends when the
//! `TaskContext` is dropped, which is just before the stack of the task is
//! unmapped and freed: what was on the stack is gone from then on.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::{
    arch::{
        kern_miri_pool_born,
        mm::{PageTableEntry, PagingConsts, current_page_table_paddr},
    },
    cpu_local_cell,
    mm::{
        PAGE_SIZE, PagingConstsTrait, Vaddr, nr_subpage_per_huge, paddr_to_vaddr, page_size,
        page_table::{PteScalar, PteTrait},
    },
    task::TaskContextApi,
};

cpu_local_cell! {
    /// The number of context switches that this CPU has made.
    static CONTEXT_SWITCHES: usize = 0;
}

/// Returns the number of context switches that the current CPU has made.
#[doc(hidden)]
pub fn context_switches() -> usize {
    CONTEXT_SWITCHES.load()
}

#[derive(Debug)]
pub(crate) struct TaskContext {
    /// The program counter where the task starts.
    pc: usize,
    /// The stack pointer when the task starts.
    sp: usize,
    /// The KMiri thread that holds the registers of the task since it first
    /// ran, or 0 before that (thread 0 is the boot context of the BSP).
    thread: usize,
}

impl TaskContext {
    pub(crate) const fn new() -> Self {
        Self {
            pc: 0,
            sp: 0,
            thread: 0,
        }
    }

    /// Returns the start and the size of the stack of the task.
    fn stack(&self) -> (Vaddr, usize) {
        let end = self.sp + STACK_TOP_SIZE;
        let start = stack_bottom(end);
        (start, end - start)
    }
}

/// The bytes that `TaskOptions::build` leaves above the initial stack pointer.
const STACK_TOP_SIZE: usize = 16;

impl TaskContextApi for TaskContext {
    fn set_instruction_pointer(&mut self, ip: usize) {
        self.pc = ip;
    }

    fn set_stack_pointer(&mut self, sp: usize) {
        self.sp = sp;
    }
}

impl Drop for TaskContext {
    fn drop(&mut self) {
        if self.thread == 0 {
            return;
        }

        let (stack_start, stack_size) = self.stack();
        // SAFETY: The stack became a block of KMiri when the context first
        // ran. Nothing runs on it: a task that is running is not dropped.
        unsafe { kern_miri_pool_died(stack_start as *mut u8, stack_size) };
    }
}

unsafe extern "Rust" {
    /// Creates a KMiri thread that runs `func(arg)` on the stack of
    /// `stack_size` bytes that ends at `stack_end`, and returns its ID. The
    /// thread does not run until it is switched to.
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;

    /// Suspends the current KMiri thread and runs `thread` on this CPU.
    fn kern_miri_context_switch(thread: usize);

    /// Continues at the function at `pc` with no return address.
    fn kern_miri_jump(pc: usize, regs: *const usize, nregs: usize) -> !;

    /// Tells KMiri that the block of `size` bytes at `ptr` is gone. The
    /// threads whose stack is in the block end, and what their frames still
    /// held is freed.
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
}

/// Saves the context of the current task in `cur` and restores that of the
/// next task from `nxt`.
///
/// The registers of the current task stay in the current KMiri thread, which
/// `cur` already names: the switch that first ran this task put it there.
///
/// # Safety
///
/// The caller must have exclusive access to both contexts, and `nxt` must
/// have been initialized or written by a previous `context_switch`.
pub(crate) unsafe fn context_switch(nxt: *const TaskContext, _cur: *mut TaskContext) {
    // SAFETY: The caller upholds the requirements.
    unsafe { first_context_switch(nxt) }
}

/// Restores the context of the next task from `nxt`, leaving the current
/// context for good.
///
/// # Safety
///
/// The caller must have exclusive access to `nxt`, which must have been
/// initialized or written by a previous `context_switch`.
pub(crate) unsafe fn first_context_switch(nxt: *const TaskContext) {
    // SAFETY: The caller has exclusive access to the context, which is in a
    // `SyncUnsafeCell`.
    let nxt = unsafe { &mut *nxt.cast_mut() };

    if nxt.thread == 0 {
        // The task has not run: its thread starts at `pc` on an empty stack.
        let (stack_start, stack_size) = nxt.stack();
        // SAFETY: The stack is mapped memory that only this task uses, on
        // whole page frames, and nothing has been written to it.
        nxt.thread = unsafe {
            kern_miri_pool_born(stack_start as *mut u8, stack_size, PAGE_SIZE);
            kern_miri_context_create(start_task, nxt.pc, stack_start + stack_size, stack_size)
        };
    }

    let thread = nxt.thread;
    CONTEXT_SWITCHES.store(CONTEXT_SWITCHES.load() + 1);
    // SAFETY: The thread is the one of the next context.
    unsafe { kern_miri_context_switch(thread) };
}

/// What the thread of a task runs first: the jump to its `pc`.
fn start_task(pc: usize) {
    // SAFETY: `pc` is the function that `set_instruction_pointer` was given,
    // which takes no arguments and does not return.
    unsafe { kern_miri_jump(pc, core::ptr::null(), 0) }
}

/// The end of the call stack of a task, which calls `kernel_task_entry`.
pub(crate) unsafe extern "C" fn kernel_task_entry_wrapper() {
    unsafe extern "C" {
        fn kernel_task_entry() -> !;
    }

    // SAFETY: This is the start of a task whose context was prepared by
    // `TaskOptions::build`.
    unsafe { kernel_task_entry() }
}

/// Returns the lowest address of the stack that ends at `stack_end`.
///
/// Nothing tells the CPU how large a stack is: it ends at the first page below
/// it that is not mapped, the guard page. The same is found here by reading the
/// page table downwards from the top of the stack.
fn stack_bottom(stack_end: Vaddr) -> Vaddr {
    let mut bottom = stack_end;
    // The entries of neighboring pages are next to each other in one last-level
    // table, up to the first entry of the table.
    while let Some(table) = last_level_table(bottom - PAGE_SIZE) {
        for index in (0..=(bottom - PAGE_SIZE) / PAGE_SIZE % NR_ENTRIES).rev() {
            // SAFETY: The page table nodes of the kernel half are never freed,
            // and entries are only accessed atomically.
            let pte = unsafe { (*table.wrapping_add(index)).load(Ordering::Acquire) };
            if !PageTableEntry::from_usize(pte).is_present() {
                return bottom;
            }
            bottom -= PAGE_SIZE;
        }
    }
    bottom
}

const NR_ENTRIES: usize = nr_subpage_per_huge::<PagingConsts>();

/// Returns the last-level table of the current page table that holds the entry
/// of the page at `vaddr`, if there is one.
fn last_level_table(vaddr: Vaddr) -> Option<*const AtomicUsize> {
    let mut table = current_page_table_paddr();
    for level in (2..=PagingConsts::NR_LEVELS).rev() {
        let index = vaddr / page_size::<PagingConsts>(level) % NR_ENTRIES;
        let pte_ptr = (paddr_to_vaddr(table) as *const AtomicUsize).wrapping_add(index);
        // SAFETY: As in `stack_bottom`.
        let pte = unsafe { (*pte_ptr).load(Ordering::Acquire) };
        match PageTableEntry::from_usize(pte).to_repr(level) {
            PteScalar::Absent => return None,
            PteScalar::PageTable(next, _) => table = next,
            PteScalar::Mapped(..) => {
                unreachable!("a stack is mapped by pages of the smallest size")
            }
        }
    }
    Some(paddr_to_vaddr(table) as *const AtomicUsize)
}
