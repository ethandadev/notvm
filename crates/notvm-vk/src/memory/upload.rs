//! Memory for what is written once and read by the GPU in one submission, such as the roots of
//! draws. **A simple version that works;** milestone V0 makes it a ring of kept blocks.

use std::sync::Arc;

use notvm_mtl::Gpu;

use super::{Memory, Slice};
use crate::{Error, Result};

/// The most bytes of one [`Writer::push`].
pub const MAX_PUSH: usize = 64 << 10;
const BLOCK: u64 = 1 << 20;
/// What every address from [`Writer::push`] is a multiple of.
const ALIGN: u64 = 16;

pub struct Uploads<G: Gpu> {
    memory: Arc<Memory<G>>,
}

impl<G: Gpu> Uploads<G> {
    pub fn new(memory: Arc<Memory<G>>) -> Self {
        Self { memory }
    }

    /// For one frame, on one thread. Dropping the writer gives its blocks back, so it lives until
    /// the GPU is done with the frame.
    pub fn writer(&self) -> Writer<G> {
        Writer { memory: self.memory.clone(), blocks: Vec::new(), used: BLOCK }
    }
}

pub struct Writer<G: Gpu> {
    memory: Arc<Memory<G>>,
    blocks: Vec<Slice<G>>,
    /// The bytes taken of the last block.
    used: u64,
}

impl<G: Gpu> Writer<G> {
    /// Copies the bytes to where the GPU sees them, and says where: a multiple of 16.
    pub fn push(&mut self, bytes: &[u8]) -> Result<u64> {
        if bytes.len() > MAX_PUSH {
            return Err(Error::Invalid("upload size"));
        }
        let size = (bytes.len() as u64).next_multiple_of(ALIGN);
        if self.used + size > BLOCK {
            self.blocks.push(self.memory.alloc(BLOCK)?);
            self.used = 0;
        }
        let block = self.blocks.last().ok_or(Error::OutOfMemory)?;
        block.write(self.used, bytes)?;
        let address = block.address() + self.used;
        self.used += size;
        Ok(address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_mtl::fake::Fake;

    #[test]
    fn addresses_are_aligned_and_apart() {
        let uploads = Uploads::new(Arc::new(Memory::new(Arc::new(Fake::new()))));
        let mut writer = uploads.writer();
        let mut last = 0;
        for _ in 0..40 {
            let address = writer.push(&[1; 60_001]).unwrap();
            assert_eq!(address % 16, 0);
            assert!(address >= last);
            last = address + 60_001;
        }
        assert!(writer.push(&[0; MAX_PUSH + 1]).is_err());
    }
}
