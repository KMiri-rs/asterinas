// SPDX-License-Identifier: MPL-2.0

//! CPU information from the CPUID instruction.
//!
//! This is the x86 module (`arch/x86/cpu/cpuid.rs`) for what this arch uses
//! of it, with the instruction executed by KMiri, which answers from the table
//! of the CPU it models.

use core::arch::x86_64::CpuidResult;

use spin::Once;

static MAX_LEAF: Once<u32> = Once::new();
static MAX_HYPERVISOR_LEAF: Once<u32> = Once::new();
static MAX_EXTENDED_LEAF: Once<u32> = Once::new();

#[repr(u32)]
enum Leaf {
    Base = 0x00,

    HypervisorBase = 0x40000000,
    KvmFeatures = 0x40000001,
    ExtBase = 0x80000000,
}

unsafe extern "Rust" {
    /// Executes `cpuid` with `leaf` and `subleaf` on the current CPU and writes
    /// EAX, EBX, ECX and EDX to `regs`.
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

/// Executes the CPUID instruction for the given leaf and subleaf.
///
/// This method will return `None` if the leaf is not supported.
pub fn cpuid(leaf: u32, subleaf: u32) -> Option<CpuidResult> {
    fn raw_cpuid(leaf: u32, subleaf: u32) -> CpuidResult {
        let mut regs = [0; 4];
        // SAFETY: `regs` is valid for writes.
        unsafe { kern_miri_cpuid(leaf, subleaf, &mut regs) };
        let [eax, ebx, ecx, edx] = regs;
        CpuidResult { eax, ebx, ecx, edx }
    }

    let max_leaf = if leaf < Leaf::HypervisorBase as u32 {
        // Standard leaves (0x0000_0000 - 0x3FFF_FFFF)
        *MAX_LEAF.call_once(|| raw_cpuid(Leaf::Base as u32, 0).eax)
    } else if leaf < Leaf::ExtBase as u32 {
        // Hypervisor leaves (0x4000_0000 - 0x7FFF_FFFF)
        *MAX_HYPERVISOR_LEAF.call_once(|| raw_cpuid(Leaf::HypervisorBase as u32, 0).eax)
    } else {
        // Extended leaves (0x8000_0000 - 0xFFFF_FFFF)
        *MAX_EXTENDED_LEAF.call_once(|| raw_cpuid(Leaf::ExtBase as u32, 0).eax)
    };

    if leaf > max_leaf {
        None
    } else {
        Some(raw_cpuid(leaf, subleaf))
    }
}

/// Queries whether the system is running under KVM.
pub(in crate::arch) fn query_if_running_under_kvm() -> bool {
    let Some(signature) = query_hypervisor_signature() else {
        return false;
    };

    matches!(&signature, b"KVMKVMKVM\0\0\0")
}

/// Queries the 12-byte hypervisor signature.
fn query_hypervisor_signature() -> Option<[u8; 12]> {
    let result = cpuid(Leaf::HypervisorBase as u32, 0)?;

    let mut signature = [0u8; 12];
    signature[0..4].copy_from_slice(&result.ebx.to_ne_bytes());
    signature[4..8].copy_from_slice(&result.ecx.to_ne_bytes());
    signature[8..12].copy_from_slice(&result.edx.to_ne_bytes());

    Some(signature)
}

/// Queries if the KVM feature indicated by `bit` is available.
pub(in crate::arch) fn query_kvm_feature(bit: u32) -> bool {
    cpuid(Leaf::KvmFeatures as u32, 0).is_some_and(|result| result.eax & (1 << bit) != 0)
}
