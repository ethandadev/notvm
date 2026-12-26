//! A ring: the guest writes commands into a circular buffer and moves `tail`; we read them and
//! move `head`. Both count bytes for ever and wrap at 32 bits.

use std::sync::Arc;

use crate::command::{Range, RingInfo};
use crate::memory::SharedMemory;
use crate::Error;

/// Status bits, `VkRingStatusFlagBitsMESA`.
pub const IDLE: u32 = 1;
pub const FATAL: u32 = 2;
pub const ALIVE: u32 = 4;

/// The largest buffer we take; also the most one look at a ring can copy.
pub const MAX_BUFFER: u64 = 16 << 20;

/// Where replies go, and how many bytes of it are written.
pub(crate) type ReplyStream = (Range, u64);

pub struct Ring {
    pub(crate) reply: Option<ReplyStream>,
    memory: Arc<dyn SharedMemory>,
    head_at: u64,
    tail_at: u64,
    status_at: u64,
    buffer_at: u64,
    size: u32,
    extra_at: u64,
    extra_size: u64,
    head: u32,
}

impl Ring {
    /// Checks the layout the guest describes against the memory it names.
    pub fn new(memory: Arc<dyn SharedMemory>, info: &RingInfo) -> Result<Self, Error> {
        let range = info.range;
        let end = range.offset.checked_add(range.size).ok_or(Error::Memory)?;
        if end > memory.len() {
            return Err(Error::Memory);
        }
        if info.buffer_size < 64 || info.buffer_size > MAX_BUFFER || !info.buffer_size.is_power_of_two() {
            return Err(Error::Invalid("ring buffer size"));
        }
        // Each part inside the range, aligned, and apart from the others.
        let parts = [
            (info.head, 4),
            (info.tail, 4),
            (info.status, 4),
            (info.buffer, info.buffer_size),
            (info.extra, info.extra_size),
        ];
        for (i, &(at, len)) in parts.iter().enumerate() {
            let part_end = at.checked_add(len).ok_or(Error::Memory)?;
            if part_end > range.size {
                return Err(Error::Memory);
            }
            // `end <= memory.len()` above, so this cannot overflow.
            if !(range.offset + at).is_multiple_of(4) {
                return Err(Error::Invalid("ring alignment"));
            }
            let overlaps = parts[..i]
                .iter()
                .any(|&(other, other_len)| at < other + other_len && other < part_end && len != 0 && other_len != 0);
            if overlaps {
                return Err(Error::Invalid("ring parts overlap"));
            }
        }
        let head_at = range.offset + info.head;
        let head = memory.load(head_at)?;
        Ok(Self {
            reply: None,
            head_at,
            tail_at: range.offset + info.tail,
            status_at: range.offset + info.status,
            buffer_at: range.offset + info.buffer,
            size: info.buffer_size as u32,
            extra_at: range.offset + info.extra,
            extra_size: info.extra_size,
            head,
            memory,
        })
    }

    /// A copy of what the guest has written and we have not read. Whole commands only: the guest
    /// moves `tail` after the last byte of one.
    pub fn pending(&self) -> Result<Vec<u8>, Error> {
        let len = self.memory.load(self.tail_at)?.wrapping_sub(self.head);
        if len > self.size {
            return Err(Error::Invalid("ring tail"));
        }
        let mut bytes = vec![0; len as usize];
        let start = self.head & (self.size - 1);
        let first = len.min(self.size - start) as usize;
        let (a, b) = bytes.split_at_mut(first);
        self.memory.read(self.buffer_at + u64::from(start), a)?;
        self.memory.read(self.buffer_at, b)?;
        Ok(bytes)
    }

    /// Tells the guest that `len` more bytes are done with.
    pub fn consume(&mut self, len: usize) -> Result<(), Error> {
        // At most the buffer's size, which is at most `MAX_BUFFER`.
        self.head = self.head.wrapping_add(len as u32);
        self.memory.store(self.head_at, self.head)
    }

    /// Whether all up to the guest's sequence number is done: the number counts bytes like
    /// `head`, and only its low 32 bits mean anything.
    pub(crate) fn reached(&self, seqno: u64) -> bool {
        self.head.wrapping_sub(seqno as u32) as i32 >= 0
    }

    /// Sets status bits. Whoever sets [`IDLE`] before sleeping must look at the ring once more.
    pub fn set_status(&self, bits: u32) -> Result<(), Error> {
        self.memory.set_bits(self.status_at, bits)
    }

    /// Clears status bits. The guest clears [`ALIVE`] itself; [`IDLE`] is ours to clear.
    pub fn clear_status(&self, bits: u32) -> Result<(), Error> {
        self.memory.clear_bits(self.status_at, bits)
    }

    pub fn write_extra(&self, offset: u64, value: u32) -> Result<(), Error> {
        let end = offset.checked_add(4).ok_or(Error::Memory)?;
        if !offset.is_multiple_of(4) || end > self.extra_size {
            return Err(Error::Memory);
        }
        self.memory.store(self.extra_at + offset, value)
    }
}
