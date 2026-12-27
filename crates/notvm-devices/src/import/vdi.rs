//! VirtualBox's VDI: a header at the start, a map of one 32-bit entry a block, and the blocks. Fields are
//! little-endian. A differencing VDI names what it sits on only by an id that VirtualBox's own registry knows, so it
//! is turned down.
use super::mapped::{Mapped, Slot, MAX_BLOCKS};
use super::{bad, exactly, unsupported, MAX_SIZE};
use std::fs::File;
use std::io;

/// At byte 64 of the file.
pub(super) const SIGNATURE: [u8; 4] = [0x7f, 0x10, 0xda, 0xbe];

pub(super) fn open(file: File) -> io::Result<Mapped> {
    let h = exactly(&file, 0, 512, "the header")?;
    let u32_at = |at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
    if u32_at(68) >> 16 != 1 {
        return Err(unsupported("this version of VDI is not one notvm reads (1 is)"));
    }
    match u32_at(76) {
        1 | 2 => {}
        3 | 4 => {
            return Err(unsupported(
                "this VDI holds only the changes since a snapshot. Delete the snapshots in VirtualBox, or clone or \
                 export the machine there, and import that",
            ))
        }
        _ => return Err(bad("the image's kind is not one VDI has")),
    }
    let (map_at, data_at) = (u64::from(u32_at(340)), u64::from(u32_at(344)));
    let size = u64::from_le_bytes(h[368..376].try_into().unwrap());
    let (block, extra, blocks) = (u64::from(u32_at(376)), u64::from(u32_at(380)), u64::from(u32_at(384)));
    if size == 0 || size > MAX_SIZE || !size.is_multiple_of(512) {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    if !block.is_power_of_two() || !(4096..=256 << 20).contains(&block) || extra > block {
        return Err(bad("the image's layout is not believable"));
    }
    let needed = size.div_ceil(block);
    if needed > MAX_BLOCKS || blocks < needed || map_at < 512 || data_at < map_at {
        return Err(bad("the image's block map is damaged"));
    }
    let slots = exactly(&file, map_at, needed as usize * 4, "the block map")?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&e| match u32::from_le_bytes(e) {
            // Never written, and written as zeros.
            0xffff_ffff => Slot::Parent,
            0xffff_fffe => Slot::Zeros,
            n => Slot::At(data_at + u64::from(n) * (block + extra) + extra),
        })
        .collect();
    Mapped { file, size, block, sector: 512, msb_first: false, slots, parent: None }.whole()
}
