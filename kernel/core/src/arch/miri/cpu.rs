// SPDX-License-Identifier: MPL-2.0

use core::fmt;

use ostd::{
    arch::cpu::context::{CpuException, GeneralRegs, UserContext},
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
        self.general_regs().nr
    }

    fn syscall_ret(&self) -> usize {
        self.general_regs().ret[0]
    }

    fn set_syscall_ret(&mut self, ret: usize) {
        self.general_regs_mut().ret[0] = ret;
    }

    fn syscall_args(&self) -> [usize; 6] {
        self.general_regs().args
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
    nr: usize,
    args: [usize; 6],
    ret: [usize; 4],
    fpu_context_addr: Vaddr,
    _reserved: usize,
}

// The stack pointer is 16-byte aligned when a signal handler starts and
// `sys_rt_sigreturn` takes it as the address of the `ucontext_t`, which
// therefore must not need padding after it.
const _: () = assert!(size_of::<ucontext_t>() % 16 == 0);

impl SigContext {
    pub(crate) fn copy_user_regs_to(&self, dst: &mut UserContext) {
        *dst.general_regs_mut() = GeneralRegs {
            pc: self.pc,
            sp: self.sp,
            tls: self.tls,
            nr: self.nr,
            args: self.args,
            ret: self.ret,
        };
    }

    pub(crate) fn copy_user_regs_from(&mut self, src: &UserContext) {
        let GeneralRegs {
            pc,
            sp,
            tls,
            nr,
            args,
            ret,
        } = *src.general_regs();
        *self = Self {
            pc,
            sp,
            tls,
            nr,
            args,
            ret,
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
