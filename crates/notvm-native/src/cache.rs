//! Translated blocks by where their first instruction is, what leads to each, and how a write to their page
//! drops them.
//!
//! A block is made from the bytes at a physical address and for one RIP, which its code holds in places, so
//! it is found by both, and by whether SSE may be used. Nothing is kept from a page that
//! [`Mmu::watch`](notvm_x86::Mmu::watch) did not take.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use notvm_xlate::{Jump, Link, Site, JUMPS};

use crate::area::Area;

/// How many block starts are known of, counted ones too; past it everything goes.
const STARTS: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// The physical address of the first instruction.
    pub at: u64,
    pub rip: u64,
    pub sse: bool,
}

/// Keys are few words of the guest's addresses, which a multiplication mixes well enough.
#[derive(Default)]
pub struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b.into());
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(23) ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(value.into());
    }
}

/// What is known of the code that starts somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Entered this often and not translated yet.
    Cold(u32),
    /// The block's number.
    Ready(u32),
    /// Its first instruction is not translated.
    Never,
}

#[derive(Debug)]
pub struct Block {
    pub key: Key,
    /// Where its first word is.
    pub code: u64,
    /// How many there are.
    pub words: u32,
    /// The offset from `key.rip` of each instruction it does.
    pub starts: Vec<u16>,
    pub faults: Vec<Site>,
    pub links: Vec<Link>,
    /// The words that were made to jump here, with what each held before.
    incoming: Vec<(u64, u32)>,
}

impl Block {
    pub fn new(key: Key, code: u64, words: u32, starts: Vec<u16>, faults: Vec<Site>, links: Vec<Link>) -> Block {
        Block { key, code, words, starts, faults, links, incoming: Vec::new() }
    }

    /// How many instructions it does.
    pub fn done(&self) -> u64 {
        self.starts.len() as u64
    }
}

#[derive(Debug, Default)]
pub struct Cache {
    states: HashMap<Key, State, BuildHasherDefault<Mix>>,
    /// In the order of their code, those of written pages too until everything goes.
    blocks: Vec<Block>,
    /// The starts that are Ready or Never, by the physical page they were made from.
    pages: HashMap<u64, Vec<Key>, BuildHasherDefault<Mix>>,
}

impl Cache {
    pub fn state(&self, key: &Key) -> State {
        self.states.get(key).copied().unwrap_or(State::Cold(0))
    }

    /// Whether there is no room to learn of another start.
    pub fn full(&self) -> bool {
        self.states.len() >= STARTS
    }

    pub fn count(&mut self, key: Key, entries: u32) {
        self.states.insert(key, State::Cold(entries));
    }

    pub fn never(&mut self, key: Key) {
        self.states.insert(key, State::Never);
        self.pages.entry(key.at >> 12).or_default().push(key);
    }

    /// Keep a block, whose code lies after that of all others, and say its number.
    pub fn keep(&mut self, block: Block) -> u32 {
        let (key, n) = (block.key, self.blocks.len() as u32);
        self.states.insert(key, State::Ready(n));
        self.pages.entry(key.at >> 12).or_default().push(key);
        self.blocks.push(block);
        n
    }

    /// All of them, those of written pages too until everything goes.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn block(&self, n: u32) -> &Block {
        &self.blocks[n as usize]
    }

    /// The block whose code holds `address`.
    pub fn at_address(&self, address: u64) -> Option<&Block> {
        let after = self.blocks.partition_point(|b| b.code <= address);
        self.blocks.get(after.checked_sub(1)?)
    }

    /// How many instructions a block from the physical page of `at` does from the one at `rip`, which is
    /// its instruction `n`. Every block that has it there says the same.
    pub fn rest(&self, at: u64, rip: u64, n: usize, sse: bool) -> Option<u64> {
        self.pages.get(&(at >> 12))?.iter().find_map(|key| {
            let State::Ready(i) = self.state(key) else { return None };
            let block = self.block(i);
            let start = *block.starts.get(n)?;
            (key.sse == sse && key.rip.wrapping_add(start.into()) == rip).then(|| block.done() - n as u64)
        })
    }

    /// Make the word at `from` jump to the block numbered `to`.
    pub fn link(&mut self, area: &mut Area, from: u64, to: u32, word: u32) {
        let block = &mut self.blocks[to as usize];
        block.incoming.push((from, area.word(from)));
        area.patch(from, word);
    }

    /// The page that holds the physical address `at` was written: what was made from it goes, with what
    /// leads there. Says how many blocks went.
    pub fn drop_page(&mut self, at: u64, area: Option<&mut Area>, jumps: &mut [Jump; JUMPS]) -> u64 {
        let Some(keys) = self.pages.remove(&(at >> 12)) else { return 0 };
        let mut gone = 0;
        let mut area = area;
        for key in keys {
            if let Some(State::Ready(n)) = self.states.remove(&key) {
                let block = &mut self.blocks[n as usize];
                for (from, word) in block.incoming.drain(..) {
                    if let Some(area) = area.as_deref_mut() {
                        area.patch(from, word);
                    }
                }
                let jump = &mut jumps[key.rip as usize % JUMPS];
                if jump.code == block.code {
                    *jump = Jump::default();
                }
                gone += 1;
            }
        }
        gone
    }

    pub fn clear(&mut self) {
        self.states.clear();
        self.blocks.clear();
        self.pages.clear();
    }
}

#[cfg(test)]
mod tests {
    use notvm_xlate::arm64::asm::branch_word;

    use super::*;

    const NOP: u32 = 0xd503_201f;

    #[test]
    fn a_written_page_takes_its_blocks_and_what_leads_to_them() {
        let (mut area, mut cache) = (Area::new(4096).unwrap(), Cache::default());
        let mut jumps = Box::new([Jump::default(); JUMPS]);
        let block = |cache: &mut Cache, area: &mut Area, at: u64| {
            let code = area.push(&[NOP, NOP]).unwrap();
            let key = Key { at, rip: at + 0x40_0000, sse: true };
            (key, code, cache.keep(Block::new(key, code, 2, vec![0, 3], Vec::new(), Vec::new())))
        };
        let (from, from_code, _) = block(&mut cache, &mut area, 0x1000);
        let (to, to_code, n) = block(&mut cache, &mut area, 0x2000);
        cache.link(&mut area, from_code, n, branch_word(false, to_code as i64 - from_code as i64).unwrap());
        jumps[to.rip as usize % JUMPS] = Jump { rip: to.rip, offset: 0, code: to_code, unused: 0 };
        assert_ne!(area.word(from_code), NOP);

        assert_eq!(cache.at_address(to_code + 4).map(|b| b.code), Some(to_code));
        assert_eq!(cache.rest(to.at, to.rip + 3, 1, true), Some(1));
        assert_eq!(cache.rest(to.at, to.rip + 3, 1, false), None);

        assert_eq!(cache.drop_page(0x2fff, Some(&mut area), &mut jumps), 1);
        assert_eq!(area.word(from_code), NOP);
        assert_eq!(jumps[to.rip as usize % JUMPS], Jump::default());
        assert_eq!(cache.state(&to), State::Cold(0));
        assert!(matches!(cache.state(&from), State::Ready(_)));
    }
}
