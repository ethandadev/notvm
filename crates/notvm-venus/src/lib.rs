//! A decoder of the Venus stream: what a Linux guest's Vulkan driver (Mesa's `venus`) sends.
//! Step D of `docs/own-vulkan-plan.md`. **Not part of the notvm binary yet.**
//!
//! Everything in the stream comes from a hostile guest. It is copied out of shared memory before
//! it is read, every length is bounded before anything is allocated for it, the guest's ids are
//! only ever keys of a table, and the first thing that is wrong ends the context.
//!
//! What is read so far, by hand: the ring and reply commands; creating and destroying buffers and
//! command pools; allocating, freeing, beginning and ending command buffers; and the five commands
//! of a draw. **Not yet:** instance, device and every other object (see
//! [`Context::adopt`]), memory, submission, and the generator from the published XML.

#![forbid(unsafe_code)]

pub mod codec;
pub mod command;
mod context;
pub mod driver;
pub mod encode;
mod error;
pub mod generated;
pub mod handles;
pub mod memory;
pub mod ring;
pub mod wire;

pub use context::{Context, MAX_EXECUTE, MAX_RINGS, MAX_STREAM};
pub use error::Error;
