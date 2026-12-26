//!
//! is compared with, so it is written for clarity. Nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

pub mod decode;
pub mod flags;
pub mod insn;
pub mod state;

pub use decode::{decode, Short};
pub use insn::{Insn, MemRef, Op, Operand};
pub use state::{Access, Cpu, Fault, Memory, Mode, Ports, Segment};
