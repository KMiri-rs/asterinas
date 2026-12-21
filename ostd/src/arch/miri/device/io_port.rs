// SPDX-License-Identifier: MPL-2.0

//! I/O port access.
//!
//! KMiri's machine does not have I/O ports. The traits exist because the PCI
//! and virtio drivers name them.

/// A helper trait that implements the read port operation.
pub trait PortRead: Sized {
    /// Reads a `Self` value from the given port.
    ///
    /// ## Safety
    ///
    /// This function is unsafe because the I/O port could have side effects that violate memory
    /// safety.
    unsafe fn read_from_port(_port: u16) -> Self {
        unimplemented!()
    }
}

/// A helper trait that implements the write port operation.
pub trait PortWrite: Sized {
    /// Writes a `Self` value to the given port.
    ///
    /// ## Safety
    ///
    /// This function is unsafe because the I/O port could have side effects that violate memory
    /// safety.
    unsafe fn write_to_port(_port: u16, _value: Self) {
        unimplemented!()
    }
}

impl PortRead for u8 {}
impl PortWrite for u8 {}
impl PortRead for u16 {}
impl PortWrite for u16 {}
impl PortRead for u32 {}
impl PortWrite for u32 {}
