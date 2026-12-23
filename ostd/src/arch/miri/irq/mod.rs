// SPDX-License-Identifier: MPL-2.0

//! Interrupts.

pub(super) mod chip;
pub(super) mod ipi;
mod ops;
mod remapping;

pub use chip::{IRQ_CHIP, IrqChip, MappedIrqLine};
pub(crate) use ipi::{HwCpuId, send_ipi};
pub(crate) use ops::{
    disable_local, disable_local_and_halt, enable_local, enable_local_and_halt, is_local_enabled,
};
pub(crate) use remapping::IrqRemapping;

pub(crate) const IRQ_NUM_MIN: u8 = 0;
pub(crate) const IRQ_NUM_MAX: u8 = 255;

/// An IRQ line with additional information that helps acknowledge the interrupt
/// on hardware.
pub(crate) struct HwIrqLine {
    irq_num: u8,
    source: InterruptSource,
}

/// The source of an interrupt, as KMiri tells it when delivering the interrupt.
#[derive(Clone, Copy, Debug)]
pub(super) enum InterruptSource {
    /// The timer of the current CPU.
    Timer,
    /// An inter-processor interrupt.
    Software,
    /// A device, by the number of its interrupt line.
    External(u32),
}

impl InterruptSource {
    /// The source that KMiri tells as `kind` and `line`, where `line` is the
    /// interrupt line if the interrupt is from a device.
    pub(super) fn new(kind: u32, line: u32) -> Self {
        match kind {
            0 => Self::Timer,
            1 => Self::Software,
            2 => Self::External(line),
            _ => panic!("cannot handle unknown interrupt: {}", kind),
        }
    }
}

impl HwIrqLine {
    pub(super) fn new(irq_num: u8, source: InterruptSource) -> Self {
        Self { irq_num, source }
    }

    pub(crate) fn irq_num(&self) -> u8 {
        self.irq_num
    }

    pub(crate) fn ack(&self) {
        match self.source {
            // The timer interrupt is pending until the timer is set again,
            // which `timer_callback` has done.
            InterruptSource::Timer => {}
            // The delivery has cleared the pending state.
            InterruptSource::Software => {}
            InterruptSource::External(line) => chip::complete_interrupt(line),
        }
    }
}
