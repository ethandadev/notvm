//! MOVS, CMPS, STOS, LODS and SCAS without a repeat prefix: not translated yet. Each round of a repeated
//! one is an instruction of its own in the count of time, so those stay with the interpreter, which does
//! a page of them at once.

use notvm_x86::Insn;

use super::Emit;
use crate::arm64::asm::*;

impl Emit {
    pub(super) fn string(&mut self, _insn: &Insn) -> Result {
        Err(Error::Form)
    }
}
