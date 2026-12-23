// SPDX-License-Identifier: MPL-2.0

use ostd::arch::cpu::context::{CpuException, UserContext};

use crate::{
    process::signal::{SignalContext, sig_num::SigNum, signals::fault::FaultSignal},
    thread::exception::ToFaultSignal,
};

impl SignalContext for UserContext {
    fn set_arguments(&mut self, sig_num: SigNum, siginfo_addr: usize, ucontext_addr: usize) {
        // The return value of an interrupted system call was in the same place. The
        // signal frame has it already.
        self.position_mut().values[..3].copy_from_slice(&[
            sig_num.as_u8() as usize,
            siginfo_addr,
            ucontext_addr,
        ]);
    }
}

impl ToFaultSignal for CpuException {
    fn to_fault_signal(&self, _user_ctx: &UserContext) -> Option<FaultSignal> {
        use crate::process::signal::constants::*;

        let CpuException::PageFault(raw_info) = self;

        // FIXME: The code should depend on whether the faulting address is covered by a
        // mapping, not just on whether the page is present.
        let code = if raw_info.is_present {
            SEGV_ACCERR
        } else {
            SEGV_MAPERR
        };

        Some(FaultSignal::new(SIGSEGV, code, Some(raw_info.addr as u64)))
    }
}
