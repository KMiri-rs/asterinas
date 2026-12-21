// SPDX-License-Identifier: MPL-2.0

//! Power management.

use crate::power::ExitCode;

unsafe extern "Rust" {
    /// Ends the run of the machine. KMiri exits with `code`, for which 0 means
    /// success. 1 and 101 are the exit codes of KMiri's own failures.
    fn kern_miri_power_off(code: u32) -> !;
}

/// Attempts to power off the system using an architecture-specific mechanism.
///
/// On KMiri, this function ends the run of the machine and does not return.
pub fn try_poweroff(code: ExitCode) {
    let code = match code {
        ExitCode::Success => 0,
        ExitCode::Failure => 2,
    };

    // SAFETY: Powering off the machine does not affect memory safety.
    unsafe { kern_miri_power_off(code) }
}

/// Attempts to restart the system using an architecture-specific mechanism.
///
/// On KMiri, a restart ends the run of the machine, as it does under QEMU's
/// `-no-reboot`, with which the other platforms run.
pub fn try_restart(code: ExitCode) {
    try_poweroff(code);
}
