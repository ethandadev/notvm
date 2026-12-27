//! Translated code run on the Mac itself: the third engine beside `Stepper` and `Blocks`.
//!
//! This is a test bench, not where notvm will run a PC: that is a small VM of our own
//! (docs/x86-emulation-plan.md, "Where translated code runs"). Here the translator, chaining, exits and code
//! that rewrites itself are proved against the interpreter without the VM. The guest's addresses go through
//! `notvm_x86::rows`, its blocks lead straight to each other, its one processor needs no memory order, and nothing here is offered to a user.
//!
//! What is cold or not translated is run by a [`Blocks`](notvm_x86::Blocks) of its own.

#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod area;
mod cache;
mod engine;

pub use engine::{Counts, Made, Native};
