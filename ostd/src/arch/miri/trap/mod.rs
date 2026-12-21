// SPDX-License-Identifier: MPL-2.0

//! Handles trap.

#[expect(clippy::module_inception)]
mod trap;

pub use trap::TrapFrame;
pub(super) use trap::{RawUserContext, UserTrap};

use crate::{
    arch::{
        cpu::context::{CpuException, RawPageFaultInfo},
        irq::{
            HwIrqLine, IRQ_CHIP, InterruptSource, disable_local, enable_local, is_local_enabled,
        },
        timer::{self, TIMER_IRQ},
    },
    cpu::PrivilegeLevel,
    irq::call_irq_callback_functions,
    mm::Vaddr,
};

unsafe extern "Rust" {
    /// Registers the function that KMiri calls, with interrupts disabled, when
    /// it delivers an interrupt on any CPU. Interrupts are enabled again when
    /// the function returns.
    fn kern_miri_register_irq_entry(entry: fn(kind: u32, line: u32));
}

/// Registers the interrupt entry for all CPUs.
///
/// # Safety
///
/// This function must be called only once on the BSP and before local IRQs are
/// enabled on any CPU.
pub(super) unsafe fn init_on_bsp() {
    // SAFETY: The caller ensures that this is the only call. `irq_entry`
    // handles all kinds of interrupts.
    unsafe { kern_miri_register_irq_entry(irq_entry) };
}

/// Initializes interrupt handling on the current CPU.
///
/// # Safety
///
/// On the current CPU, this function must be called
/// - only once and
/// - before any trap can occur.
pub(crate) unsafe fn init_on_cpu() {
    // `init_on_bsp` has registered the entry for all CPUs.
}

/// The entry of all interrupts.
///
/// `line` is the interrupt line if the interrupt is from a device.
fn irq_entry(kind: u32, line: u32) {
    let source = match kind {
        0 => InterruptSource::Timer,
        1 => InterruptSource::Software,
        2 => InterruptSource::External(line),
        _ => panic!("Cannot handle unknown interrupt: {}", kind),
    };

    // If the interrupt occurs in user mode, `UserContext::execute` handles it.
    if RawUserContext::try_leave_user_mode(source) {
        if let InterruptSource::Timer = source {
            // Interrupts are enabled again when this function returns.
            timer::clear_pending();
        }
        return;
    }

    let f = TrapFrame {
        // KMiri keeps the program counter of the interrupted code to itself.
        pc: 0,
        // Interrupts only occur if local IRQs are enabled.
        is_irq_enabled: true,
    };
    irq_handler(&f, &source);
}

/// Handles interrupts (only from kernel).
//
// As `trap_handler` on other platforms, this is not a Rust ABI function: a
// panic must not unwind to the interrupted code.
extern "C" fn irq_handler(f: &TrapFrame, source: &InterruptSource) {
    handle_irq(f, *source, PrivilegeLevel::Kernel);
}

/// Handles a page fault that occurs in the kernel at `pc`.
///
/// This function returns the program counter where the execution continues.
pub(super) fn raise_page_fault(pc: Vaddr, info: RawPageFaultInfo) -> Vaddr {
    let mut f = TrapFrame {
        pc,
        is_irq_enabled: is_local_enabled(),
    };

    // A trap disables local IRQs. Returning from the trap restores them.
    disable_local();
    trap_handler(&mut f, &CpuException::PageFault(info));
    if f.is_irq_enabled {
        enable_local();
    }

    f.pc
}

/// Handles exceptions (only from kernel).
extern "C" fn trap_handler(f: &mut TrapFrame, exception: &CpuException) {
    fn enable_local_if(cond: bool) {
        if cond {
            enable_local();
        }
    }

    fn disable_local_if(cond: bool) {
        if cond {
            disable_local();
        }
    }

    // The IRQ state before trapping. We need to ensure that the IRQ state
    // during exception handling is consistent with the state before the trap.
    let was_irq_enabled = f.is_irq_enabled;

    enable_local_if(was_irq_enabled);
    match exception {
        CpuException::PageFault(info) => {
            crate::mm::fault::handle_user_page_fault(f, exception, info.addr);
        }
    }
    disable_local_if(was_irq_enabled);
}

pub(super) fn handle_irq(
    trap_frame: &TrapFrame,
    source: InterruptSource,
    priv_level: PrivilegeLevel,
) {
    let hw_irq_line = match source {
        InterruptSource::Timer => HwIrqLine::new(TIMER_IRQ.get().unwrap().num(), source),
        InterruptSource::Software => {
            let ipi_irq_num = super::irq::ipi::IPI_IRQ.get().unwrap().num();
            HwIrqLine::new(ipi_irq_num, source)
        }
        InterruptSource::External(line) => {
            let Some(hw_irq_line) = IRQ_CHIP.get().unwrap().hw_irq_line(line) else {
                // Another CPU unmaps the line after the interrupt is delivered.
                super::irq::chip::complete_interrupt(line);
                return;
            };
            hw_irq_line
        }
    };

    call_irq_callback_functions(trap_frame, &hw_irq_line, priv_level);
}
