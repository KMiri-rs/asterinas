// SPDX-License-Identifier: MPL-2.0

//! The architecture support of context switch.
//!
//! This is `arch/x86/task` with `switch.S` in Rust. There, the context of a
//! task that is not running is in its [`TaskContext`]: the callee-saved
//! registers and the address to resume at. Under KMiri that context is a KMiri
//! thread, suspended in the switch away from the task, and the `TaskContext`
//! names the thread. A task that has not run has no thread yet: as on x86, its
//! context only says where it starts (`rip`) and on which stack (`rsp`), and
//! the switch that first runs it makes the thread.
//!
//! A context that is never switched to again (that of a task that exited, or
//! the boot context of a CPU) stays suspended, as its registers natively stay
//! in a `TaskContext` that nobody reads. The thread of a task ends when the
//! `TaskContext` is dropped, which is just before the stack of the task is
//! unmapped and freed: what was on the stack is gone from then on.

use crate::{
    arch::mm::{PageTableEntry, current_page_table_paddr},
    mm::{
        PAGE_SIZE, Vaddr, paddr_to_vaddr,
        page_table::{PteScalar, PteTrait},
    },
    task::TaskContextApi,
};

crate::cpu_local_cell! {
    /// The number of context switches that this CPU has made.
    static CONTEXT_SWITCHES: usize = 0;
}

/// Returns the number of context switches that the current CPU has made.
#[doc(hidden)]
pub fn context_switches() -> usize {
    CONTEXT_SWITCHES.load()
}

#[repr(C)]
#[derive(Debug)]
pub(crate) struct TaskContext {
    regs: CalleeRegs,
    rip: usize,
    /// The KMiri thread that holds the registers of the task since it first
    /// ran, or 0 before that (thread 0 is the boot context of the BSP).
    thread: usize,
}

impl TaskContext {
    pub(crate) const fn new() -> Self {
        Self {
            regs: CalleeRegs::new(),
            rip: 0,
            thread: 0,
        }
    }
}

/// Callee-saved registers.
#[repr(C)]
#[derive(Clone, Debug)]
struct CalleeRegs {
    rsp: u64,
    rbx: u64,
    rbp: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
}

impl CalleeRegs {
    /// Creates new `CalleeRegs`
    pub(self) const fn new() -> Self {
        CalleeRegs {
            rsp: 0,
            rbx: 0,
            rbp: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
        }
    }
}

impl Drop for TaskContext {
    fn drop(&mut self) {
        if self.thread == 0 {
            return;
        }
        let stack_end = self.regs.rsp as usize + STACK_TOP_SLOTS;
        let stack_start = stack_bottom(stack_end);
        // SAFETY: The stack became a block of KMiri when the context first
        // ran. Nothing runs on it: a task that is running is not dropped.
        unsafe { kern_miri_pool_died(stack_start as *mut u8, stack_end - stack_start) };
    }
}

/// The bytes above the initial stack pointer of a context. `switch.S` stores
/// `rip` there and returns to it, and `kernel_task_entry_wrapper` drops that
/// slot and the one above it: from there on the stack is empty.
const STACK_TOP_SLOTS: usize = 16;

impl TaskContextApi for TaskContext {
    fn set_instruction_pointer(&mut self, ip: usize) {
        self.rip = ip;
    }

    fn set_stack_pointer(&mut self, sp: usize) {
        self.regs.rsp = sp as u64;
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

    /// Tells KMiri that the `size` bytes at `ptr` are one block of memory
    /// from now on.
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);

    /// Tells KMiri that the block of `size` bytes at `ptr` is gone. The
    /// threads whose stack is in the block end, and what their frames still
    /// held is freed.
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
}

/// `context_switch` of `switch.S`: saves the registers of the current context
/// in `cur` and restores those of `nxt`.
///
/// The registers of the current context stay in the current KMiri thread,
/// which `cur` already names: the switch that first ran this context put it
/// there.
///
/// # Safety
///
/// The caller must have exclusive access to both contexts, and `nxt` must
/// have been initialized or written by a previous `context_switch`.
pub(crate) unsafe fn context_switch(nxt: *const TaskContext, _cur: *mut TaskContext) {
    // SAFETY: The caller upholds the requirements.
    unsafe { first_context_switch(nxt) }
}

/// `first_context_switch` of `switch.S`: restores the registers of `nxt`,
/// leaving the current context for good.
///
/// # Safety
///
/// The caller must have exclusive access to `nxt`, which must have been
/// initialized or written by a previous `context_switch`.
pub(crate) unsafe fn first_context_switch(nxt: *const TaskContext) {
    // SAFETY: The caller has exclusive access to the context.
    let (thread, rsp, rip) = unsafe { ((*nxt).thread, (*nxt).regs.rsp as usize, (*nxt).rip) };
    let thread = if thread != 0 {
        thread
    } else {
        // A context that has not run: its thread starts at `rip` on an empty stack.
        let stack_end = rsp + STACK_TOP_SLOTS;
        let stack_start = stack_bottom(stack_end);
        let stack_size = stack_end - stack_start;
        // SAFETY: The stack is mapped memory that only this context uses, on
        // whole page frames, and nothing has been written to it.
        let thread = unsafe {
            kern_miri_pool_born(stack_start as *mut u8, stack_size, PAGE_SIZE);
            kern_miri_context_create(start_context, rip, stack_end, stack_size)
        };
        // SAFETY: The caller has exclusive access to the context, which is in
        // a `SyncUnsafeCell`.
        unsafe { (*nxt.cast_mut()).thread = thread };
        thread
    };
    CONTEXT_SWITCHES.store(CONTEXT_SWITCHES.load() + 1);
    // SAFETY: The thread is the one of the next context.
    unsafe { kern_miri_context_switch(thread) };
}

/// What the thread of a context runs first: the `ret` to its `rip`.
fn start_context(rip: usize) {
    // SAFETY: `rip` is the function that `set_instruction_pointer` was given,
    // which takes no arguments and does not return.
    unsafe { kern_miri_jump(rip, core::ptr::null(), 0) }
}

/// `kernel_task_entry_wrapper` of `switch.S`: the end of the call stack of a
/// task, which calls `kernel_task_entry`.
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
/// On x86 nothing tells the CPU how large a stack is: it ends at the first
/// page below it that is not mapped, the guard page. The same is found here by
/// walking the page table downwards from the top of the stack.
fn stack_bottom(stack_end: Vaddr) -> Vaddr {
    let mut bottom = stack_end;
    while is_mapped(bottom - PAGE_SIZE) {
        bottom -= PAGE_SIZE;
    }
    bottom
}

/// Whether the current page table maps the page at `vaddr`.
fn is_mapped(vaddr: Vaddr) -> bool {
    let mut table = current_page_table_paddr();
    for level in (1..=4).rev() {
        let index = (vaddr >> (12 + 9 * (level - 1))) & 0x1ff;
        let pte_ptr =
            (paddr_to_vaddr(table) as *const core::sync::atomic::AtomicUsize).wrapping_add(index);
        // SAFETY: The page table nodes of the kernel half are never freed, and
        // entries are only accessed atomically.
        let pte = unsafe { (*pte_ptr).load(core::sync::atomic::Ordering::Acquire) };
        match PageTableEntry::from_usize(pte).to_repr(level as _) {
            PteScalar::Absent => return false,
            PteScalar::PageTable(next, _) => table = next,
            PteScalar::Mapped(..) => return true,
        }
    }
    unreachable!("a present entry at level 1 maps a page")
}
