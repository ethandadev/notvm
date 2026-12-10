//! Help for tests that throw random input at the devices. A device must put up with anything its guest does: in a
//! release build a panic ends the VM.
use notvm_core::mem::GuestRam;
use std::sync::Arc;

pub const BASE: u64 = 0x4000_0000;
pub const SIZE: usize = 1 << 18;

/// A small repeatable random number generator (xorshift).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A value of the kind that breaks things, or one that leads somewhere.
    pub fn value(&mut self) -> u64 {
        match self.below(10) {
            0 => 0,
            1 => self.below(4),
            2 => self.below(256),
            3 => u64::MAX - self.below(64),
            4 => u32::MAX as u64 - self.below(64),
            5 => BASE + SIZE as u64 - self.below(80),
            6..=8 => BASE + (self.below(SIZE as u64) & !15),
            _ => self.next(),
        }
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 8);
        while out.len() < n {
            out.extend_from_slice(&self.value().to_le_bytes());
        }
        out.truncate(n);
        out
    }

    /// Guest memory full of such values, so that rings and lists point somewhere.
    pub fn ram(&mut self) -> Arc<GuestRam> {
        let ram = Arc::new(GuestRam::new(BASE, SIZE));
        ram.write(BASE, &self.bytes(SIZE));
        ram
    }
}
