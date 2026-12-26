//! SPIR-V to the Metal shading language, for our own Vulkan driver (`docs/own-vulkan-plan.md`).
//! **Not part of the notvm binary yet.**
//!
//! The SPIR-V comes from a hostile guest: nothing in it may make this crate panic, loop for ever or
//! take memory without bound. What it cannot translate it refuses by name.
//!
//! [`layout`] says where a shader finds its data. The translator writes shaders by it and the
//! driver's core fills memory by it, so it is the one place where those numbers are.

#![forbid(unsafe_code)]

mod error;
pub mod layout;
pub mod reference;
mod translate;

pub use error::Error;
pub use layout::{Binding, DescriptorKind, Layout, SetLayout};
pub use translate::{translate, Msl, Options, Stage, MAX_DEPTH, MAX_WORDS};
