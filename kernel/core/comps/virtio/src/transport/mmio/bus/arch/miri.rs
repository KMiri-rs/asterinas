// SPDX-License-Identifier: MPL-2.0

pub(super) use ostd::arch::irq::MappedIrqLine;
use ostd::{
    arch::{boot::mmio_devices, irq::IRQ_CHIP},
    io::IoMem,
    irq::IrqLine,
    warn,
};

use crate::transport::mmio::{MMIO_BUS, bus::common_device::MmioCommonDevice};

pub(super) fn probe_for_device() {
    for mmio_device in mmio_devices() {
        let Ok(io_mem) = IoMem::acquire(mmio_device.base..mmio_device.base + mmio_device.size)
        else {
            warn!(
                "The MMIO region at {:#x} is not available",
                mmio_device.base
            );
            continue;
        };
        if super::validate_mmio_device(&io_mem).is_err() {
            continue;
        }

        let Ok(irq_line) = IrqLine::alloc().and_then(|irq_line| {
            IRQ_CHIP
                .get()
                .unwrap()
                .map_line_to(mmio_device.irq_line, irq_line)
        }) else {
            warn!(
                "The interrupt line {} is not available",
                mmio_device.irq_line
            );
            continue;
        };

        let device = MmioCommonDevice::new(io_mem, irq_line);
        MMIO_BUS.lock().register_mmio_device(device);
    }
}
