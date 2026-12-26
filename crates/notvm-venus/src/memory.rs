//! Memory the guest shares with us. It can change under our feet at any moment, so it is only
//! ever copied from and to, never borrowed.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;

use crate::Error;

/// A shared memory resource. The owner of the mapping implements it; this crate has no `unsafe`.
///
/// Every method must refuse, with [`Error::Memory`], whatever falls outside [`len`](Self::len).
pub trait SharedMemory {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn read(&self, offset: u64, into: &mut [u8]) -> Result<(), Error>;
    fn write(&self, offset: u64, from: &[u8]) -> Result<(), Error>;
    /// A load with acquire ordering of the aligned word at `offset`.
    fn load(&self, offset: u64) -> Result<u32, Error>;
    /// A store with release ordering.
    fn store(&self, offset: u64, value: u32) -> Result<(), Error>;
    /// An atomic OR, sequentially consistent: the guest clears bits of the same word.
    fn set_bits(&self, offset: u64, bits: u32) -> Result<(), Error>;
    /// An atomic AND with the complement of `bits`, sequentially consistent.
    fn clear_bits(&self, offset: u64, bits: u32) -> Result<(), Error>;
}

/// Finds the resource the guest names, among those of this context.
pub trait Resources {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>>;
}

/// Shared memory that is only this process's own, for tests.
#[derive(Debug)]
pub struct Plain {
    bytes: Vec<AtomicU8>,
    // Words that are loaded and stored as words live beside the bytes, by offset.
    words: Vec<AtomicU32>,
}

impl Plain {
    pub fn new(len: usize) -> Self {
        Self {
            bytes: (0..len).map(|_| AtomicU8::new(0)).collect(),
            words: (0..len / 4).map(|_| AtomicU32::new(0)).collect(),
        }
    }

    fn slice(&self, offset: u64, len: usize) -> Result<&[AtomicU8], Error> {
        let start = usize::try_from(offset).map_err(|_| Error::Memory)?;
        let end = start.checked_add(len).ok_or(Error::Memory)?;
        self.bytes.get(start..end).ok_or(Error::Memory)
    }

    fn word(&self, offset: u64) -> Result<&AtomicU32, Error> {
        if !offset.is_multiple_of(4) {
            return Err(Error::Memory);
        }
        usize::try_from(offset / 4).ok().and_then(|i| self.words.get(i)).ok_or(Error::Memory)
    }
}

/// `read` and `write` see bytes; `load`, `store`, `set_bits` and `clear_bits` see words of their own. A ring
/// never uses one place both ways.
impl SharedMemory for Plain {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read(&self, offset: u64, into: &mut [u8]) -> Result<(), Error> {
        let from = self.slice(offset, into.len())?;
        for (to, byte) in into.iter_mut().zip(from) {
            *to = byte.load(Ordering::Relaxed);
        }
        Ok(())
    }

    fn write(&self, offset: u64, from: &[u8]) -> Result<(), Error> {
        let into = self.slice(offset, from.len())?;
        for (to, byte) in into.iter().zip(from) {
            to.store(*byte, Ordering::Relaxed);
        }
        Ok(())
    }

    fn load(&self, offset: u64) -> Result<u32, Error> {
        Ok(self.word(offset)?.load(Ordering::Acquire))
    }

    fn store(&self, offset: u64, value: u32) -> Result<(), Error> {
        self.word(offset)?.store(value, Ordering::Release);
        Ok(())
    }

    fn set_bits(&self, offset: u64, bits: u32) -> Result<(), Error> {
        self.word(offset)?.fetch_or(bits, Ordering::SeqCst);
        Ok(())
    }

    fn clear_bits(&self, offset: u64, bits: u32) -> Result<(), Error> {
        self.word(offset)?.fetch_and(!bits, Ordering::SeqCst);
        Ok(())
    }
}
