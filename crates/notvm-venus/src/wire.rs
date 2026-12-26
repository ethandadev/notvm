//! The bytes of the stream: little-endian, every item a multiple of four bytes long.
//!
//! The reader never goes past its slice and never allocates more than the slice could hold.

use crate::Error;

/// Reads a command stream that a guest wrote.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// Structures that the command being read has asked room for.
    spent: u64,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, spent: 0 }
    }

    /// Starts the count of a new command.
    pub fn next_command(&mut self) {
        self.spent = 0;
    }

    pub(crate) fn spend(&mut self, count: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(count);
        if self.spent > crate::codec::MAX_ELEMENTS {
            return Err(Error::Limit("elements"));
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len()
    }

    /// The next `n` bytes, and the padding that brings them to a multiple of four.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let padded = n.checked_add(3).ok_or(Error::Truncated)? & !3;
        if padded > self.bytes.len() {
            return Err(Error::Truncated);
        }
        let (head, tail) = self.bytes.split_at(padded);
        self.bytes = tail;
        Ok(&head[..n])
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        let mut word = [0; 4];
        word.copy_from_slice(self.bytes(4)?);
        Ok(u32::from_le_bytes(word))
    }

    pub fn u64(&mut self) -> Result<u64, Error> {
        let mut word = [0; 8];
        word.copy_from_slice(self.bytes(8)?);
        Ok(u64::from_le_bytes(word))
    }

    /// Whether an optional pointer is there: eight bytes, 0 or 1.
    pub fn pointer(&mut self) -> Result<bool, Error> {
        match self.u64()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid("pointer")),
        }
    }

    /// A pointer that must be there.
    pub fn required(&mut self) -> Result<(), Error> {
        if self.pointer()? {
            Ok(())
        } else {
            Err(Error::Invalid("missing structure"))
        }
    }

    /// A pointer that must be null: allocators, and chains we do not know.
    pub fn null(&mut self, what: &'static str) -> Result<(), Error> {
        if self.pointer()? {
            Err(Error::Unsupported(what))
        } else {
            Ok(())
        }
    }

    /// The length in front of an array, which must be the `count` the command named.
    pub fn array(&mut self, count: u32) -> Result<(), Error> {
        if self.u64()? == u64::from(count) {
            Ok(())
        } else {
            Err(Error::Invalid("array length"))
        }
    }

    /// An array of `count` values of eight bytes, at most `limit` of them.
    pub fn u64_array(&mut self, count: u32, limit: u32) -> Result<Vec<u64>, Error> {
        self.array(count)?;
        if count > limit {
            return Err(Error::Limit("array"));
        }
        (0..count).map(|_| self.u64()).collect()
    }

    /// An array of `count` values of four bytes, at most `limit` of them.
    pub fn u32_array(&mut self, count: u32, limit: u32) -> Result<Vec<u32>, Error> {
        self.array(count)?;
        if count > limit {
            return Err(Error::Limit("array"));
        }
        (0..count).map(|_| self.u32()).collect()
    }
}
