//! The x86 processor of notvm's PCs: a decoder and an interpreter.
//!
//! This is step X0 of docs/x86-emulation-plan.md. The interpreter is the reference a later translator
//! is compared with, so it is written for clarity. Nothing in notvm uses it yet.
//!
//! Interpreted: integer arithmetic, moves, the stack, jumps and calls near and far, strings, port
//! I/O, x87, SIMD from MMX to SSE4.2, the BCD adjustments, segments, interrupt delivery and the
//! system instructions.
//! Not yet (`step` says `Stop::Unsupported`): task switches and virtual 8086 mode. Segment limits
//! are checked, and [`Mmu`] gives paging to whoever puts it between `step` and physical memory.
//! Neither TF nor the debug registers raise #DB.

#![no_std]
#![forbid(unsafe_code)]

pub mod decode;
pub mod f80;
pub mod flags;
pub mod insn;
pub mod interp;
pub mod mmu;
pub mod state;
pub mod sys;

mod cpuid;

pub use decode::{decode, Short};
pub use insn::{Insn, MemRef, Op, Operand};
pub use interp::{deliver, step, Event, Stop, X87};
pub use mmu::{Invalidate, Mmu, Physical};
pub use state::{Access, Cpu, Fault, Memory, Mode, Ports, Segment};
