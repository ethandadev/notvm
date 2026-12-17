//! The frames in this directory were made by the `zstd` program (version 1.6.0), which is built on the library qemu
//! uses, from data that `text` and `mixed` make again here; the script that made them, `make-fixtures.py`, has the
//! same generators (the two have to agree).
use super::*;
use crate::fuzz::Rng;

const WORDS: [&str; 19] = [
    "the", "quick", "disk", "cluster", "image", "virtual", "machine", "zstd", "block", "of", "and", "qcow2", "backing",
    "file", "sparse", "literal", "match", "offset", "table",
];

pub(in crate::import) fn text(n: usize) -> Vec<u8> {
    let mut r = Rng::new(5);
    let mut o = Vec::new();
    while o.len() < n {
        o.extend(WORDS[(r.next() % WORDS.len() as u64) as usize].bytes());
        o.push(if !r.next().is_multiple_of(9) { b' ' } else { b'\n' });
    }
    o.truncate(n);
    o
}

fn mixed(n: usize) -> Vec<u8> {
    let mut r = Rng::new(6);
    let mut o: Vec<u8> = Vec::new();
    while o.len() < n {
        let kind = r.next() % 4;
        if kind == 0 {
            let len = 1 + r.next() % 200;
            o.extend((0..len).map(|_| (r.next() & 255) as u8));
        } else if kind == 1 {
            let byte = (r.next() & 255) as u8;
            let len = 1 + r.next() % 300;
            o.extend(std::iter::repeat_n(byte, len as usize));
        } else if kind == 2 && o.len() > 10 {
            let from = (r.next() % o.len() as u64) as usize;
            let len = 1 + (r.next() % 100) as usize;
            let piece = o[from..(from + len).min(o.len())].to_vec();
            o.extend(piece);
        } else {
            o.extend(text(1 + (r.next() % 150) as usize));
        }
    }
    o.truncate(n);
    o
}

macro_rules! frames {
    ($($name:literal => $data:expr),* $(,)?) => {
        [$(($name, &include_bytes!(concat!("", $name, ".zst"))[..], $data)),*]
    };
}

fn real() -> Vec<(&'static str, &'static [u8], Vec<u8>)> {
    frames![
        "text-l1" => text(20000),
        "text-l3" => text(20000),
        "text-l19" => text(20000),
        "text-l3-nocheck" => text(20000),
        "mixed-l3" => mixed(30000),
        "mixed-l12-nocheck" => mixed(30000),
        "zeros" => vec![0; 100000],
        "tiny" => b"hello".to_vec(),
        "text-small-blocks" => text(30000),
        "mixed-small-blocks" => mixed(30000),
        "runs" => (0..300).flat_map(|i| [(i % 7) as u8; 50]).collect(),
    ]
    .into()
}

#[test]
fn reads_frames_the_zstd_program_made() {
    for (name, frame, data) in real() {
        assert!(decode(frame, data.len()).is_ok_and(|d| d == data), "{name}: {:?}", decode(frame, data.len()).err());
        // Padding after the frame, as a qcow2 cluster has.
        let mut padded = frame.to_vec();
        padded.extend([0xff; 700]);
        assert!(decode(&padded, data.len()).is_ok_and(|d| d == data), "{name} padded");
        if data.len() > 1 {
            assert!(decode(frame, data.len() - 1).is_err(), "{name}: more than there is room for");
        }
    }
}

/// What a frame holds, as far as the decoder is concerned: its blocks, their literals and the modes of their tables.
fn kinds_of(frame: &[u8]) -> std::collections::BTreeSet<String> {
    let mut kinds = std::collections::BTreeSet::new();
    let mut state = State { huffman: None, tables: [None, None, None], repeat: [1, 4, 8] };
    let descriptor = frame[4];
    let mut at = 5 + usize::from(descriptor & 0x20 == 0) + [0, 1, 2, 4][usize::from(descriptor & 3)];
    at += [usize::from(descriptor & 0x20 != 0), 2, 4, 8][usize::from(descriptor >> 6)];
    loop {
        let h = u32::from(frame[at]) | u32::from(frame[at + 1]) << 8 | u32::from(frame[at + 2]) << 16;
        let (last, kind, len) = (h & 1 != 0, h >> 1 & 3, (h >> 3) as usize);
        kinds.insert(format!("block {kind}"));
        if kind == 2 {
            let body = &frame[at + 3..at + 3 + len];
            kinds.insert(format!("literals {} format {}", body[0] & 3, body[0] >> 2 & 3));
            let (_, used) = literals(body, &mut state).unwrap();
            let seq = &body[used..];
            if seq[0] != 0 {
                let at = if seq[0] < 128 { 1 } else { 2 };
                for i in 0..3 {
                    kinds.insert(format!("table {i} mode {}", seq[at] >> (6 - 2 * i) & 3));
                }
            }
        }
        at += 3 + if kind == 1 { 1 } else { len };
        if last {
            return kinds;
        }
    }
}

#[test]
fn the_frames_use_what_they_are_here_to_try() {
    // Not about the decoder: about whether these files cover what it has to read.
    let kinds: std::collections::BTreeSet<String> = real().iter().flat_map(|(_, frame, _)| kinds_of(frame)).collect();
    for want in [
        "block 0",
        "block 2",
        "literals 0 format 0",
        "literals 2 format 0",
        "literals 2 format 1",
        "literals 2 format 2",
        "literals 3 format 0",
    ] {
        assert!(kinds.contains(want), "no frame has {want}; they have {kinds:?}");
    }
    for table in 0..3 {
        // No frame here has literal lengths that are all alike.
        for mode in (0..=3).filter(|&m| table > 0 || m != 1) {
            assert!(kinds.contains(&format!("table {table} mode {mode}")), "no frame has table {table} in mode {mode}");
        }
    }
}

#[test]
fn predefined_tables_are_whole() {
    for (counts, log) in [(&LITERAL_LENGTHS[..], 6), (&MATCH_LENGTHS[..], 6), (&OFFSETS[..], 5)] {
        assert_eq!(counts.iter().map(|&c| i32::from(c).max(1)).sum::<i32>(), 1 << log);
        Fse::build(counts, log).unwrap();
    }
    assert_eq!(MATCH_EXTRA[31], (0, 34));
    assert_eq!(MATCH_EXTRA[52], (16, 65539));
}

#[test]
fn checksums_are_what_xxhash_makes() {
    assert_eq!(xxh64(b""), 0xef46_db37_51d8_e999);
    assert_eq!(xxh64(b"a"), 0xd24e_c4f1_a98c_6e5b);
    assert_eq!(xxh64(b"abc"), 0x44bc_2cf5_ad77_0999);
}

#[test]
fn turns_down_frames_it_must_not_read() {
    let (_, frame, data) = real().remove(0);
    let most = data.len();
    // Nothing of zstd's, and frames that are skipped or cut.
    assert!(decode(b"", most).is_err());
    assert!(decode(b"PK\x03\x04", most).is_err());
    let mut skipped = vec![0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 1, 2, 3];
    skipped.extend(frame);
    assert!(decode(&skipped, most).unwrap() == data);
    assert!(decode(&[0x50, 0x2a, 0x4d, 0x18, 255, 255, 255, 255], most).is_err());
    // The descriptor: reserved bit, a dictionary, a size larger than allowed.
    let with = |at: usize, v: u8| {
        let mut f = frame.to_vec();
        f[at] = v;
        f
    };
    assert_eq!(decode(&with(4, frame[4] | 8), most), Err("reserved bit set"));
    assert!(decode(&with(4, frame[4] | 1), most).is_err());
    // A checksum that does not fit; the last four bytes of the frame.
    let mut sum = frame.to_vec();
    *sum.last_mut().unwrap() ^= 1;
    assert_eq!(decode(&sum, most), Err("checksum does not fit"));
    // Every cut of it, and a damaged byte anywhere: an error or other data, never a panic or too much.
    for cut in 0..frame.len() {
        let _ = decode(&frame[..cut], most);
    }
    let mut rng = Rng::new(3);
    for _ in 0..4000 {
        let mut f = frame.to_vec();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(f.len() as u64) as usize;
            f[at] = rng.next() as u8;
        }
        if let Ok(out) = decode(&f, most) {
            assert!(out.len() <= most);
        }
    }
}

#[test]
fn sizes_and_tables_that_cannot_be_are_refused() {
    // A run of a billion bytes in a block: nothing may be made that large.
    let run = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58, 0x03 | 0x08 << 5, 0x00, 0x00, 0x00];
    let mut big = run.to_vec();
    big[6..9].copy_from_slice(&((127 << 3 | 2) as u32).to_le_bytes()[..3]);
    assert!(decode(&big, 64).is_err());
    // RLE blocks and raw blocks that stay inside what is allowed.
    let frame = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58, 0x1b, 0x00, 0x00, b'x'];
    assert!(decode(&frame, 10).unwrap() == vec![b'x'; 3]);
    assert!(decode(&frame, 2).is_err());
    // Random bytes behind a valid header.
    let mut rng = Rng::new(9);
    for round in 0..3000 {
        let mut f = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58];
        let n = 1 + rng.below(80) as usize;
        f.extend((0..n).map(|_| if round % 2 == 0 { rng.next() as u8 } else { rng.below(40) as u8 }));
        // Make the first block header say compressed, the rest left to chance.
        f[6] = (f[6] & 0xf9) | 4;
        if let Ok(out) = decode(&f, 1 << 16) {
            assert!(out.len() <= 1 << 16);
        }
    }
}

/// Frames changed here and there, and bytes after a frame header that make blocks: the decoder says it cannot, or
/// gives what fits in the room it was given. It never panics, hangs or makes more.
#[test]
fn damaged_frames_are_errors_and_never_panics() {
    let frames = real();
    for seed in crate::fuzz::seeds("zstd", 4000) {
        let mut rng = Rng::new(seed);
        let (_, frame, data) = &frames[seed as usize % frames.len()];
        let most = if rng.below(2) == 0 { data.len() } else { 1 << (8 + rng.below(12)) };
        let mut f = frame.to_vec();
        match rng.below(4) {
            // Damage anywhere in it.
            0 | 1 => rng.damage(&mut f),
            // A frame header, then bytes made to look like blocks of each kind.
            2 => {
                f.truncate(6);
                f[4] = 0x20 | (f[4] & 4) | (rng.below(2) as u8) << 6;
                let header = (rng.below(1 << 12) as u32) << 3 | (rng.below(3) as u32) << 1 | rng.below(2) as u32;
                f.extend_from_slice(&header.to_le_bytes()[..3]);
                let n = rng.below(300) as usize;
                f.extend(rng.bytes(n));
            }
            // Only the compressed part damaged, in the bytes where tables are.
            _ => {
                let at = 10 + rng.below(40.min(f.len() as u64 - 10)) as usize;
                f[at] = rng.next() as u8;
            }
        }
        if let Ok(out) = decode(&f, most) {
            assert!(out.len() <= most);
        }
    }
}

/// Not run by default: every `*.zst` in the directory `NOTVM_ZSTD_CORPUS`, against the file of the same name without
/// it, which is what `zstd` was given. Made to try the decoder on real files, at every level, beyond those above.
#[test]
#[ignore]
fn corpus_from_the_directory_named_in_the_environment() {
    let dir = std::env::var("NOTVM_ZSTD_CORPUS").expect("NOTVM_ZSTD_CORPUS is not set");
    let mut tried = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "zst") {
            let original = std::fs::read(path.with_extension("")).unwrap();
            let packed = std::fs::read(&path).unwrap();
            assert_eq!(decode(&packed, original.len()).as_deref(), Ok(&original[..]), "{}", path.display());
            tried += 1;
        }
    }
    assert!(tried > 0);
    eprintln!("{tried} files");
}
