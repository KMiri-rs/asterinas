// SPDX-License-Identifier: MPL-2.0

use core::fmt;

use ostd::{
    arch::cpu::context::{CpuException, UserContext, UserEntry, UserPosition},
    cpu::PinCurrentCpu,
    mm::Vaddr,
    task::DisabledPreemptGuard,
};

use crate::{
    cpu::LinuxAbi,
    process::signal::c_types::ucontext_t,
    vm::{perms::VmPerms, vmar::PageFaultInfo},
};

impl LinuxAbi for UserContext {
    fn syscall_num(&self) -> usize {
        self.entry().words[0]
    }

    fn syscall_ret(&self) -> usize {
        self.position().values[0]
    }

    fn set_syscall_ret(&mut self, ret: usize) {
        self.position_mut().values[0] = ret;
    }

    fn syscall_args(&self) -> [usize; 6] {
        let [_nr, args @ ..] = self.entry().words;
        args
    }
}

/// Represents the context of a signal handler.
///
/// This contains the context saved before a signal handler is invoked; it will be restored by
/// `sys_rt_sigreturn`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod)]
pub(crate) struct SigContext {
    pc: usize,
    sp: usize,
    tls: usize,
    values: [usize; 4],
    entry_kind: usize,
    entry_words: [usize; 7],
    fpu_context_addr: Vaddr,
}

// The stack pointer is 16-byte aligned when a signal handler starts and
// `sys_rt_sigreturn` takes it as the address of the `ucontext_t`, which
// therefore must not need padding after it.
const _: () = assert!(size_of::<ucontext_t>() % 16 == 0);

impl SigContext {
    pub(crate) fn copy_user_regs_to(&self, dst: &mut UserContext) {
        *dst.position_mut() = UserPosition {
            pc: self.pc,
            sp: self.sp,
            tls: self.tls,
            values: self.values,
        };
        // Why the program entered the kernel then: the handler, too, entered it
        // since.
        *dst.entry_mut() = UserEntry {
            kind: self.entry_kind,
            words: self.entry_words,
        };
    }

    pub(crate) fn copy_user_regs_from(&mut self, src: &UserContext) {
        let UserPosition {
            pc,
            sp,
            tls,
            values,
        } = *src.position();
        let UserEntry { kind, words } = *src.entry();
        *self = Self {
            pc,
            sp,
            tls,
            values,
            entry_kind: kind,
            entry_words: words,
            ..*self
        };
    }

    pub(crate) fn fpu_context_addr(&self) -> Vaddr {
        self.fpu_context_addr
    }

    pub(crate) fn set_fpu_context_addr(&mut self, addr: Vaddr) {
        self.fpu_context_addr = addr;
    }
}

impl TryFrom<&CpuException> for PageFaultInfo {
    // [`Err`] indicates that the [`CpuException`] is not a page fault, with no
    // additional error information.
    type Error = ();

    fn try_from(value: &CpuException) -> Result<Self, ()> {
        let CpuException::PageFault(raw_info) = value;

        let required_perms = if raw_info.is_write {
            // Writable pages must also be readable.
            VmPerms::READ | VmPerms::WRITE
        } else {
            VmPerms::READ
        };

        Ok(PageFaultInfo::new(raw_info.addr, required_perms))
    }
}

/// CPU information to be shown in `/proc/cpuinfo`.
///
/// Different CPUs may have different information, such as the core ID. Therefore, [`Self::new`]
/// should be called on every CPU.
pub(crate) struct CpuInformation {
    processor: u32,
}

impl CpuInformation {
    /// Constructs the information for the current CPU.
    pub(crate) fn new(guard: &DisabledPreemptGuard) -> Self {
        Self {
            processor: guard.current_cpu().into(),
        }
    }
}

impl fmt::Display for CpuInformation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "processor\t: {}", self.processor)
    }
}
