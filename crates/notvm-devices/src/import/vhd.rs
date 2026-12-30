//! Microsoft's first virtual disk, VHD: fixed (the disk, then a footer of one sector), dynamic (a map of one entry a
//! block, each block led by a bitmap of its sectors) and differencing (a dynamic one over a parent, where the bitmap
//! says which sectors are its own). Fields are big-endian. Every header carries a checksum.
use super::mapped::{Mapped, Slot, MAX_BLOCKS};
use super::{bad, exactly, unsupported, MAX_SIZE, SECTOR};
use std::fs::File;
use std::io;

pub(super) const MAGIC: &[u8] = b"conectix";
const DYNAMIC: &[u8] = b"cxsparse";
/// How large a parent's name in a locator may be.
const MAX_NAME: u32 = 2048;

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}

/// The ones' complement of the sum of the bytes, leaving out the four that hold it.
pub(super) fn checksum(bytes: &[u8], at: usize) -> u32 {
    !bytes.iter().enumerate().filter(|(i, _)| !(at..at + 4).contains(i)).map(|(_, &b)| u32::from(b)).sum::<u32>()
}

/// The size a fixed VHD's footer gives, and how long the file before it is, where the file ends in a footer that is
/// sound by its mark and its checksum and says it is a fixed one's.
fn fixed(file: &File) -> io::Result<Option<(u64, u64)>> {
    let Some(end) = file.metadata()?.len().checked_sub(SECTOR) else { return Ok(None) };
    let footer = exactly(file, end, SECTOR as usize, "the footer")?;
    let sound = footer.starts_with(MAGIC) && checksum(&footer, 64) == u32_at(&footer, 64);
    Ok((sound && u32_at(&footer, 60) == 2).then(|| (u64_at(&footer, 48), end)))
}

/// Whether the file is a fixed VHD, whatever it is called: the disk, then its footer, and nothing else.
pub(super) fn footed(file: &File) -> io::Result<bool> {
    Ok(fixed(file)?.is_some_and(|(size, end)| size == end))
}

/// Whether it ends in a fixed VHD's footer that gives another size.
pub(super) fn misfit(file: &File) -> io::Result<bool> {
    Ok(fixed(file)?.is_some_and(|(size, end)| size != end))
}

/// The image a differencing disk sits on, as it names it.
pub(super) struct Parent {
    /// Names to try, the path relative to the disk's folder first.
    pub names: Vec<String>,
    /// The id the parent must have.
    pub id: [u8; 16],
}

pub(super) struct Vhd {
    pub map: Mapped,
    pub id: [u8; 16],
    pub parent: Option<Parent>,
}

fn utf16(bytes: &[u8], from: fn([u8; 2]) -> u16) -> Option<String> {
    let units = bytes.as_chunks::<2>().0.iter().map(|&u| from(u)).take_while(|&u| u != 0);
    char::decode_utf16(units).collect::<Result<String, _>>().ok().filter(|s| !s.is_empty())
}

/// The names of the parent in the header of a differencing disk. A Windows path relative to the disk is turned into
/// one of this Mac's; whether it may be followed is for the caller to say.
fn parent_names(file: &File, header: &[u8]) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for locator in header[576..768].as_chunks::<24>().0 {
        // "W2ru": a path relative to this disk, in UTF-16, little-endian.
        if &locator[..4] != b"W2ru" {
            continue;
        }
        let (len, at) = (u32_at(locator, 8), u64_at(locator, 16));
        if len == 0 || len > MAX_NAME {
            return Err(bad("the image's parent name is damaged"));
        }
        let bytes = exactly(file, at, len as usize, "the parent's name")?;
        if let Some(name) = utf16(&bytes, u16::from_le_bytes) {
            let name = name.replace('\\', "/");
            names.push(name.strip_prefix("./").unwrap_or(&name).to_string());
        }
    }
    // And the file's own name, in the header itself, big-endian.
    if let Some(name) = utf16(&header[64..576], u16::from_be_bytes) {
        if let Some(last) = name.rsplit(['\\', '/']).next() {
            names.push(last.to_string());
        }
    }
    Ok(names)
}

pub(super) fn open(file: File) -> io::Result<Vhd> {
    let length = file.metadata()?.len();
    let end = length.checked_sub(SECTOR).ok_or_else(|| bad("the image is cut short: it has no footer"))?;
    let mut footer = exactly(&file, end, SECTOR as usize, "the footer")?;
    let sound = |f: &[u8]| f.starts_with(MAGIC) && checksum(f, 64) == u32_at(f, 64);
    // A dynamic disk has a copy of the footer at its start, which does when the end is damaged; a fixed one begins
    // with the disk, whatever that holds.
    if !sound(&footer) {
        footer = exactly(&file, 0, SECTOR as usize, "the footer")?;
        if !sound(&footer) || u32_at(&footer, 60) == 2 {
            return Err(bad("the image's footer is damaged, or the file is cut short"));
        }
    }
    let size = u64_at(&footer, 48);
    if size == 0 || size > MAX_SIZE || !size.is_multiple_of(SECTOR) {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    let id: [u8; 16] = footer[68..84].try_into().unwrap();
    let kind = u32_at(&footer, 60);
    if kind == 2 {
        if size > end {
            return Err(bad("the image is cut short"));
        }
        // The whole disk as one block at the start of the file.
        let block = size.next_power_of_two();
        let slots = vec![Slot::At(0)];
        let map = Mapped { file, size, block, sector: SECTOR, msb_first: true, slots, parent: None }.whole()?;
        return Ok(Vhd { map, id, parent: None });
    }
    if kind != 3 && kind != 4 {
        return Err(unsupported("this kind of VHD is not one notvm reads (fixed, dynamic and differencing are)"));
    }
    let header = exactly(&file, u64_at(&footer, 16), 1024, "the dynamic disk's header")?;
    if !header.starts_with(DYNAMIC) || checksum(&header, 36) != u32_at(&header, 36) {
        return Err(bad("the image's header is damaged"));
    }
    let (table, entries, block) = (u64_at(&header, 16), u64::from(u32_at(&header, 28)), u32_at(&header, 32));
    let block = u64::from(block);
    if !block.is_power_of_two() || !(4096..=256 << 20).contains(&block) {
        return Err(bad("the image's block size is not believable"));
    }
    let needed = size.div_ceil(block);
    if needed > MAX_BLOCKS || entries < needed {
        return Err(bad("the image's block map is damaged"));
    }
    // A bit a sector, in whole sectors.
    let bitmap = (block / SECTOR).div_ceil(8).next_multiple_of(SECTOR);
    let differencing = kind == 4;
    let slots = exactly(&file, table, needed as usize * 4, "the block map")?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&e| {
            let at = u64::from(u32::from_be_bytes(e)) * SECTOR;
            match u32::from_be_bytes(e) {
                0xffff_ffff if differencing => Slot::Parent,
                0xffff_ffff => Slot::Zeros,
                // The bitmap says which sectors were written. The others are the parent's, or zeros on a dynamic disk,
                // whatever the block holds there.
                _ => Slot::Partial { data: at + bitmap, bitmap: at },
            }
        })
        .collect();
    let parent = if differencing {
        Some(Parent { names: parent_names(&file, &header)?, id: header[40..56].try_into().unwrap() })
    } else {
        None
    };
    let map = Mapped { file, size, block, sector: SECTOR, msb_first: true, slots, parent: None }.whole()?;
    Ok(Vhd { map, id, parent })
}
