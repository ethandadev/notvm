//! Translated code run on the Mac itself: the third engine beside `Stepper` and `Blocks`.
//!
//! This is a test bench, not where notvm will run a PC: that is a small VM of our own
//! (docs/x86-emulation-plan.md, "Where translated code runs"). Here the translator, chaining, exits and code
//! that rewrites itself are proved against the interpreter without the VM. The guest's addresses go through
//! `notvm_x86::rows`, its one processor needs no memory order, and nothing here is offered to a user.
//!
//! What is cold or not translated is run by a [`Blocks`](notvm_x86::Blocks) of its own.
//!
//! As far as the translator goes: a block ends before its first instruction that touches memory
//! ([`Through::Rows`](notvm_xlate::Through) is not written yet), and nothing is linked. What this crate does
//! for a miss, for links and for [`Jump`](notvm_xlate::Jump) rows follows the contract of `notvm-xlate`'s
//! documentation and has not run yet.

#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod area;
mod cache;
mod engine;

pub use engine::{Counts, Native};
