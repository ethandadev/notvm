//! The translator of notvm's PCs, step X2 of docs/x86-emulation-plan.md. So far it holds only the arm64
//! assembler the back end will write with; nothing in notvm uses it yet.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arm64;
