//! Memory for what is written once and read by the GPU in one submission, such as the roots of
//! draws: blocks of 1 MB that are kept and used again.

use std::sync::{Arc, Mutex};

use notvm_mtl::Gpu;

use super::{Memory, Slice};
use crate::{lock, Error, Result};

/// The most bytes of one [`Writer::push`].
pub const MAX_PUSH: usize = 64 << 10;
const BLOCK: u64 = 1 << 20;
/// What every address from [`Writer::push`] is a multiple of.
const ALIGN: u64 = 16;
/// Blocks that are kept when nobody uses them; more are given back to the memory.
const KEPT: usize = 64;

type Spare<G> = Arc<Mutex<Vec<Slice<G>>>>;

pub struct Uploads<G: Gpu> {
    memory: Arc<Memory<G>>,
    spare: Spare<G>,
}

impl<G: Gpu> Uploads<G> {
    pub fn new(memory: Arc<Memory<G>>) -> Self {
        Self { memory, spare: Spare::<G>::default() }
    }

    /// For one frame, on one thread. Dropping the writer gives its blocks back, so it lives until
    /// the GPU is done with the frame.
    pub fn writer(&self) -> Writer<G> {
        Writer { memory: self.memory.clone(), spare: self.spare.clone(), blocks: Vec::new(), used: 0 }
    }
}

pub struct Writer<G: Gpu> {
    memory: Arc<Memory<G>>,
    spare: Spare<G>,
    blocks: Vec<Slice<G>>,
    /// The bytes taken of the last block.
    used: u64,
}

impl<G: Gpu> Writer<G> {
    /// Copies the bytes to where the GPU sees them, and says where: a multiple of 16.
    pub fn push(&mut self, bytes: &[u8]) -> Result<u64> {
        self.push_with(bytes.len(), |to| to.copy_from_slice(bytes))
    }

    /// [`push`](Self::push) of `len` bytes that `fill` writes where the GPU is to see them, every
    /// one of them.
    pub(crate) fn push_with(&mut self, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<u64> {
        if len > MAX_PUSH {
            return Err(Error::Invalid("upload size"));
        }
        let size = (len as u64).next_multiple_of(ALIGN);
        if self.blocks.is_empty() || self.used + size > BLOCK {
            let block = lock(&self.spare).pop();
            self.blocks.push(match block {
                Some(block) => block,
                None => self.memory.alloc(BLOCK)?,
            });
            self.used = 0;
        }
        let block = self.blocks.last().ok_or(Error::OutOfMemory)?;
        // Nobody else has these bytes: the block is this writer's, and no frame in flight has it.
        block.write_with(self.used, len, fill)?;
        let address = block.address() + self.used;
        self.used += size;
        Ok(address)
    }
}

impl<G: Gpu> Drop for Writer<G> {
    fn drop(&mut self) {
        let mut spare = lock(&self.spare);
        let room = KEPT.saturating_sub(spare.len()).min(self.blocks.len());
        spare.extend(self.blocks.drain(..room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_mtl::fake::Fake;

    fn uploads() -> Uploads<Fake> {
        Uploads::new(Arc::new(Memory::new(Arc::new(Fake::new()))))
    }

    #[test]
    fn addresses_are_aligned_and_apart() {
        let uploads = uploads();
        let mut writer = uploads.writer();
        let mut last = 0;
        for _ in 0..40 {
            let address = writer.push(&[1; 60_001]).unwrap();
            assert_eq!(address % 16, 0);
            assert!(address >= last);
            last = address + 60_001;
        }
        assert!(writer.push(&[0; MAX_PUSH + 1]).is_err());
        assert!(uploads.writer().push(&[]).is_ok());
    }

    #[test]
    fn blocks_come_back_when_their_writer_is_dropped() {
        let uploads = uploads();
        let (mut one, mut two) = (uploads.writer(), uploads.writer());
        let first = one.push(&[1; 100]).unwrap();
        let second = two.push(&[2; 100]).unwrap();
        assert_ne!(first, second);
        drop(one);
        assert_eq!(uploads.writer().push(&[3; 100]).unwrap(), first);
        assert_eq!(lock(&uploads.spare).len(), 1);
    }
}
