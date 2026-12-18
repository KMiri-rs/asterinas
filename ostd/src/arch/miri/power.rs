// SPDX-License-Identifier: MPL-2.0

//! Power management.

use crate::power::ExitCode;

/// Attempts to power off the system using an architecture-specific mechanism.
///
/// On the KMiri machine this ends the run, with the exit status 0 for
/// [`ExitCode::Success`] and 1 for [`ExitCode::Failure`].
pub fn try_poweroff(code: ExitCode) {
    unsafe extern "C" {
        fn kern_miri_semihosting(op: usize, param: *const usize) -> usize;
    }
    const SYS_EXIT: usize = 0x18;
    const ADP_STOPPED_APPLICATION_EXIT: usize = 0x20026;

    let (name, status) = match code {
        ExitCode::Success => ("Success", 0),
        ExitCode::Failure => ("Failure", 1),
    };
    crate::miri_println!("power off: {name}");
    let block = [ADP_STOPPED_APPLICATION_EXIT, status];
    // SAFETY: `block` holds the two words that `SYS_EXIT` reads.
    unsafe { kern_miri_semihosting(SYS_EXIT, block.as_ptr()) };
}

/// Attempts to restart the system using an architecture-specific mechanism.
///
/// On the KMiri machine, this function does nothing and returns.
pub fn try_restart(_code: ExitCode) {}
