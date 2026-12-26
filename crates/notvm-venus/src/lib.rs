//! A decoder of the Venus stream: what a Linux guest's Vulkan driver (Mesa's `venus`) sends.
//! Step D of `docs/own-vulkan-plan.md`. **Not part of the notvm binary yet.**
//!
//! Everything in the stream comes from a hostile guest. It is copied out of shared memory before
//! it is read, every length is bounded before anything is allocated for it, the guest's ids are
//! only ever keys of a table, and the first thing that is wrong ends the context.
//!
//! The types of the commands and structures are written by `tools/venus-gen/venus-gen.py` from the
//! published XML, into [`generated`]; the transport's own commands (rings, reply streams) are read
//! by hand in [`command`]. What `tools/venus-gen/commands.txt` does not name ends the context.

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
mod objects;
pub mod ring;
pub mod wire;

pub use context::{Context, MAX_EXECUTE, MAX_RINGS, MAX_STREAM, MAX_WAIT};
pub use error::Error;
