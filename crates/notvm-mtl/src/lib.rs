//! The part of Metal 4 that our own Vulkan driver uses (`docs/own-vulkan-plan.md`).
//! **Not part of the notvm binary yet.**
//!
//! All `unsafe` that talks to Metal stays in [`metal`]. The driver's core only sees [`Gpu`] and
//! [`Frame`], so it is tested without a GPU, on [`fake`].

pub mod api;
pub mod fake;
pub mod metal;

pub use api::{Error, Frame, Gpu, Info, Result, PAGE};
