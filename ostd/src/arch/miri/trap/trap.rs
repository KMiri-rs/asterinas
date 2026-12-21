// SPDX-License-Identifier: MPL-2.0

//! The contexts that a trap saves.

use crate::{
    arch::{
        cpu::context::{CpuException, GeneralRegs, RawPageFaultInfo},
        irq::{InterruptSource, disable_local, enable_local},
    },
    cpu_local_cell,
    irq::DisabledLocalIrqGuard,
    mm::fault::TrapFrameApi,
};

/// Trap frame of kernel interrupt.
#[derive(Clone, Copy, Debug, Default)]
pub struct TrapFrame {
    /// The program counter.
    pub(in crate::arch) pc: usize,
    /// Whether local IRQs were enabled before the trap.
    pub(in crate::arch) is_irq_enabled: bool,
}

impl TrapFrameApi for TrapFrame {
    fn set_instruction_pointer(&mut self, ip: usize) {
        self.pc = ip;
    }

    fn instruction_pointer(&self) -> usize {
        self.pc
    }
}

/// Saved registers on a trap.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(in crate::arch) struct RawUserContext {
    /// General registers.
    pub(in crate::arch) general: GeneralRegs,
}

/// The reason why the CPU leaves user mode.
#[derive(Clone, Copy, Debug)]
pub(in crate::arch) enum UserTrap {
    /// An interrupt occurs in user mode.
    Interrupt(InterruptSource),
    /// The user program makes a system call.
    Syscall,
    /// The user program triggers an exception.
    Exception(CpuException),
}

unsafe extern "Rust" {
    /// Runs the user program from where `regs` says until it needs the kernel.
    ///
    /// `ctx` tells the user context from the others. The return value is
    /// - 0 for a system call, whose number and arguments are in `regs`;
    /// - 1 for a page fault, where `out` holds the address, whether the access
    ///   was a write, and whether the page was present; or
    /// - 2 if the program ran for a while or is interrupted, where interrupts
    ///   should be enabled for a while before the program continues.
    fn kern_miri_user_step(ctx: usize, regs: *mut GeneralRegs, out: *mut usize) -> usize;
}

cpu_local_cell! {
    /// Whether the CPU is in user mode.
    static IS_IN_USER_MODE: bool = false;
    /// The [`InterruptSource`] of the interrupt that makes the CPU leave user
    /// mode. The first one is the kind, and the second one is the line.
    static USER_IRQ_KIND: u32 = USER_IRQ_NONE;
    static USER_IRQ_LINE: u32 = 0;
}

const USER_IRQ_NONE: u32 = 0;
const USER_IRQ_TIMER: u32 = 1;
const USER_IRQ_SOFTWARE: u32 = 2;
const USER_IRQ_EXTERNAL: u32 = 3;

impl RawUserContext {
    /// Goes to user space with the context, and comes back when a trap occurs.
    ///
    /// On return, the context will be reset to the status before the trap.
    /// Local IRQs are disabled on entry, enabled in user space and disabled on
    /// return.
    pub(in crate::arch) fn run(&mut self, _guard: &DisabledLocalIrqGuard) -> UserTrap {
        // The context of a task stays at the same address.
        let ctx = core::ptr::from_ref(self).addr();
        let mut out = [0; 3];

        loop {
            // SAFETY: Both `self.general` and `out` are valid for reads and
            // writes.
            match unsafe { kern_miri_user_step(ctx, &mut self.general, out.as_mut_ptr()) } {
                0 => return UserTrap::Syscall,
                1 => {
                    let [addr, is_write, is_present] = out;
                    return UserTrap::Exception(CpuException::PageFault(RawPageFaultInfo {
                        addr,
                        is_write: is_write != 0,
                        is_present: is_present != 0,
                    }));
                }
                2 => {
                    if let Some(source) = Self::take_interrupt() {
                        return UserTrap::Interrupt(source);
                    }
                }
                kind => panic!("Cannot handle unknown user step: {}", kind),
            }
        }
    }

    /// Stays in user mode for a moment, where local IRQs are enabled, and
    /// returns the interrupt that occurs then.
    fn take_interrupt() -> Option<InterruptSource> {
        IS_IN_USER_MODE.store(true);
        enable_local();
        disable_local();
        IS_IN_USER_MODE.store(false);

        let source = match USER_IRQ_KIND.load() {
            USER_IRQ_TIMER => InterruptSource::Timer,
            USER_IRQ_SOFTWARE => InterruptSource::Software,
            USER_IRQ_EXTERNAL => InterruptSource::External(USER_IRQ_LINE.load()),
            _ => return None,
        };
        USER_IRQ_KIND.store(USER_IRQ_NONE);
        Some(source)
    }

    /// Leaves user mode due to an interrupt if the CPU is in user mode.
    ///
    /// This function must be called from the interrupt entry. It returns whether
    /// the CPU was in user mode.
    pub(in crate::arch) fn try_leave_user_mode(source: InterruptSource) -> bool {
        if !IS_IN_USER_MODE.load() {
            return false;
        }
        IS_IN_USER_MODE.store(false);

        match source {
            InterruptSource::Timer => USER_IRQ_KIND.store(USER_IRQ_TIMER),
            InterruptSource::Software => USER_IRQ_KIND.store(USER_IRQ_SOFTWARE),
            InterruptSource::External(line) => {
                USER_IRQ_KIND.store(USER_IRQ_EXTERNAL);
                USER_IRQ_LINE.store(line);
            }
        }
        true
    }
}
