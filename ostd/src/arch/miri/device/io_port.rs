// SPDX-License-Identifier: MPL-2.0

//! I/O port access.
//!
//! KMiri's machine does not have I/O ports. The traits exist because the PCI
//! and virtio drivers name them.

/// A helper trait that implements the read port operation.
pub trait PortRead {}

/// A helper trait that implements the write port operation.
pub trait PortWrite {}

impl PortRead for u8 {}
impl PortWrite for u8 {}
impl PortRead for u16 {}
impl PortWrite for u16 {}
impl PortRead for u32 {}
impl PortWrite for u32 {}
