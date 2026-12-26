//! The translator of notvm's PCs, step X2 of docs/x86-emulation-plan.md. So far it holds the arm64
//! assembler the back end writes with, and the shape of what comes in and goes out; nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arm64;
pub mod ir;
mod translate;

pub use translate::{translate, Block, Code, Order};
