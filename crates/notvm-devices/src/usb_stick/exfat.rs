//! exFAT, as Microsoft's "exFAT file system specification" has it: the boot region and its checksum, the table of
//! clusters, the bitmap of those in use, the table of capitals, and the folders' entry sets with their checksums.

use super::{clusters_for, copy_in, dos_time, serial_number, upcase_unit, upcased, Node};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

const SECTOR: u64 = 512;
const SECTOR_SHIFT: u8 = 9;
/// Where the table of clusters starts: past both boot regions, on a 64 KiB line.
const FAT_OFFSET: u64 = 128;
const END: u32 = 0xffff_ffff;

const LABEL: u8 = 0x83;
const BITMAP: u8 = 0x81;
const UPCASE: u8 = 0x82;
const FILE: u8 = 0x85;
const STREAM: u8 = 0xc0;
const NAME: u8 = 0xc1;
const ATTR_DIRECTORY: u16 = 0x10;
const ATTR_ARCHIVE: u16 = 0x20;
/// The stream's clusters are given, and are found by the table of clusters.
const ALLOCATION_POSSIBLE: u8 = 1;
/// The times are UTC, as the offset's top bit says.
const UTC: u8 = 0x80;

/// The table of capitals, compressed as the specification allows: a run of letters that are their own capitals is
/// 0xFFFF and the length of the run.
pub(super) fn upcase_table() -> Vec<u8> {
    let mut units = Vec::new();
    let mut unit = 0u32;
    while unit <= 0xffff {
        let up = upcase_unit(unit as u16);
        if u32::from(up) != unit {
            units.push(up);
            unit += 1;
            continue;
        }
        let start = unit;
        while unit <= 0xffff && u32::from(upcase_unit(unit as u16)) == unit && unit - start < 0xffff {
            unit += 1;
        }
        units.extend([0xffff, (unit - start) as u16]);
    }
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

fn checksum32(bytes: &[u8], skip: &[usize]) -> u32 {
    bytes
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .fold(0u32, |c, (_, &b)| c.rotate_right(1).wrapping_add(b.into()))
}

fn checksum16(bytes: &[u8], skip: &[usize]) -> u16 {
    bytes
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .fold(0u16, |c, (_, &b)| c.rotate_right(1).wrapping_add(b.into()))
}

/// The hash of a name that folders keep beside it, of its capitals.
fn name_hash(name: &str) -> u16 {
    let bytes: Vec<u8> = upcased(name).iter().flat_map(|u| u.to_le_bytes()).collect();
    checksum16(&bytes, &[])
}

/// How many entries a name's set takes: the file entry, the stream's, and one for each 15 characters.
fn set_entries(name: &str) -> u64 {
    2 + name.encode_utf16().count().div_ceil(15) as u64
}

fn folder_bytes(children: &[Node], own: u64) -> u64 {
    32 * (own + children.iter().map(|c| set_entries(c.name())).sum::<u64>())
}

struct Place {
    first: u32,
    count: u32,
    children: Vec<Place>,
}

fn place(nodes: &[Node], cluster: u64, next: &mut u64) -> Vec<Place> {
    nodes
        .iter()
        .map(|node| {
            let count = match node {
                Node::File { size, .. } => clusters_for(*size, cluster),
                Node::Folder { children, .. } => clusters_for(folder_bytes(children, 0), cluster).max(1),
            };
            let first = if count == 0 { 0 } else { *next };
            *next += count;
            let children = match node {
                Node::Folder { children, .. } => place(children, cluster, next),
                Node::File { .. } => Vec::new(),
            };
            Place { first: first as u32, count: count as u32, children }
        })
        .collect()
}

/// The entry set of a file or folder.
fn entry_set(node: &Node, place: &Place, cluster: u64) -> Vec<u8> {
    let name = node.name();
    let units: Vec<u16> = name.encode_utf16().collect();
    let (attributes, length) = match node {
        Node::File { size, .. } => (ATTR_ARCHIVE, *size),
        Node::Folder { .. } => (ATTR_DIRECTORY, u64::from(place.count) * cluster),
    };
    let (date, time, hundredths) = dos_time(node.modified(), true);
    let stamp = u32::from(date) << 16 | u32::from(time);
    let names = units.len().div_ceil(15);
    let mut set = vec![0u8; 32 * (2 + names)];
    let file = &mut set[..32];
    file[0] = FILE;
    file[1] = (1 + names) as u8;
    file[4..6].copy_from_slice(&attributes.to_le_bytes());
    for at in [8, 12, 16] {
        file[at..at + 4].copy_from_slice(&stamp.to_le_bytes());
    }
    file[20] = hundredths;
    file[21] = hundredths;
    file[22..25].copy_from_slice(&[UTC; 3]);
    let stream = &mut set[32..64];
    stream[0] = STREAM;
    stream[1] = ALLOCATION_POSSIBLE;
    stream[3] = units.len() as u8;
    stream[4..6].copy_from_slice(&name_hash(name).to_le_bytes());
    stream[8..16].copy_from_slice(&length.to_le_bytes());
    stream[20..24].copy_from_slice(&place.first.to_le_bytes());
    stream[24..32].copy_from_slice(&length.to_le_bytes());
    for (i, part) in units.chunks(15).enumerate() {
        let e = &mut set[64 + 32 * i..96 + 32 * i];
        e[0] = NAME;
        for (j, unit) in part.iter().enumerate() {
            e[2 + 2 * j..4 + 2 * j].copy_from_slice(&unit.to_le_bytes());
        }
    }
    let sum = checksum16(&set, &[2, 3]);
    set[2..4].copy_from_slice(&sum.to_le_bytes());
    set
}

fn folder_entries(children: &[Node], places: &[Place], cluster: u64, own: Vec<u8>) -> Vec<u8> {
    let mut out = own;
    for (child, place) in children.iter().zip(places) {
        out.extend(entry_set(child, place, cluster));
    }
    out
}

fn special(kind: u8, first: u32, length: u64, checksum: Option<u32>) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[0] = kind;
    if let Some(sum) = checksum {
        e[4..8].copy_from_slice(&sum.to_le_bytes());
    }
    e[20..24].copy_from_slice(&first.to_le_bytes());
    e[24..32].copy_from_slice(&length.to_le_bytes());
    e
}

pub(super) fn write(image: &File, top: &[Node], label: &str, spare: u64) -> io::Result<()> {
    let estimate = super::total_size(top) + spare;
    // Microsoft's sizes: 4 KiB to 256 MiB, 32 KiB to 32 GiB, 128 KiB above.
    let per_cluster: u64 =
        [(256 << 20, 8), (32 << 30, 64)].iter().find(|(most, _)| estimate <= *most).map_or(256, |c| c.1);
    let cluster = per_cluster * SECTOR;
    let upcase = upcase_table();
    let upcase_count = clusters_for(upcase.len() as u64, cluster);
    let root_count = clusters_for(folder_bytes(top, 3), cluster).max(1);
    // The bitmap comes first, and its size hangs on the number of clusters, its own among them.
    let mut rest = 0;
    place(top, cluster, &mut rest);
    let without_bitmap = upcase_count + root_count + rest + spare.div_ceil(cluster);
    let mut bitmap_count = 1;
    let clusters = loop {
        let clusters = (without_bitmap + bitmap_count).max(64);
        let needed = clusters_for(clusters.div_ceil(8), cluster);
        if needed <= bitmap_count {
            break clusters;
        }
        bitmap_count = needed;
    };
    let clusters32 = u32::try_from(clusters).ok().filter(|&c| c <= 0xffff_fff5);
    let clusters32 = clusters32.ok_or_else(|| io::Error::other("that is too much for an exFAT stick"))?;
    let fat_sectors = ((clusters + 2) * 4).div_ceil(SECTOR);
    let heap_offset = (FAT_OFFSET + fat_sectors).next_multiple_of(per_cluster);
    let volume = heap_offset + clusters * per_cluster;
    image.set_len(volume * SECTOR)?;
    let at = |c: u32| (heap_offset + (u64::from(c) - 2) * per_cluster) * SECTOR;

    let bitmap_first = 2u32;
    let upcase_first = bitmap_first + bitmap_count as u32;
    let root_first = upcase_first + upcase_count as u32;
    let mut next = u64::from(root_first) + root_count;
    let places = place(top, cluster, &mut next);
    let used = next - 2;

    let mut fat = vec![0u32; next as usize];
    fat[0] = 0xffff_fff8;
    fat[1] = END;
    let mut chain = |first: u32, count: u32| {
        for c in first..first + count {
            fat[c as usize] = if c + 1 == first + count { END } else { c + 1 };
        }
    };
    chain(bitmap_first, bitmap_count as u32);
    chain(upcase_first, upcase_count as u32);
    chain(root_first, root_count as u32);
    fn chains(places: &[Place], chain: &mut dyn FnMut(u32, u32)) {
        for p in places {
            if p.count > 0 {
                chain(p.first, p.count);
            }
            chains(&p.children, chain);
        }
    }
    chains(&places, &mut chain);
    let fat_bytes: Vec<u8> = fat.iter().flat_map(|e| e.to_le_bytes()).collect();
    image.write_all_at(&fat_bytes, FAT_OFFSET * SECTOR)?;

    // Every cluster in use is at the start of the heap.
    let bitmap_length = clusters.div_ceil(8);
    let mut bitmap = vec![0xffu8; (used / 8) as usize];
    if !used.is_multiple_of(8) {
        bitmap.push((1u8 << (used % 8)) - 1);
    }
    image.write_all_at(&bitmap, at(bitmap_first))?;
    image.write_all_at(&upcase, at(upcase_first))?;

    let mut own = Vec::new();
    let label: Vec<u16> = label.encode_utf16().take(11).collect();
    let mut label_entry = [0u8; 32];
    label_entry[0] = LABEL;
    label_entry[1] = label.len() as u8;
    for (i, unit) in label.iter().enumerate() {
        label_entry[2 + 2 * i..4 + 2 * i].copy_from_slice(&unit.to_le_bytes());
    }
    own.extend_from_slice(&label_entry);
    own.extend_from_slice(&special(BITMAP, bitmap_first, bitmap_length, None));
    own.extend_from_slice(&special(UPCASE, upcase_first, upcase.len() as u64, Some(checksum32(&upcase, &[]))));
    image.write_all_at(&folder_entries(top, &places, cluster, own), at(root_first))?;
    fn contents(
        image: &File,
        nodes: &[Node],
        places: &[Place],
        cluster: u64,
        at: &dyn Fn(u32) -> u64,
    ) -> io::Result<()> {
        for (node, place) in nodes.iter().zip(places) {
            match node {
                Node::File { source, size, .. } => {
                    if *size > 0 {
                        copy_in(image, at(place.first), source, *size)?;
                    }
                }
                Node::Folder { children, .. } => {
                    let entries = folder_entries(children, &place.children, cluster, Vec::new());
                    image.write_all_at(&entries, at(place.first))?;
                    contents(image, children, &place.children, cluster, at)?;
                }
            }
        }
        Ok(())
    }
    contents(image, top, &places, cluster, &at)?;

    // The boot region, written twice: the boot sector, eight extended ones, two empty, and the checksum of them.
    let mut region = vec![0u8; 12 * SECTOR as usize];
    let boot = &mut region[..512];
    boot[..3].copy_from_slice(&[0xeb, 0x76, 0x90]);
    boot[3..11].copy_from_slice(b"EXFAT   ");
    boot[72..80].copy_from_slice(&volume.to_le_bytes());
    boot[80..84].copy_from_slice(&(FAT_OFFSET as u32).to_le_bytes());
    boot[84..88].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
    boot[88..92].copy_from_slice(&(heap_offset as u32).to_le_bytes());
    boot[92..96].copy_from_slice(&clusters32.to_le_bytes());
    boot[96..100].copy_from_slice(&root_first.to_le_bytes());
    boot[100..104].copy_from_slice(&serial_number().to_le_bytes());
    boot[104..106].copy_from_slice(&0x0100u16.to_le_bytes());
    boot[108] = SECTOR_SHIFT;
    boot[109] = per_cluster.trailing_zeros() as u8;
    boot[110] = 1;
    boot[111] = 0x80;
    boot[112] = (used * 100 / clusters) as u8;
    boot[120..510].fill(0xf4);
    boot[510..512].copy_from_slice(&[0x55, 0xaa]);
    for sector in 1..9 {
        let end = (sector + 1) * 512;
        region[end - 4..end].copy_from_slice(&0xaa55_0000u32.to_le_bytes());
    }
    let sum = checksum32(&region[..11 * 512], &[106, 107, 112]);
    for word in region[11 * 512..].chunks_mut(4) {
        word.copy_from_slice(&sum.to_le_bytes());
    }
    image.write_all_at(&region, 0)?;
    image.write_all_at(&region, 12 * SECTOR)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_of_capitals_maps_letters_and_compresses_the_rest() {
        let table = upcase_table();
        let units: Vec<u16> = table.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        // Expanded again, it maps every unit.
        let mut map = Vec::new();
        let mut i = 0;
        while i < units.len() {
            if units[i] == 0xffff {
                let start = map.len() as u32;
                map.extend((start..start + u32::from(units[i + 1])).map(|u| u as u16));
                i += 2;
            } else {
                map.push(units[i]);
                i += 1;
            }
        }
        assert_eq!(map.len(), 0x10000);
        assert_eq!(map['a' as usize], 'A' as u16);
        assert_eq!(map['é' as usize], 'É' as u16);
        assert_eq!(map['A' as usize], 'A' as u16);
        assert_eq!(map['ß' as usize], 'ß' as u16);
        assert!(table.len() < 12_000, "{}", table.len());
    }

    #[test]
    fn a_names_hash_is_of_its_capitals() {
        assert_eq!(name_hash("readme.txt"), name_hash("README.TXT"));
        assert_ne!(name_hash("a"), name_hash("b"));
    }
}
