// SPDX-License-Identifier: MPL-2.0

//! Device interrupt lines.

use alloc::collections::btree_map::{BTreeMap, Entry};
use core::{
    fmt,
    ops::{Deref, DerefMut},
};

use spin::Once;

use crate::{
    Error, Result,
    arch::irq::{HwIrqLine, InterruptSource},
    irq::IrqLine,
    sync::{LocalIrqDisabled, SpinLock},
};

unsafe extern "Rust" {
    /// Masks or unmasks the interrupt line `line`. All lines are masked at
    /// first.
    fn kern_miri_irq_line_set_masked(line: u32, masked: bool);

    /// Completes the interrupt on the line `line`: from its delivery until
    /// then, the line does not deliver again.
    fn kern_miri_irq_line_ack(line: u32);
}

/// The [`IrqChip`] singleton.
pub static IRQ_CHIP: Once<IrqChip> = Once::new();

/// Initializes the IRQ chip on the BSP.
pub(in crate::arch) fn init_on_bsp() {
    IRQ_CHIP.call_once(|| IrqChip {
        irq_nums: SpinLock::new(BTreeMap::new()),
    });
}

/// An IRQ chip.
///
/// This abstracts the interrupt lines of KMiri's machine, allowing device
/// drivers to enable [`IrqLine`]s (via [`map_line_to`]). All interrupt lines
/// deliver to the BSP.
///
/// [`map_line_to`]: Self::map_line_to
pub struct IrqChip {
    /// The IRQ numbers to which the interrupt lines are mapped.
    irq_nums: SpinLock<BTreeMap<u32, u8>, LocalIrqDisabled>,
}

impl IrqChip {
    /// Maps the interrupt line `line` of the machine to an IRQ line.
    pub fn map_line_to(&self, line: u32, irq_line: IrqLine) -> Result<MappedIrqLine> {
        let mut irq_nums = self.irq_nums.lock();

        let Entry::Vacant(entry) = irq_nums.entry(line) else {
            return Err(Error::AccessDenied);
        };
        entry.insert(irq_line.num());

        // SAFETY: The interrupt runs the callbacks of the IRQ line, which are
        // safe to run at any time.
        unsafe { kern_miri_irq_line_set_masked(line, false) };

        Ok(MappedIrqLine { irq_line, line })
    }

    /// Returns the IRQ line to which the interrupt line `line` is mapped.
    pub(in crate::arch) fn hw_irq_line(&self, line: u32) -> Option<HwIrqLine> {
        let irq_num = *self.irq_nums.lock().get(&line)?;
        Some(HwIrqLine::new(irq_num, InterruptSource::External(line)))
    }

    /// Unmaps an IRQ line from the IRQ chip.
    fn unmap_irq_line(&self, mapped_irq_line: &MappedIrqLine) {
        let mut irq_nums = self.irq_nums.lock();

        // SAFETY: Masking an interrupt line does not affect memory safety.
        unsafe { kern_miri_irq_line_set_masked(mapped_irq_line.line, true) };
        irq_nums.remove(&mapped_irq_line.line);
    }
}

/// Acknowledges the completion of an interrupt.
pub(in crate::arch) fn complete_interrupt(line: u32) {
    // SAFETY: Completing an interrupt does not affect memory safety.
    unsafe { kern_miri_irq_line_ack(line) };
}

/// An [`IrqLine`] mapped to an interrupt line managed by the [`IRQ_CHIP`].
///
/// When the object is dropped, the IRQ line will be unmapped by the IRQ chip.
pub struct MappedIrqLine {
    irq_line: IrqLine,
    line: u32,
}

impl fmt::Debug for MappedIrqLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MappedIrqLine")
            .field("irq_line", &self.irq_line)
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

impl Deref for MappedIrqLine {
    type Target = IrqLine;

    fn deref(&self) -> &Self::Target {
        &self.irq_line
    }
}

impl DerefMut for MappedIrqLine {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.irq_line
    }
}

impl Drop for MappedIrqLine {
    fn drop(&mut self) {
        IRQ_CHIP.get().unwrap().unmap_irq_line(self)
    }
}
