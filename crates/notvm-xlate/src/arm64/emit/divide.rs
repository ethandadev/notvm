//! DIV and IDIV: not translated yet. What raises #DE is to leave through [`Emit::refuse_unless_zero`].

use notvm_x86::Insn;

use super::Emit;
use crate::arm64::asm::*;

impl Emit {
    pub(super) fn divide(&mut self, _insn: &Insn) -> Result {
        Err(Error::Form)
    }
}
