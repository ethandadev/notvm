//! A disk kept as blocks listed in one map, as VDI, VHD and VHDX keep theirs. The formats' own modules read their
//! headers and make the map; this reads through it.
use super::{bad, exactly, padded, Foreign, Source};
use std::fs::File;
use std::io;
use std::rc::Rc;

/// The most blocks in a map: 32 MiB of it in memory, and 4 TiB of the usual 1 MiB blocks.
pub(super) const MAX_BLOCKS: u64 = 4 << 20;

/// Where a block is.
#[derive(Clone, Copy, Debug)]
pub(super) enum Slot {
    /// Reads as zeros, whatever is under it.
    Zeros,
    /// What the disk under this one holds, or zeros if there is none.
    Parent,
    /// The whole block is at this byte of the file.
    At(u64),
    /// At `data` are the sectors whose bit is set in the bitmap at `bitmap`; the others are the disk's under it.
    Partial { data: u64, bitmap: u64 },
}

pub(super) struct Mapped {
    pub file: File,
    pub size: u64,
    pub block: u64,
    /// What one bit of a bitmap stands for.
    pub sector: u64,
    /// Whether a bitmap's first sector is the highest bit of its byte (VHD) or the lowest (VHDX).
    pub msb_first: bool,
    pub slots: Vec<Slot>,
    pub parent: Option<Rc<Foreign>>,
}

impl Mapped {
    /// Turn down a map that names a place the file does not have, so that a file cut short is never read as zeros.
    pub fn whole(self) -> io::Result<Mapped> {
        let length = self.file.metadata()?.len();
        for (index, slot) in self.slots.iter().enumerate() {
            let need = self.block.min(self.size - index as u64 * self.block);
            let data = match *slot {
                Slot::At(data) | Slot::Partial { data, .. } => data,
                Slot::Zeros | Slot::Parent => continue,
            };
            if data.checked_add(need).is_none_or(|end| end > length) {
                return Err(bad("the image points past its own end, or is cut short"));
            }
        }
        Ok(self)
    }

    fn read_parent(&self, into: &mut [u8], at: u64) -> io::Result<()> {
        let have = self.parent.as_ref().map_or(0, |p| p.size.saturating_sub(at).min(into.len() as u64) as usize);
        if let Some(parent) = self.parent.as_ref().filter(|_| have > 0) {
            parent.read(&mut into[..have], at)?;
        }
        into[have..].fill(0);
        Ok(())
    }

    fn read_partial(&self, data: u64, bitmap: u64, within: u64, at: u64, into: &mut [u8]) -> io::Result<()> {
        let first = within / self.sector;
        let last = (within + into.len() as u64 - 1) / self.sector;
        let bits = exactly(
            &self.file,
            bitmap.saturating_add(first / 8),
            (last / 8 - first / 8 + 1) as usize,
            "a sector bitmap",
        )?;
        let here = |sector: u64| {
            let shift = if self.msb_first { 7 - sector % 8 } else { sector % 8 };
            bits[(sector / 8 - first / 8) as usize] >> shift & 1 != 0
        };
        let mut done = 0;
        while done < into.len() {
            let from = within + done as u64;
            let sector = from / self.sector;
            // All the sectors in a row that are in the same place, at once.
            let mut next = sector + 1;
            while next <= last && here(next) == here(sector) {
                next += 1;
            }
            let n = ((into.len() - done) as u64).min(next * self.sector - from) as usize;
            let piece = &mut into[done..done + n];
            if here(sector) {
                padded(&self.file, piece, data + from)?;
            } else {
                self.read_parent(piece, at + done as u64)?;
            }
            done += n;
        }
        Ok(())
    }

    pub fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        let mut done = 0;
        while done < buf.len() {
            let at = off + done as u64;
            let within = at % self.block;
            let n = ((buf.len() - done) as u64).min(self.block - within) as usize;
            let into = &mut buf[done..done + n];
            match self.slots[(at / self.block) as usize] {
                Slot::Zeros => into.fill(0),
                Slot::Parent => self.read_parent(into, at)?,
                Slot::At(data) => padded(&self.file, into, data + within)?,
                Slot::Partial { data, bitmap } => self.read_partial(data, bitmap, within, at, into)?,
            }
            done += n;
        }
        Ok(())
    }

    /// The first place from `off` on where this image or the ones under it may hold something.
    pub fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        let own = self
            .slots
            .iter()
            .enumerate()
            .skip((off / self.block) as usize)
            .find(|(_, slot)| matches!(slot, Slot::At(_) | Slot::Partial { .. }))
            .map(|(index, _)| (index as u64 * self.block).max(off));
        let under = match &self.parent {
            Some(parent) if off < parent.size => parent.next_data(off)?.filter(|&at| at < self.size),
            _ => None,
        };
        Ok(match (own, under) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        })
    }
}
