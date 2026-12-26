//! The x86 processor of notvm's PCs: a decoder and an interpreter.
//!
//! This is step X0 of docs/x86-emulation-plan.md. The interpreter is the reference a later translator
//! is compared with, so it is written for clarity. Nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

pub mod decode;
pub mod flags;
pub mod insn;
pub mod interp;
pub mod state;

pub use decode::{decode, Short};
pub use insn::{Insn, MemRef, Op, Operand};
pub use interp::{step, Stop};
pub use state::{Access, Cpu, Fault, Memory, Mode, Ports, Segment};
