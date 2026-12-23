// SPDX-License-Identifier: MPL-2.0

//! CPU execution context control.

use crate::{
    arch::trap::{RawUserContext, TrapFrame, UserTrap, handle_irq},
    cpu::PrivilegeLevel,
    mm::Vaddr,
    user::{ReturnReason, UserContextApi, UserContextApiInternal, UserModeHooks},
};

/// Userspace CPU context: where the user program goes on, and why it entered the kernel.
#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct UserContext {
    user_context: RawUserContext,
    exception: Option<CpuException>,
}

/// Where a user program goes on.
///
/// A user program under KMiri is a sequence of steps, not machine code, and
/// KMiri's CPUs have no registers. This is all that the kernel sets.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UserPosition {
    /// The program counter.
    pub pc: usize,
    /// The stack pointer.
    pub sp: usize,
    /// The thread-local storage pointer.
    pub tls: usize,
    /// What the kernel hands to the program: the return value of a system
    /// call, or the arguments of a signal handler.
    pub values: [usize; 4],
}

/// Why a user program entered the kernel.
///
/// The kernel must keep it as long as the [`UserPosition`] that belongs to it:
/// KMiri reads the number of a system call that is to be made again.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UserEntry {
    /// The kind of the reason: [`Self::SYSCALL`] or another one.
    pub kind: usize,
    /// What the kind tells. The words that it does not use are zero.
    pub words: [usize; 7],
}

impl UserEntry {
    /// A system call. The words are its number and its arguments.
    pub const SYSCALL: usize = 0;
    /// A page fault. The words are the address, whether the access was a
    /// write, and whether the page was present.
    pub const PAGE_FAULT: usize = 1;
    /// An interrupt. The words are what the interrupt entry of the kernel gets
    /// for one that occurs there: the kind, and the interrupt line.
    pub const INTERRUPT: usize = 2;
}

/// CPU exceptions.
#[derive(Clone, Copy, Debug)]
pub enum CpuException {
    /// Page fault exception.
    PageFault(RawPageFaultInfo),
}

/// Raw information about a page fault.
#[derive(Clone, Copy, Debug)]
pub struct RawPageFaultInfo {
    /// The virtual address where the page fault occurred.
    pub addr: Vaddr,
    /// Whether the access was a write.
    pub is_write: bool,
    /// Whether the page was present, i.e., the fault is due to its permissions.
    pub is_present: bool,
}

impl UserContext {
    /// Returns a reference to where the user program goes on.
    pub fn position(&self) -> &UserPosition {
        &self.user_context.position
    }

    /// Returns a mutable reference to where the user program goes on.
    pub fn position_mut(&mut self) -> &mut UserPosition {
        &mut self.user_context.position
    }

    /// Returns a reference to why the user program entered the kernel.
    pub fn entry(&self) -> &UserEntry {
        &self.user_context.entry
    }

    /// Returns a mutable reference to why the user program entered the kernel.
    pub fn entry_mut(&mut self) -> &mut UserEntry {
        &mut self.user_context.entry
    }

    /// Takes the CPU exception out.
    pub fn take_exception(&mut self) -> Option<CpuException> {
        self.exception.take()
    }

    // Architecture-specific methods.

    /// Gets the value of the thread-local storage pointer.
    pub fn tls_pointer(&self) -> usize {
        self.user_context.position.tls
    }

    /// Sets the value of the thread-local storage pointer.
    pub fn set_tls_pointer(&mut self, tls: usize) {
        self.user_context.position.tls = tls;
    }
}

impl UserContextApiInternal for UserContext {
    fn execute<T: UserModeHooks>(&mut self, hooks: &T) -> ReturnReason {
        loop {
            crate::task::scheduler::might_preempt();

            let irq_guard = crate::irq::disable_local();
            hooks.pre_user_run(&irq_guard);

            match self.user_context.run(&irq_guard) {
                UserTrap::Interrupt(source) => {
                    handle_irq(&self.as_trap_frame(), source, PrivilegeLevel::User);
                    drop(irq_guard);
                }
                UserTrap::Syscall => {
                    drop(irq_guard);
                    break ReturnReason::UserSyscall;
                }
                UserTrap::Exception(exception) => {
                    drop(irq_guard);
                    self.exception = Some(exception);
                    break ReturnReason::UserException;
                }
            }

            if hooks.has_kernel_event() {
                break ReturnReason::KernelEvent;
            }
        }
    }

    fn as_trap_frame(&self) -> TrapFrame {
        TrapFrame {
            pc: self.user_context.position.pc,
            // Local IRQs are always enabled in user mode.
            is_irq_enabled: true,
        }
    }
}

impl UserContextApi for UserContext {
    fn instruction_pointer(&self) -> usize {
        self.user_context.position.pc
    }

    fn set_instruction_pointer(&mut self, ip: usize) {
        self.user_context.position.pc = ip;
    }

    fn stack_pointer(&self) -> usize {
        self.user_context.position.sp
    }

    fn set_stack_pointer(&mut self, sp: usize) {
        self.user_context.position.sp = sp;
    }
}

/// The FPU context of user task.
///
/// It is empty because KMiri's CPUs do not have floating-point registers.
#[derive(Clone, Debug, Default)]
pub struct FpuContext {
    _private: (),
}

impl FpuContext {
    /// Creates a new FPU context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Saves CPU's current FPU context to this instance.
    pub fn save(&mut self) {}

    /// Loads CPU's FPU context from this instance.
    pub fn load(&self) {}

    /// Returns the FPU context as a byte slice.
    pub fn as_bytes(&self) -> &[u8] {
        &[]
    }

    /// Returns the FPU context as a mutable byte slice.
    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        &mut []
    }
}
