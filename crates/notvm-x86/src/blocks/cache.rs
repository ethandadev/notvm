//! Decoded instructions by physical address and mode, and how writes drop them.

use alloc::vec::Vec;
use core::fmt;

use super::fast::{classify, Fast};
use crate::decode::decode;
use crate::insn::{Insn, Op};
use crate::mmu::{Mmu, Physical};
use crate::state::Mode;

/// The longest run of instructions kept together.
const LONGEST: usize = 64;
/// The same after a block has written over its own page: more would be decoded only to be dropped by
/// the next such write.
const REWRITTEN: usize = 2;
/// How many instructions are kept in all; when there is no room, everything goes. One takes less than
/// 200 bytes.
const INSTRUCTIONS: usize = 1 << 17;
const SLOTS: usize = 1 << 14;
/// Pages share these: a write drops the blocks of every page that shares its count.
const VERSIONS: usize = 1 << 12;

/// A block of the cache, as indices of its instructions.
#[derive(Clone, Copy)]
pub(super) struct Kept {
    pub from: usize,
    pub to: usize,
    page: usize,
    version: u64,
}

#[derive(Clone, Copy)]
struct Slot {
    /// The physical address and the mode, or `u64::MAX`.
    key: u64,
    block: Kept,
}

const EMPTY: Slot = Slot { key: u64::MAX, block: Kept { from: 0, to: 0, page: 0, version: 0 } };

#[derive(Default)]
pub(super) struct Cache {
    instructions: Vec<(Insn, Fast)>,
    slots: Vec<Slot>,
    versions: Vec<u64>,
    /// The last instruction run from a block wrote to the block's page. The next decode takes it.
    pub rewritten: bool,
    /// The written pages heard of, where another engine wants to hear of them too.
    pub tell: Option<Vec<u64>>,
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} instructions kept", self.instructions.len())
    }
}

/// Whether the instruction after this one may be another than the next in memory, or be decoded or
/// translated another way.
fn ends(op: Op) -> bool {
    use Op::*;
    matches!(
        op,
        Jmp | Jcc
            | Jcxz
            | Loop
            | Loope
            | Loopne
            | Call
            | Ret
            | CallFar
            | JmpFar
            | RetFar
            | Iret
            | Int
            | Int3
            | Int1
            | Into
            | Syscall
            | Sysret
            | Sysenter
            | Sysexit
            | Hlt
            | MovCr
            | Wrmsr
            | Lmsw
            | Invlpg
            | Invpcid
            | Invalid
            | Absent
            | Ud1
            | Ud2
            | TooLong
    )
}

impl Cache {
    pub fn telling() -> Cache {
        Cache { tell: Some(Vec::new()), ..Cache::default() }
    }

    pub fn instruction(&self, i: usize) -> (Insn, Fast) {
        self.instructions[i]
    }

    /// Whether nothing has written to the block's page since it was decoded.
    pub fn holds(&self, block: &Kept) -> bool {
        self.versions[block.page] == block.version
    }

    /// Drop what came from pages that have been written; true if there was any such page.
    pub fn forget_written<P: Physical>(&mut self, memory: &mut P) -> bool {
        let mut any = false;
        while let Some(at) = memory.written() {
            self.forget(at);
            if let Some(tell) = &mut self.tell {
                tell.push(at);
            }
            any = true;
        }
        any
    }

    /// Drop what came from the page that holds `at`.
    pub fn forget(&mut self, at: u64) {
        if let Some(version) = self.versions.get_mut(page(at)) {
            *version += 1;
        }
    }

    /// The block that starts at `at`, decoding it if need be. `None` if nothing can be kept from there.
    pub fn find<P: Physical>(&mut self, memory: &mut Mmu<P>, at: u64, mode: Mode) -> Option<Kept> {
        if self.slots.is_empty() {
            self.slots.resize(SLOTS, EMPTY);
            self.versions.resize(VERSIONS, 0);
        }
        let key = at << 2 | mode as u64;
        let slot = (key ^ key >> 14 ^ key >> 28) as usize % SLOTS;
        let found = self.slots[slot];
        if found.key != key || !self.holds(&found.block) {
            let block = self.decode_block(memory, at, mode)?;
            self.slots[slot] = Slot { key, block };
        }
        let block = self.slots[slot].block;
        (block.from != block.to).then_some(block)
    }

    /// Decode from `at` to the first instruction that ends a block, or to the end of the page. The block
    /// is empty if the first instruction runs into the next page.
    fn decode_block<P: Physical>(&mut self, memory: &mut Mmu<P>, at: u64, mode: Mode) -> Option<Kept> {
        if !memory.watch(at) {
            return None;
        }
        let bytes = memory.physical.ram(at)?;
        if self.instructions.len() + LONGEST > INSTRUCTIONS {
            self.instructions.clear();
            self.slots.fill(EMPTY);
        }
        let from = self.instructions.len();
        let longest = if core::mem::take(&mut self.rewritten) { REWRITTEN } else { LONGEST };
        let mut offset = at as usize & 0xfff;
        while offset < bytes.len() && self.instructions.len() - from < longest {
            let Ok(insn) = decode(&bytes[offset..], mode) else { break };
            let fast = if mode == Mode::Long64 { classify(&insn) } else { Fast::No };
            self.instructions.push((insn, fast));
            offset += usize::from(insn.len);
            if ends(insn.op) {
                break;
            }
        }
        let page = page(at);
        Some(Kept { from, to: self.instructions.len(), page, version: self.versions[page] })
    }
}

fn page(at: u64) -> usize {
    (at >> 12) as usize % VERSIONS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RAM of one page of NOPs.
    struct Nops([u8; 4096]);

    impl Physical for Nops {
        fn read(&mut self, _: u64, _: u8) -> u64 {
            0x90
        }
        fn write(&mut self, _: u64, _: u8, _: u64) {}
        fn ram(&self, _: u64) -> Option<&[u8; 4096]> {
            Some(&self.0)
        }
        fn watch(&mut self, _: u64) -> bool {
            true
        }
        fn written(&mut self) -> Option<u64> {
            None
        }
    }

    #[test]
    fn little_is_decoded_once_after_a_block_wrote_over_itself() {
        let (mut cache, mut memory) = (Cache::default(), Mmu::new(Nops([0x90; 4096])));
        let mut length = |cache: &mut Cache, at| cache.find(&mut memory, at, Mode::Long64).map(|k| k.to - k.from);
        cache.rewritten = true;
        assert_eq!(length(&mut cache, 0), Some(REWRITTEN));
        assert_eq!(length(&mut cache, 0x100), Some(LONGEST));
    }
}
