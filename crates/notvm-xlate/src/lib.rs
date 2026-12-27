//! The translator of notvm's PCs, step X2 of docs/x86-emulation-plan.md: blocks of decoded x86-64
//! integer instructions to arm64 code. Nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arm64;
mod glue;
pub mod ir;
mod translate;
mod x86;

pub use arm64::emit::LOOK;
pub use glue::{glue, Glue};
pub use ir::{Context, FlagState, Flags, Jump, Kind, Left, Place, Recipe, Site, Source, JUMPS};
#[doc(hidden)]
pub use translate::probe_vector;
pub use translate::{translate, translate_for, translate_with, Block, Code, Link, Options, Order, Through};
