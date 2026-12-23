// SPDX-License-Identifier: MPL-2.0

//! The contexts that a trap saves.

use crate::{
    arch::{
        cpu::context::{CpuException, RawPageFaultInfo, UserEntry, UserPosition},
        irq::InterruptSource,
    },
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
    /// `ctx` tells the user context from the others. Interrupts are disabled
    /// before and after, and enabled while the program runs. One that arrives
    /// then is taken, and is the reason.
    fn kern_miri_user_step(ctx: usize, pos: *mut UserPosition, why: *mut UserEntry);
}

impl RawUserContext {
    /// Goes to user space with the context, and comes back when a trap occurs.
    ///
    /// On return, the context will be reset to the status before the trap.
    /// Local IRQs are disabled on entry, enabled in user space and disabled on
    /// return.
    pub(in crate::arch) fn run(&mut self, _guard: &DisabledLocalIrqGuard) -> UserTrap {
        // The context of a task stays at the same address.
        let ctx = core::ptr::from_ref(self).addr();

        // SAFETY: Both `self.position` and `self.entry` are valid for reads and
        // writes.
        unsafe { kern_miri_user_step(ctx, &mut self.position, &mut self.entry) };
        match self.entry.kind {
            UserEntry::SYSCALL => {
                // The program has taken the values, maybe as the arguments of a
                // signal handler. The return value is only the first of them.
                self.position.values = [0; 4];
                UserTrap::Syscall
            }
            UserEntry::PAGE_FAULT => {
                let [addr, is_write, is_present, ..] = self.entry.words;
                UserTrap::Exception(CpuException::PageFault(RawPageFaultInfo {
                    addr,
                    is_write: is_write != 0,
                    is_present: is_present != 0,
                }))
            }
            UserEntry::INTERRUPT => {
                let [kind, line, ..] = self.entry.words;
                UserTrap::Interrupt(InterruptSource::new(kind as u32, line as u32))
            }
            kind => panic!("cannot handle the user program entering the kernel for {}", kind),
        }
    }
}
