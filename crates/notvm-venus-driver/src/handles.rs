//! Handles that are the core's ids with the number of their device in them.
//!
//! A table of the core has [`MAX_OBJECTS`] places, so the low half of an id uses 20 bits; the
//! device's number goes into the 12 above them. A handle without a number names no object.

use notvm_vk::id::MAX_OBJECTS;
use notvm_vk::Id;

const SHIFT: u32 = 20;
const DEVICE: u64 = 0xfff << SHIFT;
/// A device holds memory of its own, so a guest has only so many at once.
pub const MAX_DEVICES: usize = 16;

const _: () = assert!(MAX_OBJECTS <= 1 << SHIFT);

/// The handle of an object of the device with number `slot`.
pub fn tag<T>(slot: u64, id: Id<T>) -> u64 {
    id.to_bits() | slot << SHIFT
}

/// The core's id in a handle. A made-up one is found out by the core.
pub fn id<T>(handle: u64) -> Id<T> {
    Id::from_bits(handle & !DEVICE)
}

/// Where the device of a handle is in the list of devices.
pub fn slot(handle: u64) -> Option<usize> {
    (((handle & DEVICE) >> SHIFT) as usize).checked_sub(1)
}

pub fn device(slot: u64) -> u64 {
    slot << SHIFT
}

pub fn queue(slot: u64) -> u64 {
    1 << 32 | slot << SHIFT
}
