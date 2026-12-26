//! From a block of decoded x86 instructions to arm64 code. So far it translates nothing.

use alloc::vec::Vec;

use notvm_x86::{Insn, Mode};

/// Instructions that follow each other in memory, up to the first that may go somewhere else.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// RIP of the first.
    pub start: u64,
    pub mode: Mode,
    pub insns: &'a [Insn],
}

/// How the code keeps x86's memory order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// The processor runs in Apple's TSO mode: plain loads and stores. This is what notvm will use.
    Tso,
    /// It does not: `LDAPR` and `STLR`, which fault where an access crosses 16 bytes.
    Acquire,
}

/// Translated code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Code {
    /// Runs anywhere: nothing in it depends on its own address.
    pub words: Vec<u32>,
    /// How many of the block's instructions it does, from the first. The interpreter does the next one.
    pub done: usize,
}

pub fn translate(_block: &Block, _order: Order) -> Code {
    Code::default()
}
