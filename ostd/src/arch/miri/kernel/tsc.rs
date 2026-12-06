// SPDX-License-Identifier: MPL-2.0

//! The TSC frequency.
//!
//! This is `arch/x86/kernel/tsc.rs` without its last resort, calibration
//! against the PIT, which KMiri's machine does not have: KMiri's CPUID reports
//! the frequency.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::info;

pub(in crate::arch) static TSC_FREQ: AtomicU64 = AtomicU64::new(0);

pub(in crate::arch) fn init_tsc_freq() {
    use super::kvm_clock::determine_tsc_freq as determine_tsc_freq_via_kvmclock;
    use crate::arch::cpu::cpuid::query_tsc_freq as determine_tsc_freq_via_cpuid;

    let tsc_freq = determine_tsc_freq_via_kvmclock()
        .or_else(determine_tsc_freq_via_cpuid)
        .expect("KMiri's CPUID reports the TSC frequency");
    TSC_FREQ.store(tsc_freq, Ordering::Relaxed);
    info!("TSC frequency: {:?} Hz", tsc_freq);
}
