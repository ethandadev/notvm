//! FAT32, as Microsoft's "FAT: General Overview of On-Disk Format" has it, with long names.

use super::{clusters_for, copy_in, dos_time, serial_number, Node};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::time::SystemTime;

const SECTOR: u64 = 512;
const RESERVED: u64 = 32;
const FATS: u64 = 2;
/// Fewer clusters than this is FAT16, whatever the boot sector says.
const FEWEST_CLUSTERS: u64 = 65_525;
/// The most entries a folder holds (2 MiB of them).
const MOST_SLOTS: usize = 65_536;
const END: u32 = 0x0fff_ffff;

const READ_ONLY_NONE: u8 = 0;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LONG_NAME: u8 = 0x0f;

/// The characters a short name may hold besides capitals and digits.
const SHORT_SPECIAL: &[u8] = b"$%'-_@~`!(){}^#&";

fn short_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || SHORT_SPECIAL.contains(&c)
}

/// The name as an 8.3 name, if it is one already: in capitals, and nothing to be lost.
fn exact_short(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = name.split_once('.').unwrap_or((name, ""));
    let fine = |part: &str, most| part.len() <= most && part.bytes().all(short_char);
    if base.is_empty() || !fine(base, 8) || !fine(ext, 3) || (name.contains('.') && ext.is_empty()) {
        return None;
    }
    Some(padded(base.as_bytes(), ext.as_bytes()))
}

fn padded(base: &[u8], ext: &[u8]) -> [u8; 11] {
    let mut short = [b' '; 11];
    short[..base.len()].copy_from_slice(base);
    short[8..8 + ext.len()].copy_from_slice(ext);
    short
}

/// The number to try next after a start and an ending, with so many digits.
type Tried = HashMap<([u8; 11], usize), u32>;

/// A short name for a long one, `BASE~N.EXT`, that no other in the folder has. `tried` is what was found taken for
/// the folder's other names, which is not looked through again: a folder can hold thousands that begin alike.
fn made_short(name: &str, taken: &HashSet<[u8; 11]>, tried: &mut Tried) -> [u8; 11] {
    let name = name.trim_start_matches('.');
    let (base, ext) = match name.rfind('.') {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => (name, ""),
    };
    let keep = |part: &str, most: usize| -> Vec<u8> {
        part.chars()
            .filter(|&c| c != ' ' && c != '.')
            .map(|c| {
                let c = c.to_ascii_uppercase();
                if c.is_ascii() && short_char(c as u8) {
                    c as u8
                } else {
                    b'_'
                }
            })
            .take(most)
            .collect()
    };
    let mut base = keep(base, 8);
    if base.is_empty() {
        base.push(b'_');
    }
    let ext = keep(ext, 3);
    for digits in 1.. {
        let start = &base[..base.len().min(7 - digits)];
        let next = tried.entry((padded(start, &ext), digits)).or_insert(10u32.pow(digits as u32 - 1));
        while *next < 10u32.pow(digits as u32) {
            let short = padded(&[start, format!("~{next}").as_bytes()].concat(), &ext);
            *next += 1;
            if !taken.contains(&short) {
                return short;
            }
        }
    }
    unreachable!("a folder has fewer entries than there are names")
}

/// How many entries a name takes: its long-name entries, if it needs them, and its short one.
fn slots(name: &str) -> usize {
    match exact_short(name) {
        Some(_) => 1,
        None => 1 + name.encode_utf16().count().div_ceil(13),
    }
}

/// Whether every folder's names fit in a FAT32 folder.
pub(super) fn fits(top: &[Node]) -> bool {
    fn folder(children: &[Node], own: usize) -> bool {
        own + children.iter().map(|c| slots(c.name())).sum::<usize>() <= MOST_SLOTS
            && children.iter().all(|c| match c {
                Node::Folder { children, .. } => folder(children, 2),
                Node::File { .. } => true,
            })
    }
    folder(top, 1)
}

/// Where a file or folder is: its first cluster, and how many it has.
struct Place {
    first: u32,
    count: u32,
    children: Vec<Place>,
}

/// The bytes of a folder's entries, `own` of them its own (the label, or `.` and `..`).
fn folder_bytes(children: &[Node], own: usize) -> u64 {
    32 * (own + children.iter().map(|c| slots(c.name())).sum::<usize>()) as u64
}

fn place(nodes: &[Node], cluster: u64, next: &mut u64) -> Vec<Place> {
    nodes
        .iter()
        .map(|node| {
            let count = match node {
                Node::File { size, .. } => clusters_for(*size, cluster),
                Node::Folder { children, .. } => clusters_for(folder_bytes(children, 2), cluster).max(1),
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

fn entry(short: &[u8; 11], attr: u8, first: u32, size: u32, at: SystemTime) -> [u8; 32] {
    let (date, time, hundredths) = dos_time(at, false);
    let mut e = [0u8; 32];
    e[..11].copy_from_slice(short);
    e[11] = attr;
    e[12] = READ_ONLY_NONE;
    e[13] = hundredths;
    e[14..16].copy_from_slice(&time.to_le_bytes());
    e[16..18].copy_from_slice(&date.to_le_bytes());
    e[18..20].copy_from_slice(&date.to_le_bytes());
    e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
    e[22..24].copy_from_slice(&time.to_le_bytes());
    e[24..26].copy_from_slice(&date.to_le_bytes());
    e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

fn short_checksum(short: &[u8; 11]) -> u8 {
    short.iter().fold(0u8, |sum, &b| sum.rotate_right(1).wrapping_add(b))
}

/// The long-name entries of `name`, in the order they are written, before its short entry.
fn long_entries(name: &str, short: &[u8; 11]) -> Vec<[u8; 32]> {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    let count = units.len().div_ceil(13);
    if !units.len().is_multiple_of(13) {
        units.push(0);
    }
    units.resize(count * 13, 0xffff);
    let sum = short_checksum(short);
    (0..count)
        .rev()
        .map(|i| {
            let mut e = [0u8; 32];
            e[0] = (i + 1) as u8 | if i + 1 == count { 0x40 } else { 0 };
            e[11] = ATTR_LONG_NAME;
            e[13] = sum;
            let part = &units[i * 13..i * 13 + 13];
            let at = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
            for (unit, &offset) in part.iter().zip(&at) {
                e[offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
            }
            e
        })
        .collect()
}

/// A folder's entries: `own` first, then its children's.
fn folder_entries(children: &[Node], places: &[Place], own: Vec<[u8; 32]>) -> Vec<u8> {
    // In capitals, as names are looked for: a short name made for one is not to be what another is called.
    let mut taken: HashSet<[u8; 11]> =
        children.iter().filter_map(|c| exact_short(&c.name().to_ascii_uppercase())).collect();
    let mut tried = Tried::new();
    let mut out: Vec<u8> = own.concat();
    for (child, place) in children.iter().zip(places) {
        let name = child.name();
        let short = match exact_short(name) {
            Some(short) => short,
            None => {
                let short = made_short(name, &taken, &mut tried);
                taken.insert(short);
                long_entries(name, &short).iter().for_each(|e| out.extend_from_slice(e));
                short
            }
        };
        let e = match child {
            Node::File { size, modified, .. } => entry(&short, ATTR_ARCHIVE, place.first, *size as u32, *modified),
            Node::Folder { modified, .. } => entry(&short, ATTR_DIRECTORY, place.first, 0, *modified),
        };
        out.extend_from_slice(&e);
    }
    out
}

fn label_bytes(label: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    for (slot, c) in out.iter_mut().zip(label.bytes().filter(|&c| short_char(c.to_ascii_uppercase()))) {
        *slot = c.to_ascii_uppercase();
    }
    out
}

pub(super) fn write(image: &File, top: &[Node], label: &str, spare: u64) -> io::Result<()> {
    let estimate = super::total_size(top) + spare;
    // Microsoft's sizes: 512 bytes to 260 MiB, then 4, 8 and 16 KiB to 8, 16 and 32 GiB, 32 KiB above.
    let sizes: [(u64, u64); 4] = [(260 << 20, 1), (8 << 30, 8), (16 << 30, 16), (32 << 30, 32)];
    let per_cluster = sizes.iter().find(|(most, _)| estimate <= *most).map_or(64, |c| c.1);
    let cluster = per_cluster * SECTOR;
    let root_count = clusters_for(folder_bytes(top, 1), cluster).max(1);
    let mut next = 2 + root_count;
    let places = place(top, cluster, &mut next);
    let used = next - 2;
    let clusters = (used + spare.div_ceil(cluster)).max(FEWEST_CLUSTERS + 16);
    if clusters >= 0x0fff_fff5 {
        return Err(io::Error::other("that is too much for a FAT32 stick"));
    }
    let fat_sectors = ((clusters + 2) * 4).div_ceil(SECTOR);
    let total = RESERVED + FATS * fat_sectors + clusters * per_cluster;
    let total32 = u32::try_from(total).map_err(|_| io::Error::other("that is too much for a FAT32 stick"))?;
    image.set_len(total * SECTOR)?;
    let heap = (RESERVED + FATS * fat_sectors) * SECTOR;
    let at = |c: u32| heap + (u64::from(c) - 2) * cluster;

    // The table of clusters: every file and folder in one run.
    let mut fat = vec![0u32; next as usize];
    fat[0] = 0x0fff_fff8;
    fat[1] = END;
    let mut chain = |first: u32, count: u32| {
        for c in first..first + count {
            fat[c as usize] = if c + 1 == first + count { END } else { c + 1 };
        }
    };
    chain(2, root_count as u32);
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
    for copy in 0..FATS {
        image.write_all_at(&fat_bytes, (RESERVED + copy * fat_sectors) * SECTOR)?;
    }

    // The folders, then the files' contents.
    let label = label_bytes(label);
    let now = SystemTime::now();
    let root = folder_entries(top, &places, vec![entry(&label, ATTR_VOLUME, 0, 0, now)]);
    image.write_all_at(&root, at(2))?;
    fn contents(
        image: &File,
        nodes: &[Node],
        places: &[Place],
        parent: u32,
        at: &dyn Fn(u32) -> u64,
    ) -> io::Result<()> {
        for (node, place) in nodes.iter().zip(places) {
            match node {
                Node::File { source, size, .. } => {
                    if *size > 0 {
                        copy_in(image, at(place.first), source, *size)?;
                    }
                }
                Node::Folder { children, modified, .. } => {
                    let mut dot = [b' '; 11];
                    dot[0] = b'.';
                    let mut dotdot = dot;
                    dotdot[1] = b'.';
                    let own = vec![
                        entry(&dot, ATTR_DIRECTORY, place.first, 0, *modified),
                        entry(&dotdot, ATTR_DIRECTORY, parent, 0, *modified),
                    ];
                    image.write_all_at(&folder_entries(children, &place.children, own), at(place.first))?;
                    contents(image, children, &place.children, place.first, at)?;
                }
            }
        }
        Ok(())
    }
    // The root is cluster 0 to `..`.
    contents(image, top, &places, 0, &at)?;

    // The boot sector, and the note of what is free, each twice.
    let mut boot = [0u8; 512];
    boot[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"MSWIN4.1");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = per_cluster as u8;
    boot[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    boot[16] = FATS as u8;
    boot[21] = 0xf8;
    boot[24..26].copy_from_slice(&32u16.to_le_bytes());
    boot[26..28].copy_from_slice(&64u16.to_le_bytes());
    boot[32..36].copy_from_slice(&total32.to_le_bytes());
    boot[36..40].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
    boot[44..48].copy_from_slice(&2u32.to_le_bytes());
    boot[48..50].copy_from_slice(&1u16.to_le_bytes());
    boot[50..52].copy_from_slice(&6u16.to_le_bytes());
    boot[64] = 0x80;
    boot[66] = 0x29;
    boot[67..71].copy_from_slice(&serial_number().to_le_bytes());
    boot[71..82].copy_from_slice(&label);
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut info = [0u8; 512];
    info[..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
    info[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
    info[488..492].copy_from_slice(&((clusters - used) as u32).to_le_bytes());
    info[492..496].copy_from_slice(&(next as u32).to_le_bytes());
    info[508..512].copy_from_slice(&0xaa55_0000u32.to_le_bytes());
    let mut third = [0u8; 512];
    third[510..512].copy_from_slice(&[0x55, 0xaa]);
    for start in [0, 6] {
        image.write_all_at(&boot, start * SECTOR)?;
        image.write_all_at(&info, (start + 1) * SECTOR)?;
        image.write_all_at(&third, (start + 2) * SECTOR)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_are_kept_or_made() {
        assert_eq!(exact_short("README.TXT"), Some(*b"README  TXT"));
        assert_eq!(exact_short("A"), Some(*b"A          "));
        assert_eq!(exact_short("readme.txt"), None);
        assert_eq!(exact_short("LONGERNAME.TXT"), None);
        assert_eq!(exact_short("A.B.C"), None);
        assert_eq!(exact_short(".HIDDEN"), None);
        assert_eq!(exact_short("A."), None);
        let mut taken = HashSet::new();
        let first = made_short("Holiday photos.jpeg", &taken, &mut Tried::new());
        assert_eq!(&first, b"HOLIDA~1JPE");
        taken.insert(first);
        assert_eq!(&made_short("Holiday photos 2.jpeg", &taken, &mut Tried::new()), b"HOLIDA~2JPE");
        assert_eq!(&made_short(".bashrc", &taken, &mut Tried::new()), b"BASHRC~1   ");
        assert_eq!(&made_short("日本語.txt", &taken, &mut Tried::new()), b"___~1   TXT");
        for n in 1..10 {
            taken.insert(made_short("Holiday photos.jpeg", &taken, &mut Tried::new()));
            assert!(taken.len() > n);
        }
        assert_eq!(&made_short("Holiday photos.jpeg", &taken, &mut Tried::new()), b"HOLID~11JPE");
    }

    #[test]
    fn a_long_name_is_cut_into_entries_with_the_short_names_sum() {
        let short = *b"HOLIDA~1JPE";
        let entries = long_entries("Holiday photos.jpeg", &short);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0][0], 0x42);
        assert_eq!(entries[1][0], 0x01);
        assert!(entries.iter().all(|e| e[11] == ATTR_LONG_NAME && e[13] == short_checksum(&short)));
        // "Holiday photo" in the first part, then "s.jpeg", its end, and padding.
        assert_eq!(&entries[1][1..3], &[b'H', 0]);
        assert_eq!(&entries[0][1..3], &[b's', 0]);
        let units: Vec<u16> = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
            .iter()
            .map(|&o| u16::from_le_bytes([entries[0][o], entries[0][o + 1]]))
            .collect();
        assert_eq!(&units[..7], &[b's' as u16, b'.' as u16, b'j' as u16, b'p' as u16, b'e' as u16, b'g' as u16, 0]);
        assert!(units[7..].iter().all(|&u| u == 0xffff));
    }

    /// The short names of files called `names`, in one folder.
    fn shorts(names: impl Iterator<Item = String>) -> Vec<[u8; 11]> {
        let at = SystemTime::UNIX_EPOCH;
        let nodes: Vec<Node> =
            names.map(|name| Node::File { name, source: "".into(), size: 0, modified: at }).collect();
        let places: Vec<Place> = nodes.iter().map(|_| Place { first: 0, count: 0, children: Vec::new() }).collect();
        let entries = folder_entries(&nodes, &places, Vec::new());
        entries.chunks(32).filter(|e| e[11] != ATTR_LONG_NAME).map(|e| e[..11].try_into().unwrap()).collect()
    }

    #[test]
    fn a_made_name_is_not_what_another_file_is_called() {
        // Looked for without regard to case, "longna~1.txt" is to find that file and not the other.
        let made = shorts(["longname.txt", "longna~1.txt"].into_iter().map(String::from));
        assert_eq!(made, [*b"LONGNA~2TXT", *b"LONGNA~3TXT"]);
    }

    #[test]
    fn many_names_that_begin_alike_are_told_apart_soon() {
        let start = std::time::Instant::now();
        let names = (0..10_000).flat_map(|n| [format!("Screenshot number {n}.png"), format!("IMG_{n:04}.jpeg")]);
        assert_eq!(shorts(names).iter().collect::<HashSet<_>>().len(), 20_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }
}
