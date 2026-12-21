// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::prelude::*;

/// Rejects the system call: the state that it sets does not exist on KMiri's CPUs.
///
/// It is only there because KMiri borrows the system call numbers of a platform that has it.
/// A thread sets its thread-local storage pointer with `clone`.
pub(super) fn sys_arch_prctl(_code: u64, _addr: usize, _ctx: &Context) -> Result<SyscallReturn> {
    return_errno_with_message!(Errno::ENOSYS, "KMiri's CPUs do not have segments");
}
