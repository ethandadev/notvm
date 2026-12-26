//! The core of our own Vulkan driver (`docs/own-vulkan-plan.md`). **Not part of the notvm binary yet.**
//!
//! It knows Vulkan's objects and rules but not its C interface: ids that are checked instead of
//! pointers, and values instead of chains of structures. Two front ends are meant to call it: the
//! driver that the Vulkan loader opens (`notvm-vk-icd`), and later our decoder of the Venus stream.
//!
//! What a front end passes in may come from a hostile guest, so **every id, range and count is
//! checked here**, in no front end. A mistake is an [`Error`], never a panic.
//!
//! [`Device`] is the way in. It holds the tables of objects and hands the work to the modules.

#![forbid(unsafe_code)]

pub mod caps;
pub mod descriptor;
mod device;
pub mod encode;
mod error;
pub mod format;
pub mod id;
pub mod memory;
pub mod objects;
pub mod pipeline;
pub mod queue;
pub mod record;
pub mod sync;
pub mod types;

pub use device::{CommandBuffer, Device, Submit};
pub use error::{Error, Result};
pub use format::Format;
pub use id::{Id, Table};
pub use types::*;

use std::sync::{Mutex, MutexGuard, PoisonError};

/// A lock that a panic elsewhere does not spoil: the data is checked at every use anyway.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
