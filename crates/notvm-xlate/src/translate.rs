//! From a block of decoded x86 instructions to arm64 code.

use alloc::vec::Vec;

use notvm_x86::{Insn, Mode};

use crate::arm64::emit;
use crate::ir::Site;
use crate::x86;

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
///
/// It is entered with a `BLR`, x28 pointing at a [`Context`](crate::Context), the guest's registers
/// in x0 to x15, and returns with them there, the new RIP and RFLAGS in the context. It uses x16,
/// x17, x19 to x27 and v16, keeps x30 and the stack pointer, and never touches x18.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Code {
    /// Runs anywhere: nothing in it depends on its own address.
    pub words: Vec<u32>,
    /// How many of the block's instructions it does, from the first. The interpreter does the next one.
    pub done: usize,
    /// The words that may fault, in order.
    pub faults: Vec<Site>,
}

/// Translate as much of the block as can be, from its first instruction.
pub fn translate(block: &Block, order: Order) -> Code {
    translate_with(block, order, false)
}

/// The same, choosing whether every flag is written out after every instruction. That is only for
/// measuring what dropping flags saves.
pub fn translate_with(block: &Block, order: Order, keep_flags: bool) -> Code {
    if block.mode != Mode::Long64 {
        return Code::default();
    }
    let mut effects = Vec::with_capacity(block.insns.len());
    for insn in block.insns {
        let Some(effect) = x86::effect(insn) else { break };
        effects.push(effect);
        if effect.ends {
            break;
        }
    }
    // An instruction the back end cannot encode after all ends the block before it.
    loop {
        if effects.is_empty() {
            return Code::default();
        }
        match emit::block(block, &effects, order, keep_flags) {
            Ok((words, faults)) => return Code { words, done: effects.len(), faults },
            Err(at) => effects.truncate(at),
        }
    }
}
