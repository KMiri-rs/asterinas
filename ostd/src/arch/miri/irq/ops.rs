// SPDX-License-Identifier: MPL-2.0

//! Interrupt operations.

unsafe extern "Rust" {
    /// Returns whether interrupts are enabled on the current CPU.
    fn kern_miri_irq_is_enabled() -> bool;

    /// Enables interrupts on the current CPU.
    fn kern_miri_irq_enable();

    /// Disables interrupts on the current CPU.
    fn kern_miri_irq_disable();

    /// Halts the current CPU until an interrupt for it is pending, whether or
    /// not interrupts are enabled. If `enable_irq` is set, interrupts are
    /// enabled in the same step.
    fn kern_miri_wait_for_interrupt(enable_irq: bool);

    /// Halts the current CPU forever. No interrupt wakes it up.
    fn kern_miri_cpu_stop() -> !;
}

// FIXME: Mark this as unsafe. See
// <https://github.com/asterinas/asterinas/issues/1120#issuecomment-2748696592>.
pub(crate) fn enable_local() {
    // SAFETY: The safety is upheld by the caller.
    unsafe { kern_miri_irq_enable() }
}

/// Enables local IRQs and halts the CPU to wait for interrupts.
///
/// This method guarantees that no interrupts can occur in the middle. In other words, IRQs must
/// either have been processed before this method is called, or they must wake the CPU up from the
/// halting state.
//
// FIXME: Mark this as unsafe. See
// <https://github.com/asterinas/asterinas/issues/1120#issuecomment-2748696592>.
pub(crate) fn enable_local_and_halt() {
    // SAFETY: The safety is upheld by the caller.
    unsafe { kern_miri_wait_for_interrupt(true) }
}

pub(crate) fn disable_local() {
    // SAFETY: Disabling interrupts does not affect memory safety.
    unsafe { kern_miri_irq_disable() }
}

/// Disables local IRQs and halts the CPU forever.
pub(crate) fn disable_local_and_halt() -> ! {
    disable_local();
    // SAFETY: Halting the CPU does not affect memory safety.
    unsafe { kern_miri_cpu_stop() }
}

pub(crate) fn is_local_enabled() -> bool {
    // SAFETY: Reading the interrupt state has no side effects.
    unsafe { kern_miri_irq_is_enabled() }
}
