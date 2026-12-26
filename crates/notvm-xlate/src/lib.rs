//! The translator of notvm's PCs, step X2 of docs/x86-emulation-plan.md: blocks of decoded x86-64
//! integer instructions to arm64 code. Nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arm64;
pub mod ir;
mod translate;
mod x86;

pub use ir::{Context, FlagState, Flags, Place, Site};
pub use translate::{translate, translate_with, Block, Code, Order};
