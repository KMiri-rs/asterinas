// SPDX-License-Identifier: MPL-2.0
//
// The original source code is from [trapframe-rs](https://github.com/rcore-os/trapframe-rs),
// which is released under the following license:
//
// SPDX-License-Identifier: MIT
//
// Copyright (c) 2020 - 2024 Runji Wang
//
// We make the following new changes:
// * Implement the `trap_handler` of Asterinas.
//
// These changes are released under the following license:
//
// SPDX-License-Identifier: MPL-2.0

//! Handles trap.

use spin::Once;

use crate::{
    arch::{
        cpu::context::{CpuException, GeneralRegs},
        irq::{HwIrqLine, disable_local, enable_local},
    },
    cpu::PrivilegeLevel,
    irq::{DisabledLocalIrqGuard, call_irq_callback_functions},
    mm::{
        MAX_USERSPACE_VADDR,
        fault::{TrapFrameApi, handle_user_page_fault},
    },
};

/// Trap frame of kernel interrupt
///
/// # Trap handler
///
/// You need to define a handler function like this:
///
/// ```
/// // SAFETY: The name does not collide with other symbols.
/// #[unsafe(no_mangle)]
/// extern "sysv64" fn trap_handler(tf: &mut TrapFrame) {
///     match tf.trap_num {
///         3 => {
///             println!("TRAP: BreakPoint");
///             tf.rip += 1;
///         }
///         _ => panic!("TRAP: {:#x?}", tf),
///     }
/// }
/// ```
#[derive(Debug, Default, Clone, Copy)]
#[repr(C)]
#[expect(missing_docs)]
pub struct TrapFrame {
    // Pushed by 'trap.S'
    pub rax: usize,
    pub rbx: usize,
    pub rcx: usize,
    pub rdx: usize,
    pub rsi: usize,
    pub rdi: usize,
    pub rbp: usize,
    pub rsp: usize,
    pub r8: usize,
    pub r9: usize,
    pub r10: usize,
    pub r11: usize,
    pub r12: usize,
    pub r13: usize,
    pub r14: usize,
    pub r15: usize,
    pub _pad: usize,

    pub trap_num: usize,
    pub error_code: usize,

    // Pushed by CPU
    pub rip: usize,
    pub cs: usize,
    pub rflags: usize,
}

impl TrapFrameApi for TrapFrame {
    fn set_instruction_pointer(&mut self, ip: usize) {
        self.rip = ip;
    }

    fn instruction_pointer(&self) -> usize {
        self.rip
    }
}

/// Userspace context.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct RawUserContext {
    pub(super) general: GeneralRegs,
    pub(super) rflags: usize,
    pub(super) trap_num: usize,
    pub(super) error_code: usize,
}

impl RawUserContext {
    /// Goes to user space with the context, and comes back when a trap occurs.
    ///
    /// The IRQ guard ensures that local IRQs are disabled on entry, and they
    /// are disabled on return, as on x86, where `iret` or `sysret` restores
    /// the user RFLAGS, whose IF is set, and the trap clears it again.
    ///
    /// Under KMiri the user program is the `[[user.step]]` script of the
    /// KMiri config, and `kern_miri_user_step` returns what it does next. A
    /// system call returns with `trap_num` 0x100 and the registers of the
    /// x86-64 system call convention, a page fault with `trap_num` 14, CR2 and
    /// its error code, and an interrupt with its vector in `trap_num`.
    pub(in crate::arch) fn run(&mut self, _guard: &DisabledLocalIrqGuard) {
        unsafe extern "Rust" {
            /// Returns 0 for a system call (`out[0]` the number, `out[1..7]`
            /// the arguments), 1 for a page fault (`out[0]` the address,
            /// `out[1]` whether it is a write, `out[2]` whether the page is
            /// present), 2 when the program ran for a while without
            /// entering the kernel, or 4 when it returned (`ret`) from a
            /// function that the kernel called (a signal handler) to `*pc`.
            /// `prev_ret` is the result of the last system call, and
            /// `out[3..6]` hold `rdi`, `rsi`, `rdx`, where the kernel passes
            /// the arguments of a signal handler. `ctx` tells this user
            /// context from the others,
            /// and `*pc` is its program counter: KMiri finds the program's
            /// place in its steps by it, and sets it to the place of the
            /// step it returns.
            fn kern_miri_user_step(
                ctx: usize,
                pc: *mut usize,
                prev_ret: usize,
                out: *mut [usize; 7],
            ) -> usize;
        }
        const SYSCALL_TRAPNUM: usize = 0x100;
        const PAGE_FAULT_TRAPNUM: usize = 14;

        loop {
            // `out[3..6]`: the registers in which the kernel passes the
            // arguments of a signal handler that it calls in the program.
            let g = &self.general;
            let mut out = [0, 0, 0, g.rdi, g.rsi, g.rdx, 0];
            // The kernel keeps one `UserContext` for each user thread, in
            // place: a fork clones it (`rip` included) for the child.
            let ctx = core::ptr::from_ref(self).addr();
            // SAFETY: `pc` is valid for reads and writes, and `out` for writes.
            match unsafe {
                kern_miri_user_step(ctx, &mut self.general.rip, self.general.rax, &mut out)
            } {
                0 => {
                    let [nr, a0, a1, a2, a3, a4, a5] = out;
                    // The `syscall` instruction is 2 bytes long, and the
                    // kernel returns to the address after it. As on x86, it
                    // saves that address in RCX and RFLAGS in R11.
                    self.general.rip += 2;
                    self.general.rcx = self.general.rip;
                    self.general.r11 = self.general.rflags;
                    self.general.rax = nr;
                    self.general.rdi = a0;
                    self.general.rsi = a1;
                    self.general.rdx = a2;
                    self.general.r10 = a3;
                    self.general.r8 = a4;
                    self.general.r9 = a5;
                    self.trap_num = SYSCALL_TRAPNUM;
                    self.error_code = 0;
                    return;
                }
                1 => {
                    // The error code of a page fault: P (bit 0), W/R (bit 1), U/S (bit 2).
                    let [addr, write, present, ..] = out;
                    CR2.store(addr);
                    self.trap_num = PAGE_FAULT_TRAPNUM;
                    self.error_code = present | (write << 1) | (1 << 2);
                    return;
                }
                2 => {
                    // The program ran in user mode, where IF is set: the
                    // interrupts that became pending meanwhile arrive there.
                    // The first one traps out of user mode (`miri_dispatch_irq`).
                    IN_USER_MODE.store(true);
                    enable_local();
                    disable_local();
                    IN_USER_MODE.store(false);
                    let vector = USER_IRQ_VECTOR.load();
                    if vector != 0 {
                        USER_IRQ_VECTOR.store(0);
                        self.trap_num = vector;
                        self.error_code = 0;
                        return;
                    }
                }
                4 => {
                    // `ret` popped the return address off the user stack:
                    // the kernel's signal frame is above it.
                    self.general.rsp += 8;
                }
                kind => panic!("unknown user step {kind}"),
            }
        }
    }
}

crate::cpu_local_cell! {
    /// Whether this CPU runs the user program: in the window of `RawUserContext::run`
    /// where pending interrupts arrive in user mode.
    static IN_USER_MODE: bool = false;
    /// The vector of the interrupt that trapped out of user mode, or 0.
    static USER_IRQ_VECTOR: usize = 0;
}

/// Handle traps (only from kernel).
// SAFETY: The name does not collide with other symbols.
#[unsafe(no_mangle)]
unsafe extern "sysv64" fn trap_handler(f: &mut TrapFrame) {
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
    let was_irq_enabled =
        f.rflags as u64 & x86_64::registers::rflags::RFlags::INTERRUPT_FLAG.bits() > 0;

    let cpu_exception = CpuException::new(f.trap_num, f.error_code);
    match cpu_exception {
        #[cfg(feature = "cvm_guest")]
        Some(CpuException::VirtualizationException) => {}
        Some(page_fault @ CpuException::PageFault(raw_page_fault_info)) => {
            enable_local_if(was_irq_enabled);
            crate::mm::fault::handle_user_page_fault(f, &page_fault, raw_page_fault_info.addr);
            disable_local_if(was_irq_enabled);
        }
        Some(exception) => {
            enable_local_if(was_irq_enabled);
            panic!(
                "Cannot handle kernel CPU exception: {:#x?}; trapframe: {:#x?}",
                exception, f
            );
        }
        None => {
            call_irq_callback_functions(
                f,
                &HwIrqLine::new(f.trap_num as u8),
                PrivilegeLevel::Kernel,
            );
        }
    }
}

/// Dispatches a KMiri-injected external interrupt through the native
/// `trap_handler`, mirroring `trap.S`'s `call trap_handler` on real x86.
///
/// The synthesized [`TrapFrame`] carries the interrupt vector in `trap_num`
/// and sets the IF bit in `rflags`: the interpreter only delivers interrupts
/// while simulated local IRQs are enabled, so the pre-trap IF state is
/// always "enabled" here (`was_irq_enabled` consistency in `trap_handler`).
pub(in crate::arch) fn miri_dispatch_irq(trap_num: u8) {
    // An interrupt in user mode leaves user mode: as on x86, where the trap
    // saves the user registers and `RawUserContext::run` returns with the
    // vector in `trap_num`, and `UserContext::execute` calls the IRQ
    // callbacks with `PrivilegeLevel::User`. On return, KMiri's `iret`
    // restores IF, which x86 leaves clear in the kernel until `execute`
    // turns it on: an interrupt that is also pending by then arrives before
    // the callbacks of this one, not after.
    if IN_USER_MODE.load() {
        IN_USER_MODE.store(false);
        USER_IRQ_VECTOR.store(trap_num as usize);
        return;
    }
    let mut f = TrapFrame {
        trap_num: trap_num as usize,
        rflags: x86_64::registers::rflags::RFlags::INTERRUPT_FLAG.bits() as usize,
        ..TrapFrame::default()
    };
    // SAFETY: The frame is a well-formed external-interrupt frame (vector >= 32,
    // error code 0); `trap_handler` takes the `None` exception branch and only
    // passes the frame to IRQ callbacks.
    unsafe { trap_handler(&mut f) };
}

crate::cpu_local_cell! {
    /// This CPU's CR2 register: the address of the last page fault.
    static CR2: usize = 0;
}

/// Reads this CPU's CR2 register.
pub(in crate::arch) fn read_cr2() -> usize {
    CR2.load()
}

/// Raises a page fault at the instruction `ip` on an access to `addr`, with the
/// x86 `error_code`, as the CPU does: it writes `addr` to CR2, saves RFLAGS and
/// enters `trap_handler` through an interrupt gate, which disables local IRQs;
/// `iretq` restores RFLAGS. Returns the instruction pointer that the handler
/// leaves in the trap frame, where execution continues.
pub(in crate::arch) fn raise_page_fault(ip: usize, addr: usize, error_code: usize) -> usize {
    let was_irq_enabled = crate::arch::irq::is_local_enabled();
    disable_local();
    CR2.store(addr);
    let mut f = TrapFrame {
        trap_num: 14,
        error_code,
        rip: ip,
        rflags: if was_irq_enabled {
            x86_64::registers::rflags::RFlags::INTERRUPT_FLAG.bits() as usize
        } else {
            0
        },
        ..TrapFrame::default()
    };
    // SAFETY: The frame is a well-formed page fault frame (vector 14) of the
    // kernel, raised by an instruction of the translated fallible routines,
    // which all have exception table entries.
    unsafe { trap_handler(&mut f) };
    if was_irq_enabled {
        enable_local();
    }
    f.rip
}

#[expect(clippy::type_complexity)]
static USER_PAGE_FAULT_HANDLER: Once<fn(&CpuException) -> Result<(), ()>> = Once::new();

/// Injects a custom handler for page faults that occur in the kernel and
/// are caused by user-space address.
pub fn inject_user_page_fault_handler(handler: fn(info: &CpuException) -> Result<(), ()>) {
    USER_PAGE_FAULT_HANDLER.call_once(|| handler);
}

pub(crate) unsafe fn init_on_cpu() {}

/// User-space code segment selector value: that of the x86 GDT
/// (`arch/x86/trap/gdt.rs`), whose user code segment is entry 6, at
/// privilege level 3. User contexts of this x86 machine carry it.
pub const USER_CS_VALUE: usize =
    x86_64::structures::gdt::SegmentSelector::new(6, x86_64::PrivilegeLevel::Ring3).0 as usize;
/// User-space stack segment selector value: that of the x86 GDT, whose user
/// data segment is entry 5, at privilege level 3.
pub const USER_SS_VALUE: usize =
    x86_64::structures::gdt::SegmentSelector::new(5, x86_64::PrivilegeLevel::Ring3).0 as usize;
