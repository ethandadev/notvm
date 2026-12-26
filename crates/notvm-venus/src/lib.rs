//! A decoder of the Venus stream: what a Linux guest's Vulkan driver (Mesa's `venus`) sends.
//! Step D of `docs/own-vulkan-plan.md`. **Not part of the notvm binary yet.**
//!
//! Everything in the stream comes from a hostile guest. It is copied out of shared memory before
//! it is read, every length is bounded before anything is allocated for it, the guest's ids are
//! only ever keys of a table, and the first thing that is wrong ends the context.
//!

#![forbid(unsafe_code)]

pub mod wire;
mod error;
pub use error::Error;
pub mod handles;
pub mod driver;
pub mod command;
pub mod memory;
pub mod ring;
