// SPDX-License-Identifier: MPL-2.0

//! CPU execution context control.

use crate::{
    arch::trap::{RawUserContext, TrapFrame, UserTrap, handle_irq},
    cpu::PrivilegeLevel,
    mm::Vaddr,
    user::{ReturnReason, UserContextApi, UserContextApiInternal, UserModeHooks},
};

/// Userspace CPU context, including general-purpose registers and exception information.
#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct UserContext {
    user_context: RawUserContext,
    exception: Option<CpuException>,
}

/// General registers.
///
/// A user program under KMiri is a sequence of steps, not machine code. These
/// are the registers through which the kernel and the program communicate.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GeneralRegs {
    /// The program counter.
    pub pc: usize,
    /// The stack pointer.
    pub sp: usize,
    /// The thread-local storage pointer.
    pub tls: usize,
    /// The system call number.
    pub nr: usize,
    /// The arguments of a system call or a signal handler.
    pub args: [usize; 6],
    /// The return values of a system call.
    pub ret: [usize; 4],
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
    // Methods shared across all architectures (i.e., general registers and exceptions).

    /// Returns a reference to the general registers.
    pub fn general_regs(&self) -> &GeneralRegs {
        &self.user_context.general
    }

    /// Returns a mutable reference to the general registers.
    pub fn general_regs_mut(&mut self) -> &mut GeneralRegs {
        &mut self.user_context.general
    }

    /// Takes the CPU exception out.
    pub fn take_exception(&mut self) -> Option<CpuException> {
        self.exception.take()
    }

    // Architecture-specific methods.

    /// Gets the value of the thread-local storage pointer.
    pub fn tls_pointer(&self) -> usize {
        self.user_context.general.tls
    }

    /// Sets the value of the thread-local storage pointer.
    pub fn set_tls_pointer(&mut self, tls: usize) {
        self.user_context.general.tls = tls;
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
            pc: self.user_context.general.pc,
            // Local IRQs are always enabled in user mode.
            is_irq_enabled: true,
        }
    }
}

impl UserContextApi for UserContext {
    fn instruction_pointer(&self) -> usize {
        self.user_context.general.pc
    }

    fn set_instruction_pointer(&mut self, ip: usize) {
        self.user_context.general.pc = ip;
    }

    fn stack_pointer(&self) -> usize {
        self.user_context.general.sp
    }

    fn set_stack_pointer(&mut self, sp: usize) {
        self.user_context.general.sp = sp;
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
