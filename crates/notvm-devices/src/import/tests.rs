//! Images built by hand here, good and bad. None was made by the programs whose formats these are.
use super::*;
use crate::fuzz::Rng;
use std::path::PathBuf;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("notvm-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[link(name = "compression")]
extern "C" {
    fn compression_encode_buffer(
        dst: *mut u8,
        dst_size: usize,
        src: *const u8,
        src_size: usize,
        scratch: *mut u8,
        algorithm: i32,
    ) -> usize;
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; data.len() * 2 + 1024];
    // SAFETY: both pointers go with their lengths.
    let n = unsafe {
        compression_encode_buffer(
            out.as_mut_ptr(),
            out.len(),
            data.as_ptr(),
            data.len(),
            std::ptr::null_mut(),
            COMPRESSION_ZLIB,
        )
    };
    assert!(n > 0);
    out.truncate(n);
    out
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x9c];
    out.extend(deflate(data));
    out.extend(adler32(data).to_be_bytes());
    out
}

fn put(image: &mut Vec<u8>, at: usize, bytes: &[u8]) {
    if image.len() < at + bytes.len() {
        image.resize(at + bytes.len(), 0);
    }
    image[at..at + bytes.len()].copy_from_slice(bytes);
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 7 + i / 300) % 251) as u8).collect()
}

/// What Python's zlib makes of [`pattern`]: DEFLATE with a 4 KiB window, as qcow2 has it, and a zlib stream, as
/// VMDK has it. Made by another program than the one that unpacks them.
const PY_DEFLATE: &[u8] = &[
    0x63, 0x60, 0xe7, 0x13, 0x95, 0x51, 0xd6, 0x32, 0xb4, 0xb0, 0x77, 0xf3, 0x0d, 0x89, 0x4e, 0xca, 0x2c, 0x28, 0xaf,
    0x6b, 0xed, 0x99, 0x3c, 0x6b, 0xe1, 0x8a, 0xf5, 0xdb, 0xf6, 0x1e, 0x39, 0x7d, 0xe9, 0xe6, 0x83, 0xe7, 0xef, 0xbe,
    0x32, 0x72, 0xf0, 0x8b, 0xc9, 0xaa, 0x68, 0x1b, 0x59, 0x3a, 0xb8, 0xfb, 0x85, 0xc6, 0x24, 0x67, 0x15, 0x56, 0xd4,
    0xb7, 0xf5, 0x4e, 0x99, 0xbd, 0x68, 0xe5, 0x86, 0xed, 0xfb, 0x8e, 0x9e, 0xb9, 0x7c, 0xeb, 0xe1, 0x8b, 0xf7, 0xdf,
    0x98, 0x38, 0x05, 0xc4, 0xe5, 0x54, 0x75, 0x8c, 0xad, 0x1c, 0x3d, 0xfc, 0xc3, 0x62, 0x53, 0xb2, 0x8b, 0x2a, 0x1b,
    0xda, 0xfb, 0xa6, 0xce, 0x59, 0xbc, 0x6a, 0xe3, 0x8e, 0xfd, 0xc7, 0xce, 0x5e, 0xb9, 0xfd, 0xe8, 0xe5, 0x87, 0xef,
    0xcc, 0x5c, 0x82, 0x12, 0xf2, 0x6a, 0xba, 0x26, 0xd6, 0x4e, 0x9e, 0x01, 0xe1, 0x71, 0xa9, 0x39, 0xc5, 0x55, 0x8d,
    0x1d, 0xfd, 0xd3, 0xe6, 0x2e, 0x59, 0xbd, 0x69, 0xe7, 0x81, 0xe3, 0xe7, 0xae, 0xde, 0x79, 0xfc, 0xea, 0xe3, 0x0f,
    0x16, 0x6e, 0x21, 0x49, 0x05, 0x75, 0x3d, 0x53, 0x1b, 0x67, 0xaf, 0xc0, 0x88, 0xf8, 0xb4, 0xdc, 0x92, 0xea, 0xa6,
    0xce, 0x09, 0xd3, 0xe7, 0x2d, 0x5d, 0xb3, 0x79, 0xd7, 0xc1, 0x13, 0xe7, 0xaf, 0xdd, 0x7d, 0xf2, 0xfa, 0xd3, 0x4f,
    0x56, 0x1e, 0x61, 0x29, 0x45, 0x0d, 0x7d, 0x33, 0x5b, 0x17, 0xef, 0xa0, 0xc8, 0x84, 0xf4, 0xbc, 0xd2, 0x9a, 0xe6,
    0xae, 0x89, 0x33, 0xe6, 0x2f, 0x5b, 0xbb, 0x65, 0xf7, 0xa1, 0x93, 0x17, 0xae, 0xdf, 0x7b, 0xfa, 0xe6, 0xf3, 0x2f,
    0x36, 0x5e, 0x11, 0x69, 0x25, 0x4d, 0x03, 0x73, 0x3b, 0x57, 0x9f, 0xe0, 0xa8, 0xc4, 0x8c, 0xfc, 0xb2, 0xda, 0x96,
    0xee, 0x49, 0x33, 0x17, 0x2c, 0x5f, 0xb7, 0x75, 0xcf, 0xe1, 0x53, 0x17, 0x6f, 0xdc, 0x7f, 0xf6, 0xf6, 0x0b, 0x03,
    0xa9, 0x5e, 0x1f, 0xa6, 0xde, 0xa2, 0x49, 0x8c, 0x0e, 0x53, 0x6f, 0xd1, 0x24, 0x46, 0x47, 0xf3, 0x1f, 0xf1, 0x5e,
    0x1f, 0xcd, 0x7f, 0xc4, 0x7b, 0x7d, 0x34, 0xff, 0x11, 0xef, 0xf5, 0xd1, 0xfc, 0x47, 0xbc, 0xd7, 0x47, 0xf3, 0x1f,
    0xf1, 0x5e, 0x1f, 0xcd, 0x7f, 0xc4, 0x7b, 0x7d, 0x34, 0xff, 0x11, 0xef, 0xf5, 0xd1, 0xfc, 0x47, 0xbc, 0xd7, 0x47,
    0xf3, 0x1f, 0xf1, 0x5e, 0x1f, 0xcd, 0x7f, 0xc4, 0x7b, 0x7d, 0x38, 0x78, 0x0b, 0x00,
];
const PY_ZLIB: &[u8] = &[
    0x78, 0x9c, 0x63, 0x60, 0xe7, 0x13, 0x95, 0x51, 0xd6, 0x32, 0xb4, 0xb0, 0x77, 0xf3, 0x0d, 0x89, 0x4e, 0xca, 0x2c,
    0x28, 0xaf, 0x6b, 0xed, 0x99, 0x3c, 0x6b, 0xe1, 0x8a, 0xf5, 0xdb, 0xf6, 0x1e, 0x39, 0x7d, 0xe9, 0xe6, 0x83, 0xe7,
    0xef, 0xbe, 0x32, 0x72, 0xf0, 0x8b, 0xc9, 0xaa, 0x68, 0x1b, 0x59, 0x3a, 0xb8, 0xfb, 0x85, 0xc6, 0x24, 0x67, 0x15,
    0x56, 0xd4, 0xb7, 0xf5, 0x4e, 0x99, 0xbd, 0x68, 0xe5, 0x86, 0xed, 0xfb, 0x8e, 0x9e, 0xb9, 0x7c, 0xeb, 0xe1, 0x8b,
    0xf7, 0xdf, 0x98, 0x38, 0x05, 0xc4, 0xe5, 0x54, 0x75, 0x8c, 0xad, 0x1c, 0x3d, 0xfc, 0xc3, 0x62, 0x53, 0xb2, 0x8b,
    0x2a, 0x1b, 0xda, 0xfb, 0xa6, 0xce, 0x59, 0xbc, 0x6a, 0xe3, 0x8e, 0xfd, 0xc7, 0xce, 0x5e, 0xb9, 0xfd, 0xe8, 0xe5,
    0x87, 0xef, 0xcc, 0x5c, 0x82, 0x12, 0xf2, 0x6a, 0xba, 0x26, 0xd6, 0x4e, 0x9e, 0x01, 0xe1, 0x71, 0xa9, 0x39, 0xc5,
    0x55, 0x8d, 0x1d, 0xfd, 0xd3, 0xe6, 0x2e, 0x59, 0xbd, 0x69, 0xe7, 0x81, 0xe3, 0xe7, 0xae, 0xde, 0x79, 0xfc, 0xea,
    0xe3, 0x0f, 0x16, 0x6e, 0x21, 0x49, 0x05, 0x75, 0x3d, 0x53, 0x1b, 0x67, 0xaf, 0xc0, 0x88, 0xf8, 0xb4, 0xdc, 0x92,
    0xea, 0xa6, 0xce, 0x09, 0xd3, 0xe7, 0x2d, 0x5d, 0xb3, 0x79, 0xd7, 0xc1, 0x13, 0xe7, 0xaf, 0xdd, 0x7d, 0xf2, 0xfa,
    0xd3, 0x4f, 0x56, 0x1e, 0x61, 0x29, 0x45, 0x0d, 0x7d, 0x33, 0x5b, 0x17, 0xef, 0xa0, 0xc8, 0x84, 0xf4, 0xbc, 0xd2,
    0x9a, 0xe6, 0xae, 0x89, 0x33, 0xe6, 0x2f, 0x5b, 0xbb, 0x65, 0xf7, 0xa1, 0x93, 0x17, 0xae, 0xdf, 0x7b, 0xfa, 0xe6,
    0xf3, 0x2f, 0x36, 0x5e, 0x11, 0x69, 0x25, 0x4d, 0x03, 0x73, 0x3b, 0x57, 0x9f, 0xe0, 0xa8, 0xc4, 0x8c, 0xfc, 0xb2,
    0xda, 0x96, 0xee, 0x49, 0x33, 0x17, 0x2c, 0x5f, 0xb7, 0x75, 0xcf, 0xe1, 0x53, 0x17, 0x6f, 0xdc, 0x7f, 0xf6, 0xf6,
    0x0b, 0x03, 0xa9, 0x5e, 0x1f, 0xa6, 0xde, 0xa2, 0x49, 0x8c, 0x0e, 0x53, 0x6f, 0xd1, 0x24, 0x46, 0x87, 0xa9, 0xb7,
    0x68, 0x12, 0xa3, 0xc3, 0xd4, 0x5b, 0x34, 0x89, 0xd1, 0x61, 0xea, 0x2d, 0x9a, 0xc4, 0xe8, 0x30, 0xf5, 0x16, 0x4d,
    0x62, 0x74, 0x98, 0x7a, 0x8b, 0x26, 0x31, 0x3a, 0x4c, 0xbd, 0x45, 0x93, 0x18, 0x1d, 0xa6, 0xde, 0xa2, 0x49, 0x8c,
    0x0e, 0x53, 0x6f, 0xd1, 0x24, 0x46, 0x87, 0xa9, 0xb7, 0x68, 0x12, 0xa3, 0xc3, 0xd4, 0x5b, 0x34, 0x89, 0xd1, 0xe1,
    0xe0, 0x2d, 0x00, 0xcf, 0x65, 0xce, 0x20,
];

const Q: usize = 4096;
const Q_SIZE: usize = 16 * Q;

/// A qcow2 image of 16 clusters of 4 KiB: cluster 0 is plain, 1 reads as zeros, 2 is compressed, 5 is plain, and the
/// rest were never written. Header, first table, second table and data are in clusters 0, 1, 2 and 3 on.
fn qcow(version: u32) -> (Vec<u8>, Vec<u8>) {
    let mut q = vec![0; 3 * Q];
    put(&mut q, 0, b"QFI\xfb");
    put(&mut q, 4, &version.to_be_bytes());
    put(&mut q, 20, &12u32.to_be_bytes());
    put(&mut q, 24, &(Q_SIZE as u64).to_be_bytes());
    put(&mut q, 36, &1u32.to_be_bytes());
    put(&mut q, 40, &(Q as u64).to_be_bytes());
    if version == 3 {
        put(&mut q, 96, &4u32.to_be_bytes());
        put(&mut q, 100, &104u32.to_be_bytes());
    }
    put(&mut q, Q, &((2 * Q as u64) | (1 << 63)).to_be_bytes());
    let entry = |q: &mut Vec<u8>, n: usize, e: u64| put(q, 2 * Q + n * 8, &e.to_be_bytes());
    let mut disk = vec![0; Q_SIZE];
    for (cluster, host, byte) in [(0, 3, 0xa1u8), (5, 4, 0xa5)] {
        entry(&mut q, cluster, (host * Q) as u64 | 1 << 63);
        put(&mut q, host * Q, &[byte; Q]);
        disk[cluster * Q..][..Q].fill(byte);
    }
    if version == 3 {
        entry(&mut q, 1, 1);
    }
    // Compressed, at an odd offset, with what follows it in the last sector being something else's.
    let data = pattern(Q);
    let packed = deflate(&data);
    let at = 5 * Q + 100;
    put(&mut q, at, &packed);
    put(&mut q, at + packed.len(), &[0xff; 700]);
    let sectors = (at % 512 + packed.len()).div_ceil(512) as u64;
    entry(&mut q, 2, 1 << 62 | (sectors - 1) << (62 - 4) | at as u64);
    disk[2 * Q..][..Q].copy_from_slice(&data);
    (q, disk)
}

fn read_all(path: &Path) -> io::Result<Vec<u8>> {
    let image = Foreign::open(path)?;
    let mut buf = vec![0xee; image.size() as usize];
    // In uneven pieces, across the borders of blocks and parts.
    let mut at = 0;
    for piece in buf.chunks_mut(5000) {
        let len = piece.len() as u64;
        image.read(piece, at)?;
        at += len;
    }
    Ok(buf)
}

/// What the copy to a raw disk and to a `.ndisk` hold.
fn copies(dir: &Dir, path: &Path) -> Vec<u8> {
    let source = Foreign::open(path).unwrap();
    let raw = dir.0.join("copy.img");
    let cow = dir.0.join("copy.ndisk");
    let _ = (std::fs::remove_file(&raw), std::fs::remove_file(&cow));
    source.copy_to(&raw, 0).unwrap();
    source.copy_to(&cow, 1 << 20).unwrap();
    let out = std::fs::read(&raw).unwrap();
    let image = Image::open(File::open(&cow).unwrap(), &cow).unwrap();
    assert!(image.size().unwrap() >= 1 << 20);
    let mut back = vec![0; out.len()];
    image.read(&mut back, 0).unwrap();
    assert!(back == out, "the two copies differ");
    out
}

fn refused(path: &Path, why: &str) {
    let said = match read_all(path) {
        Ok(_) => panic!("{} was read", path.display()),
        Err(e) => e.to_string(),
    };
    assert!(said.contains(why), "{said:?} does not say {why:?}");
}

#[test]
fn unpacks_what_another_program_packed() {
    assert_eq!(inflate(PY_DEFLATE, 4096).unwrap(), pattern(4096));
    assert_eq!(unzlib(PY_ZLIB, 4096).unwrap(), pattern(4096));
    assert!(inflate(PY_DEFLATE, 4095).is_err(), "more than there is room for");
    assert!(inflate(&[0xff; 100], 4096).is_err());
    assert!(inflate(&PY_DEFLATE[..PY_DEFLATE.len() / 2], 4096).map_or(true, |d| d.len() < 4096));
    let mut damaged = PY_ZLIB.to_vec();
    *damaged.last_mut().unwrap() ^= 1;
    assert!(unzlib(&damaged, 4096).is_err(), "the checksum does not fit");
    assert!(unzlib(&[0x78], 4096).is_err());
}

#[test]
fn reads_qcow2_of_both_versions() {
    let dir = Dir::new("qcow");
    for version in [2, 3] {
        let (q, disk) = qcow(version);
        let path = dir.file("a.qcow2", &q);
        assert_eq!(read_all(&path).unwrap(), disk);
        assert_eq!(copies(&dir, &path), disk);
        // What it is, not what it is called: cloud images are often .img.
        let renamed = dir.file("cloud.img", &q);
        assert_eq!(Foreign::open(&renamed).unwrap().format(), Format::Qcow2);
        assert_eq!(looks_like(&renamed), Some(Format::Qcow2));
    }
    // A cluster put on a compressed one's data by Python is read the same way.
    let (mut q, mut disk) = qcow(3);
    put(&mut q, 7 * Q, PY_DEFLATE);
    let sectors = PY_DEFLATE.len().div_ceil(512) as u64;
    put(&mut q, 2 * Q + 15 * 8, &((1 << 62) | (sectors - 1) << 58 | (7 * Q as u64)).to_be_bytes());
    disk[15 * Q..].copy_from_slice(&pattern(Q));
    assert_eq!(read_all(&dir.file("p.qcow2", &q)).unwrap(), disk);
}

#[test]
fn turns_down_qcow2_it_cannot_or_must_not_read() {
    let dir = Dir::new("qcow-bad");
    let check = |at: usize, bytes: &[u8], why: &str| {
        let (mut q, _) = qcow(3);
        put(&mut q, at, bytes);
        refused(&dir.file("a.qcow2", &q), why);
    };
    check(4, &1u32.to_be_bytes(), "version 1");
    check(32, &1u32.to_be_bytes(), "encrypted");
    check(32, &2u32.to_be_bytes(), "encrypted");
    check(8, &200u64.to_be_bytes(), "backing file");
    for (bit, why) in [(1, "damaged"), (2, "another file"), (3, "zstd"), (4, "subclusters"), (9, "feature")] {
        check(72, &(1u64 << bit).to_be_bytes(), why);
    }
    for bits in [0u32, 8, 22, 63, u32::MAX] {
        check(20, &bits.to_be_bytes(), "cluster size");
    }
    for size in [0, 100, MAX_SIZE + 512, u64::MAX] {
        check(24, &size.to_be_bytes(), "size");
    }
    check(36, &0u32.to_be_bytes(), "first table");
    check(40, &(u64::MAX - 4095).to_be_bytes(), "first table");
    check(40, &0u64.to_be_bytes(), "first table");
    check(Q, &(1u64 << 40).to_be_bytes(), "first table");
    check(Q, &(2 * Q as u64 + 512).to_be_bytes(), "first table");
    check(2 * Q, &(1u64 << 40).to_be_bytes(), "past its own end");
    check(2 * Q, &(3 * Q as u64 + 512).to_be_bytes(), "table is damaged");
    check(2 * Q + 16, &(1u64 << 62 | 1 << 40).to_be_bytes(), "past its own end");
    check(2 * Q + 16, &((1u64 << 62) | (3 * Q as u64)).to_be_bytes(), "compressed");
    // Cut short: in the header, and before the tables.
    let (q, _) = qcow(3);
    refused(&dir.file("a.qcow2", &q[..50]), "cut short");
    refused(&dir.file("a.qcow2", &q[..Q]), "first table");
    // Nothing of ours, under a name that says it is.
    refused(&dir.file("a.qcow2", b"hello"), "not a qcow2");
}

/// Grains of 4 KiB, 512 to a table.
const G: usize = 4096;
const SECTORS: usize = 16 * G / 512;

fn header(capacity: u64, flags: u32, descriptor: (u64, u64), gd: u64, algorithm: u16) -> Vec<u8> {
    let mut h = vec![0; 512];
    put(&mut h, 0, b"KDMV");
    put(&mut h, 4, &1u32.to_le_bytes());
    put(&mut h, 8, &flags.to_le_bytes());
    put(&mut h, 12, &capacity.to_le_bytes());
    put(&mut h, 20, &8u64.to_le_bytes());
    put(&mut h, 28, &descriptor.0.to_le_bytes());
    put(&mut h, 36, &descriptor.1.to_le_bytes());
    put(&mut h, 44, &512u32.to_le_bytes());
    put(&mut h, 56, &gd.to_le_bytes());
    put(&mut h, 73, b"\n \r\n");
    put(&mut h, 77, &algorithm.to_le_bytes());
    h
}

const EMBEDDED: &str = "# Disk DescriptorFile\nversion=1\nCID=12345678\nparentCID=ffffffff\n\
                        createType=\"monolithicSparse\"\n\nRW 128 SPARSE \"old name.vmdk\"\n";

/// A sparse extent of 16 grains: 0 and 5 written, 1 zeroed, the rest absent. The descriptor is in sectors 1 and 2,
/// the grain directory in 3, the table in 4 to 7, the grains from 8.
fn monolithic(text: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    let descriptor = text.map_or((0, 0), |_| (1, 2));
    let mut v = header(SECTORS as u64, 0b101, descriptor, 3, 0);
    put(&mut v, 512, text.unwrap_or("").as_bytes());
    put(&mut v, 3 * 512, &4u32.to_le_bytes());
    let mut disk = vec![0; 16 * G];
    for (grain, sector, byte) in [(0, 8, 0xb1u8), (5, 16, 0xb5)] {
        put(&mut v, 4 * 512 + grain * 4, &(sector as u32).to_le_bytes());
        put(&mut v, sector * 512, &[byte; G]);
        disk[grain * G..][..G].fill(byte);
    }
    put(&mut v, 4 * 512 + 4, &1u32.to_le_bytes());
    (v, disk)
}

/// A stream-optimized image as an export has it: compressed grains, then the table and directory, then a footer that
/// says where they are.
fn stream(packed: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let flags = 1 << 16 | 1 << 17 | 1;
    let mut v = header(SECTORS as u64, flags, (1, 2), u64::MAX, 1);
    put(&mut v, 512, EMBEDDED.replace("monolithicSparse", "streamOptimized").as_bytes());
    v.resize(3 * 512, 0);
    let mut table = vec![0u8; 2048];
    for (grain, data) in packed {
        let sector = v.len() / 512;
        put(&mut table, *grain as usize * 4, &(sector as u32).to_le_bytes());
        v.extend((grain * 8).to_le_bytes());
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v.resize(v.len().next_multiple_of(512), 0);
    }
    let table_at = v.len() / 512;
    v.extend(table);
    let directory_at = v.len() / 512;
    v.extend((table_at as u32).to_le_bytes());
    v.resize((directory_at + 1) * 512, 0);
    let mut marker = vec![0; 512];
    put(&mut marker, 0, &1u64.to_le_bytes());
    put(&mut marker, 12, &3u32.to_le_bytes());
    v.extend(marker);
    v.extend(header(SECTORS as u64, flags, (1, 2), directory_at as u64, 1));
    v.extend(vec![0; 512]);
    v
}

#[test]
fn reads_sparse_and_stream_optimized_vmdk() {
    let dir = Dir::new("vmdk");
    let (v, disk) = monolithic(Some(EMBEDDED));
    let path = dir.file("a.vmdk", &v);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    assert_eq!(Foreign::open(&path).unwrap().format(), Format::Vmdk);

    let v = stream(&[(0, PY_ZLIB.to_vec()), (9, zlib(&[0xc9; G]))]);
    let mut disk = vec![0; 16 * G];
    disk[..G].copy_from_slice(&pattern(G));
    disk[9 * G..][..G].fill(0xc9);
    let path = dir.file("s.vmdk", &v);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    // Cut short, the footer is gone.
    refused(&dir.file("s.vmdk", &v[..v.len() - 512]), "footer");
    refused(&dir.file("s.vmdk", &v[..600]), "footer");
}

#[test]
fn turns_down_damaged_sparse_vmdk() {
    let dir = Dir::new("vmdk-bad");
    let check = |at: usize, bytes: &[u8], why: &str| {
        let (mut v, _) = monolithic(Some(EMBEDDED));
        put(&mut v, at, bytes);
        refused(&dir.file("a.vmdk", &v), why);
    };
    check(4, &9u32.to_le_bytes(), "version 9");
    for capacity in [0, MAX_SIZE / 512 + 1, u64::MAX] {
        check(12, &capacity.to_le_bytes(), "size");
    }
    for grain in [0u64, 3, 8192, u64::MAX] {
        check(20, &grain.to_le_bytes(), "layout");
    }
    for entries in [0u32, 513, u32::MAX] {
        check(44, &entries.to_le_bytes(), "layout");
    }
    check(28, &u64::MAX.to_le_bytes(), "descriptor");
    check(36, &u64::MAX.to_le_bytes(), "descriptor");
    check(56, &0u64.to_le_bytes(), "grain directory");
    check(56, &(u64::MAX - 1).to_le_bytes(), "grain directory");
    check(73, b"\r\n", "line endings");
    check(77, &1u16.to_le_bytes(), "compressed in a way");
    check(3 * 512, &u32::MAX.to_le_bytes(), "grain directory");
    check(4 * 512, &u32::MAX.to_le_bytes(), "past its own end");

    let parented = EMBEDDED.replace("parentCID=ffffffff", "parentCID=0000beef");
    refused(&dir.file("a.vmdk", &monolithic(Some(&parented)).0), "snapshot");
    let hinted = EMBEDDED.to_string() + "parentFileNameHint=\"/etc/passwd\"\n";
    refused(&dir.file("a.vmdk", &monolithic(Some(&hinted)).0), "snapshot");
    let locked = EMBEDDED.to_string() + "encryption.keySafe = \"vmware:key\"\n";
    refused(&dir.file("a.vmdk", &monolithic(Some(&locked)).0), "encrypted");
    // A part of a split disk, chosen by itself, is only a part.
    refused(&dir.file("a-s001.vmdk", &monolithic(None).0), "one part");

    // Compressed grains that lie about which they are, or hold too little or too much.
    let mut v = stream(&[(0, zlib(&[1; G]))]);
    v[3 * 512] = 9;
    refused(&dir.file("s.vmdk", &v), "compressed block");
    refused(&dir.file("s.vmdk", &stream(&[(0, zlib(&[1; 100]))])), "too short");
    refused(&dir.file("s.vmdk", &stream(&[(0, zlib(&[1; G + 1]))])), "unpack");
    let mut v = stream(&[(0, zlib(&[1; G]))]);
    v[3 * 512 + 8..3 * 512 + 12].copy_from_slice(&u32::MAX.to_le_bytes());
    refused(&dir.file("s.vmdk", &v), "compressed block");
}

fn split_descriptor(lines: &str) -> String {
    format!("# Disk DescriptorFile\nversion=1\nparentCID=ffffffff\ncreateType=\"x\"\n# Extent description\n{lines}\n")
}

#[test]
fn reads_disks_listed_by_a_descriptor() {
    let dir = Dir::new("split");
    let (part, sparse_disk) = monolithic(None);
    dir.file("d s001.vmdk", &part);
    let flat = pattern(8 * 512);
    dir.file("d-flat.vmdk", &flat);
    let text = split_descriptor(
        "RW 128 SPARSE \"d s001.vmdk\"\nRW 4 FLAT \"d-flat.vmdk\" 2\nRW 8 ZERO\nRDONLY 8 VMFS \"d-flat.vmdk\"",
    );
    let path = dir.file("d.vmdk", text.as_bytes());
    let mut disk = sparse_disk;
    disk.extend(&flat[1024..3072]);
    disk.extend(vec![0; 8 * 512]);
    disk.extend(&flat);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
}

#[test]
fn a_descriptor_reads_only_parts_beside_it() {
    let dir = Dir::new("escape");
    std::fs::create_dir(dir.0.join("in")).unwrap();
    std::fs::create_dir(dir.0.join("in/sub")).unwrap();
    let secret = dir.file("secret.vmdk", &[7; 4096]);
    dir.file("in/sub/deep.vmdk", &[7; 4096]);
    dir.file("in/plain.img", &[7; 4096]);
    std::os::unix::fs::symlink(&secret, dir.0.join("in/link.vmdk")).unwrap();
    let check = |line: &str, why: &str| {
        let path = dir.file("in/d.vmdk", split_descriptor(line).as_bytes());
        refused(&path, why);
    };
    let whole = secret.to_str().unwrap();
    for name in ["../secret.vmdk", whole, "sub/deep.vmdk", "./plain.img", "..", "", "/etc/passwd", "plain.img"] {
        check(&format!("RW 8 FLAT \"{name}\""), "beside it");
        check(&format!("RW 8 SPARSE \"{name}\""), "beside it");
    }
    check("RW 8 FLAT \"link.vmdk\"", "link");
    check("RW 8 FLAT \"missing.vmdk\"", "missing.vmdk");
    check("RW 8 FLAT \"sub\"", "beside it");

    dir.file("in/short.vmdk", &[7; 1024]);
    check("RW 8 FLAT \"short.vmdk\"", "shorter");
    check("RW 2 FLAT \"short.vmdk\" 18446744073709551615", "shorter");
    check("RW 18446744073709551615 ZERO", "size");
    check("RW 4294967295 ZERO\nRW 4294967295 ZERO", "size");
    check("RW 0 ZERO", "size");
    check("RW many ZERO", "cannot read");
    check("RW 8", "cannot read");
    check("RW 8 FLAT short.vmdk", "cannot read");
    check("RW 8 VMFSSPARSE \"short.vmdk\"", "kind");
    check("NOACCESS 8 ZERO", "does not read");
    check("", "no parts");
    check(&"RW 1 ZERO\n".repeat(MAX_EXTENTS + 1), "does not read");
    let mut part = monolithic(None).0;
    dir.file("in/part.vmdk", &part);
    check("RW 64 SPARSE \"part.vmdk\"", "not the size");
    part[8 + 2] = 3;
    part[77] = 1;
    dir.file("in/part.vmdk", &part);
    check("RW 128 SPARSE \"part.vmdk\"", "does not read");
    refused(&dir.file("in/big.vmdk", &split_descriptor(&"#".repeat(2 << 20)).into_bytes()), "too large");
    // The same words in a file not named for a descriptor are only a raw disk's contents.
    let text = split_descriptor("RW 8 FLAT \"short.vmdk\"");
    let raw = dir.file("in/guest.img", text.as_bytes());
    assert_eq!(read_all(&raw).unwrap(), text.as_bytes());
}

#[test]
fn takes_raw_disks_and_nothing_else() {
    let dir = Dir::new("raw");
    let raw = dir.file("a.raw", &pattern(8192));
    assert_eq!(copies(&dir, &raw), pattern(8192));
    refused(&dir.file("a.zip", b"PK\x03\x04 and so on"), "not a qcow2, VMDK or raw");
    refused(&dir.file("a.img", b""), "size of a disk");
    refused(&dir.file("a.vhd", b"conectix"), "VHD");
    refused(&dir.file("a.vmdk", b"COWD\0\0\0\0"), "ESXi");
    refused(&dir.file("a.ndisk", b"NOTVMDSK"), "already");
    refused(&dir.0, "not a file");
    let source = Foreign::open(&raw).unwrap();
    assert!(source.copy_to(&dir.0.join("b.qcow2"), 0).is_err());
    assert!(source.copy_to(&raw, 0).is_err(), "nothing is written over");
}

#[test]
fn a_copy_stops_before_the_volume_is_full() {
    let dir = Dir::new("room");
    let raw = dir.file("a.raw", &pattern(8192));
    let to = dir.0.join("b.img");
    let e = image::write_new(&Foreign::open(&raw).unwrap(), &to, 0, u64::MAX / 2, None).unwrap_err();
    assert!(e.to_string().contains("not enough room"), "{e}");
    assert!(!to.exists() && !dir.0.join(".part-b.img").exists());
}

#[test]
fn damage_is_an_error_and_never_a_panic() {
    let dir = Dir::new("damage");
    let (part, _) = monolithic(None);
    dir.file("p.vmdk", &part);
    let images = [
        ("a.qcow2", qcow(2).0),
        ("a.qcow2", qcow(3).0),
        ("a.vmdk", monolithic(Some(EMBEDDED)).0),
        ("s.vmdk", stream(&[(0, zlib(&[1; G])), (3, zlib(&pattern(G)))])),
        ("d.vmdk", split_descriptor("RW 128 SPARSE \"p.vmdk\"\nRW 8 ZERO").into_bytes()),
    ];
    let mut rng = Rng::new(11);
    for round in 0..3000 {
        let (name, good) = &images[round % images.len()];
        let mut bytes = good.clone();
        for _ in 0..1 + rng.below(6) {
            // Mostly the headers and tables, at the front; for the stream, also at the end.
            let near = 3 * Q as u64 + 64;
            let at = match rng.below(4) {
                0 => rng.below(bytes.len() as u64),
                1 => (bytes.len() as u64).saturating_sub(1 + rng.below(2048)),
                2 => rng.below(128.min(bytes.len() as u64)),
                _ => rng.below(near.min(bytes.len() as u64)),
            } as usize;
            let value = rng.value().to_le_bytes();
            let n = (1 << rng.below(4)).min(bytes.len() - at);
            bytes[at..at + n].copy_from_slice(&value[..n]);
        }
        if rng.below(10) == 0 {
            bytes.truncate(rng.below(bytes.len() as u64) as usize);
        }
        let path = dir.file(name, &bytes);
        let Ok(image) = Foreign::open(&path) else { continue };
        let mut buf = vec![0; 9000];
        let mut at = 0;
        for _ in 0..32 {
            let Ok(Some(data)) = image.next_data(at) else { break };
            assert!(data >= at && data < image.size(), "{data} of {}", image.size());
            let n = (image.size() - data).min(buf.len() as u64);
            let _ = image.read(&mut buf[..n as usize], data);
            at = data + n;
        }
        let end = image.size().saturating_sub(512);
        let _ = image.read(&mut buf[..512.min(image.size() as usize)], end);
    }
}
