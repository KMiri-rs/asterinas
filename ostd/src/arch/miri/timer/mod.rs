// SPDX-License-Identifier: MPL-2.0

//! The timer support.

use spin::Once;

use crate::{arch::trap::TrapFrame, irq::IrqLine, timer::TIMER_FREQ};

unsafe extern "Rust" {
    /// Returns the time since the machine started, in nanoseconds. All CPUs
    /// read the same clock.
    fn kern_miri_time_now() -> u64;

    /// Sets the timer of the current CPU. Its interrupt is pending as long as
    /// the time is `deadline` or later, i.e., until the timer is set again.
    fn kern_miri_timer_set(deadline: u64);
}

pub(super) const NANOS_PER_SEC: u64 = 1_000_000_000;

const TIMER_INTERVAL: u64 = NANOS_PER_SEC / TIMER_FREQ;

pub(super) static TIMER_IRQ: Once<IrqLine> = Once::new();

/// Initializes the timer module on the BSP.
///
/// # Safety
///
/// This function is safe to call on the following conditions:
///  1. It is called once and at most once at a proper timing in the boot context
///     of the BSP.
///  2. It is called before any other public functions of this module is called.
pub(super) unsafe fn init_on_bsp() {
    TIMER_IRQ.call_once(|| {
        let mut timer_irq = IrqLine::alloc().unwrap();
        timer_irq.on_active(timer_callback);

        timer_irq
    });

    set_next_timer();
}

/// Initializes the timer on this AP.
///
/// # Safety
///
/// This function must be called on an AP that hasn't called this function.
pub(super) unsafe fn init_on_ap() {
    set_next_timer();
}

fn timer_callback(trapframe: &TrapFrame) {
    crate::timer::call_timer_callback_functions(trapframe);

    set_next_timer();
}

fn set_next_timer() {
    // SAFETY: The interrupt runs the callbacks of `TIMER_IRQ`, which are safe
    // to run at any time.
    unsafe { kern_miri_timer_set(now() + TIMER_INTERVAL) };
}

/// Clears the pending interrupt of the timer without handling it.
///
/// The timer stops until `TIMER_IRQ` is handled, which sets it again.
pub(super) fn clear_pending() {
    // SAFETY: Stopping the timer does not affect memory safety.
    unsafe { kern_miri_timer_set(u64::MAX) };
}

/// Returns the time since the machine started, in nanoseconds.
pub(super) fn now() -> u64 {
    // SAFETY: Reading the clock has no side effects.
    unsafe { kern_miri_time_now() }
}
