//! The fences, and SSE2 in v0 to v15 (nothing of it yet); v16 to v31 are free for values in hand.

use notvm_x86::Insn;

use super::Emit;
use crate::arm64::asm::*;

impl Emit {
    /// MFENCE, and what orders a locked instruction against everything else.
    pub(super) fn full_barrier(&mut self) {
        self.asm.dmb(Barrier::Ish);
    }

    /// SSE, as far as it is translated: the fences.
    pub(super) fn simd(&mut self, insn: &Insn) -> Result {
        use notvm_x86::decode::sse::V;
        match insn.vector.map(|v| v.op) {
            Some(V::Mfence) => self.full_barrier(),
            Some(V::Lfence) => self.asm.dmb(Barrier::Ishld),
            Some(V::Sfence) => self.asm.dmb(Barrier::Ishst),
            _ => return Err(Error::Form),
        }
        Ok(())
    }
}
