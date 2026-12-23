// SPDX-License-Identifier: MPL-2.0

//! The contexts that a trap saves.

use crate::{
    arch::{
        cpu::context::{CpuException, RawPageFaultInfo, UserEntry, UserPosition},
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

/// What the kernel keeps of a user program while it is not running.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(in crate::arch) struct RawUserContext {
    /// Where the program goes on.
    pub(in crate::arch) position: UserPosition,
    /// Why it entered the kernel.
    pub(in crate::arch) entry: UserEntry,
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
    /// Runs the user program from `pos` until it needs the kernel, and sets
    /// `why` to the reason.
    ///
    /// `ctx` tells the user context from the others. If the program ran for a
    /// while or is interrupted, interrupts should be enabled for a while
    /// before it continues.
    fn kern_miri_user_step(ctx: usize, pos: *mut UserPosition, why: *mut UserEntry);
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

        loop {
            // SAFETY: Both `self.position` and `self.entry` are valid for reads
            // and writes.
            unsafe { kern_miri_user_step(ctx, &mut self.position, &mut self.entry) };
            match self.entry.kind {
                UserEntry::SYSCALL => {
                    // The program has taken the values, maybe as the arguments of a
                    // signal handler. The return value is only the first of them.
                    self.position.values = [0; 4];
                    return UserTrap::Syscall;
                }
                UserEntry::PAGE_FAULT => {
                    let [addr, is_write, is_present, ..] = self.entry.words;
                    return UserTrap::Exception(CpuException::PageFault(RawPageFaultInfo {
                        addr,
                        is_write: is_write != 0,
                        is_present: is_present != 0,
                    }));
                }
                UserEntry::INTERRUPT => {
                    if let Some(source) = Self::take_interrupt() {
                        return UserTrap::Interrupt(source);
                    }
                }
                kind => panic!("cannot handle the user program entering the kernel for {}", kind),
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
