//! Microsoft's VHDX, from its published specification: an identifier, two headers of which the newer sound one counts,
//! a table of regions, and in two of those the metadata and the block map (BAT). Fields are little-endian, headers and
//! region tables carry a CRC-32C. A differencing VHDX marks blocks that are partly its own, with a bitmap of the
//! sectors. One whose log still has writes in it (it was not closed cleanly) is turned down, not replayed.
use super::mapped::{Mapped, Slot, MAX_BLOCKS};
use super::{bad, exactly, unsupported, MAX_SIZE};
use std::collections::HashMap;
use std::fs::File;
use std::io;

pub(super) const MAGIC: &[u8] = b"vhdxfile";
const MIB: u64 = 1 << 20;
/// The most of a metadata region that is used, and of a parent locator.
const MAX_ITEM: u32 = 64 << 10;

/// A GUID as the file has it: the first three parts little-endian, the rest as written.
pub(super) const fn guid(a: u32, b: u16, c: u16, rest: u64) -> [u8; 16] {
    let (a, b, c, d) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes(), rest.to_be_bytes());
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]
}

pub(super) const BAT: [u8; 16] = guid(0x2dc2_7766, 0xf623, 0x4200, 0x9d64_115e_9bfd_4a08);
pub(super) const METADATA: [u8; 16] = guid(0x8b7c_a206, 0x4790, 0x4b9a, 0xb8fe_575f_050f_886e);
pub(super) const FILE_PARAMETERS: [u8; 16] = guid(0xcaa1_6737, 0xfa36, 0x4d43, 0xb3b6_33f0_aa44_e76b);
pub(super) const DISK_SIZE: [u8; 16] = guid(0x2fa5_4224, 0xcd1b, 0x4876, 0xb211_5dbe_d83b_f4b8);
pub(super) const LOGICAL_SECTOR: [u8; 16] = guid(0x8141_bf1d, 0xa96f, 0x4709, 0xba47_f233_a8fa_ab5f);
const PHYSICAL_SECTOR: [u8; 16] = guid(0xcda3_48c7, 0x445d, 0x4471, 0x9cc9_e988_5251_c556);
const PAGE_83: [u8; 16] = guid(0xbeca_12ab, 0xb2e6, 0x4523, 0x93ef_c309_e000_c746);
pub(super) const PARENT_LOCATOR: [u8; 16] = guid(0xa8d3_5f2d, 0xb30b, 0x454d, 0xabf7_d3d8_4834_ab0c);

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

const CRC: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { c >> 1 ^ 0x82f6_3b78 } else { c >> 1 };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

/// CRC-32C of `bytes`, taking the four at 4 (where it is kept) as zeros.
pub(super) fn checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().enumerate().fold(!0u32, |crc, (i, &b)| {
        let b = if (4..8).contains(&i) { 0 } else { b };
        CRC[usize::from(crc as u8 ^ b)] ^ crc >> 8
    })
}

/// A GUID in the writing the parent locator uses, without the braces.
fn written(g: &[u8]) -> String {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("{:08x}-{:04x}-{:04x}-{}-{}", u32_at(g, 0), u16_at(g, 4), u16_at(g, 6), hex(&g[8..10]), hex(&g[10..16]))
}

pub(super) struct Parent {
    /// The names to try, relative to the disk's folder.
    pub names: Vec<String>,
    /// What the parent's data id must be.
    pub id: String,
}

pub(super) struct Vhdx {
    pub map: Mapped,
    /// The id that changes when the disk's data does.
    pub id: String,
    pub parent: Option<Parent>,
}

/// The sound header with the higher number.
fn header(file: &File) -> io::Result<Vec<u8>> {
    let mut best: Option<Vec<u8>> = None;
    for at in [64 << 10, 128 << 10] {
        let h = exactly(file, at, 4096, "a header")?;
        if h.starts_with(b"head")
            && checksum(&h) == u32_at(&h, 4)
            && best.as_ref().is_none_or(|b| u64_at(b, 8) < u64_at(&h, 8))
        {
            best = Some(h);
        }
    }
    best.ok_or_else(|| bad("both of the image's headers are damaged"))
}

/// Where the block map and the metadata are: the place and length of each.
fn regions(file: &File) -> io::Result<((u64, u64), (u64, u64))> {
    let length = file.metadata()?.len();
    let mut table = None;
    for at in [192 << 10, 256 << 10] {
        let t = exactly(file, at, 64 << 10, "the region table")?;
        if t.starts_with(b"regi") && checksum(&t) == u32_at(&t, 4) {
            table = Some(t);
            break;
        }
    }
    let table = table.ok_or_else(|| bad("both of the image's region tables are damaged"))?;
    let count = u32_at(&table, 8) as usize;
    if count > 2047 {
        return Err(bad("the image's region table is damaged"));
    }
    let (mut bat, mut metadata) = (None, None);
    for entry in table[16..].as_chunks::<32>().0.iter().take(count) {
        let place = (u64_at(entry, 16), u64::from(u32_at(entry, 24)));
        if entry[..16] == BAT {
            bat = Some(place);
        } else if entry[..16] == METADATA {
            metadata = Some(place);
        } else if u32_at(entry, 28) & 1 != 0 {
            return Err(unsupported("the image needs a part of VHDX that notvm does not know"));
        }
    }
    match (bat, metadata) {
        (Some(bat), Some(metadata))
            if [bat, metadata]
                .iter()
                .all(|&(at, len)| at >= MIB && at.checked_add(len).is_some_and(|e| e <= length)) =>
        {
            Ok((bat, metadata))
        }
        _ => Err(bad("the image's region table is damaged")),
    }
}

/// The metadata items by their ids.
fn items(file: &File, (at, len): (u64, u64)) -> io::Result<HashMap<[u8; 16], Vec<u8>>> {
    let damaged = || bad("the image's metadata is damaged");
    let table = exactly(file, at, 64 << 10, "the metadata")?;
    let count = usize::from(u16_at(&table, 10));
    if !table.starts_with(b"metadata") || count > 2047 {
        return Err(damaged());
    }
    let mut items = HashMap::new();
    for entry in table[32..].as_chunks::<32>().0.iter().take(count) {
        let id: [u8; 16] = entry[..16].try_into().unwrap();
        if ![FILE_PARAMETERS, DISK_SIZE, LOGICAL_SECTOR, PHYSICAL_SECTOR, PAGE_83, PARENT_LOCATOR].contains(&id) {
            // Bit 2: the disk cannot be read right without it.
            if u32_at(entry, 24) & 4 != 0 {
                return Err(unsupported("the image needs a part of VHDX that notvm does not know"));
            }
            continue;
        }
        let (offset, size) = (u32_at(entry, 16), u32_at(entry, 20));
        if size > MAX_ITEM || u64::from(offset) + u64::from(size) > len {
            return Err(damaged());
        }
        let at = at.saturating_add(u64::from(offset));
        items.insert(id, exactly(file, at, size as usize, "the metadata")?);
    }
    Ok(items)
}

/// What a differencing disk says of the one it sits on.
fn locator(item: &[u8]) -> io::Result<Parent> {
    let damaged = || bad("the image's note of the disk it sits on is damaged");
    let count = usize::from(u16_at(item.get(..20).ok_or_else(damaged)?, 18));
    let text = |at: u32, len: u16| -> Option<String> {
        let bytes = item.get(at as usize..)?.get(..usize::from(len))?;
        let units = bytes.as_chunks::<2>().0.iter().map(|&u| u16::from_le_bytes(u));
        char::decode_utf16(units).collect::<Result<String, _>>().ok()
    };
    let (mut names, mut id) = (Vec::new(), None);
    for n in 0..count {
        let entry = item.get(20 + n * 12..).and_then(|rest| rest.get(..12)).ok_or_else(damaged)?;
        let key = text(u32_at(entry, 0), u16_at(entry, 8)).ok_or_else(damaged)?;
        let value = text(u32_at(entry, 4), u16_at(entry, 10)).ok_or_else(damaged)?;
        match key.as_str() {
            "relative_path" => {
                let name = value.replace('\\', "/");
                let name = name.strip_prefix("./").unwrap_or(&name);
                names.push(name.to_string());
                // And the file's own name, for images that have been put together since. The id says if it is right.
                if let Some((_, last)) = name.rsplit_once('/') {
                    names.push(last.to_string());
                }
            }
            "parent_linkage" => id = Some(value.trim_matches(['{', '}']).to_ascii_lowercase()),
            _ => {}
        }
    }
    Ok(Parent { names, id: id.ok_or_else(damaged)? })
}

pub(super) fn open(file: File) -> io::Result<Vhdx> {
    let h = header(&file)?;
    if u16_at(&h, 66) != 1 {
        return Err(unsupported("this version of VHDX is not one notvm reads (1 is)"));
    }
    if h[48..64] != [0; 16] {
        return Err(unsupported(
            "the image was not closed cleanly, and its last writes are still in its log. Attach it in Windows (or run \
             qemu-img check -r all on it) and shut it down cleanly, then import it",
        ));
    }
    let id = written(&h[32..48]);
    let (bat, metadata) = regions(&file)?;
    let items = items(&file, metadata)?;
    let item = |id: [u8; 16], len: usize| {
        items.get(&id).filter(|i| i.len() >= len).ok_or_else(|| bad("the image's metadata is damaged"))
    };
    let parameters = item(FILE_PARAMETERS, 8)?;
    let (block, differencing) = (u64::from(u32_at(parameters, 0)), u32_at(parameters, 4) & 2 != 0);
    let size = u64_at(item(DISK_SIZE, 8)?, 0);
    let sector = u64::from(u32_at(item(LOGICAL_SECTOR, 4)?, 0));
    if !block.is_power_of_two() || !(MIB..=256 * MIB).contains(&block) || !matches!(sector, 512 | 4096) {
        return Err(bad("the image's layout is not believable"));
    }
    if sector != 512 {
        return Err(unsupported(
            "the disk has sectors of 4096 bytes, and notvm's have 512, so a system on it would not find its partitions",
        ));
    }
    if size == 0 || size > MAX_SIZE || !size.is_multiple_of(sector) {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    let blocks = size.div_ceil(block);
    if blocks > MAX_BLOCKS {
        return Err(unsupported("the image is too large for blocks as small as its own"));
    }
    // After the entries of so many blocks comes one for the bitmap of their sectors: a chunk, of 2^23 sectors.
    let ratio = (sector << 23) / block;
    let entries = if differencing { blocks.div_ceil(ratio) * (ratio + 1) } else { blocks + (blocks - 1) / ratio };
    if entries.checked_mul(8).is_none_or(|bytes| bytes > bat.1) {
        return Err(bad("the image's block map is too short"));
    }
    let table = exactly(&file, bat.0, entries as usize * 8, "the block map")?;
    let table: Vec<u64> = table.as_chunks::<8>().0.iter().map(|&e| u64::from_le_bytes(e)).collect();
    // The state in the low three bits, and the place in MiB from bit 20 on.
    let place = |entry: u64| {
        let at = entry >> 20;
        at.checked_mul(MIB).filter(|&at| at > 0).ok_or_else(|| bad("the image's block map is damaged"))
    };
    let slots = (0..blocks)
        .map(|n| {
            let entry = table[(n + n / ratio) as usize];
            Ok(match entry & 7 {
                0 if differencing => Slot::Parent,
                0..=3 => Slot::Zeros,
                6 => Slot::At(place(entry)?),
                7 if differencing => {
                    let bitmaps = table[(n / ratio * (ratio + 1) + ratio) as usize];
                    if bitmaps & 7 != 6 {
                        return Err(bad("the image's block map is damaged"));
                    }
                    // This block's share of the chunk's bitmap.
                    let bitmap = place(bitmaps)?.saturating_add(n % ratio * (block / sector / 8));
                    Slot::Partial { data: place(entry)?, bitmap }
                }
                _ => return Err(bad("the image's block map is damaged")),
            })
        })
        .collect::<io::Result<Vec<Slot>>>()?;
    let parent = if differencing { Some(locator(item(PARENT_LOCATOR, 20)?)?) } else { None };
    let map = Mapped { file, size, block, sector, msb_first: false, slots, parent: None }.whole()?;
    Ok(Vhdx { map, id, parent })
}
