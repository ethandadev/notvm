//! Reading the fuzzer's bytes as a list of things the guest does.
#![allow(dead_code)]

/// Where the guest's memory starts, and how much of it there is: small, so that random addresses often land in it.
pub const BASE: u64 = 0x4000_0000;
pub const SIZE: usize = 1 << 16;

pub struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    pub fn new(data: &'a [u8]) -> Input<'a> {
        Input(data)
    }

    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let n = n.min(self.0.len());
        let (taken, rest) = self.0.split_at(n);
        self.0 = rest;
        (n > 0).then_some(taken)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }

    pub fn u64(&mut self) -> Option<u64> {
        let mut v = [0; 8];
        for b in &mut v {
            *b = self.u8()?;
        }
        Some(u64::from_le_bytes(v))
    }

    /// An address: in memory, given as an offset into it, or anything at all.
    pub fn address(&mut self) -> Option<u64> {
        if self.u8()? & 1 == 0 {
            Some(BASE + u64::from(self.u16()?))
        } else {
            self.u64()
        }
    }

    /// Bytes written somewhere in memory, cut to fit it.
    pub fn poke(&mut self, ram: &notvm_core::mem::GuestRam) -> Option<()> {
        let at = self.u16()? as usize;
        let n = self.u8()? as usize;
        let data = self.bytes(n)?;
        let n = data.len().min(SIZE - at);
        ram.write(BASE + at as u64, &data[..n]);
        Some(())
    }
}
