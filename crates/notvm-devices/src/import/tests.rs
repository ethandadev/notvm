//! Images good and bad. Most are built by hand here, from the published formats. Those in `made/` (VDI, VHD and VMDK)
//! were made by VirtualBox; no qcow2, VHDX or COWD here was made by the programs whose formats these are.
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

use super::zstd::tests::text;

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
    check(8, &200u64.to_be_bytes(), "backing file name is damaged");
    for (bit, why) in [(1, "damaged"), (2, "does not say which"), (3, "compression type"), (9, "feature")] {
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
    check("RW 8 SESPARSE \"short.vmdk\"", "kind");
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
    refused(&dir.file("a.zip", b"PK\x03\x04 and so on"), "not a qcow2, VMDK, VDI, VHD, VHDX or raw");
    refused(&dir.file("a.img", b""), "size of a disk");
    refused(&dir.file("a.vhd", b"conectix"), "cut short");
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

/// A qcow2 image of 4 clusters of 16 KiB with extended entries, built by hand: of cluster 0, subclusters 0 and 2 are
/// written and 1 reads as zeros; cluster 1 reads as zeros whole; the rest was never written.
fn subclusters(backing: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    const C: usize = 16 << 10;
    let mut q = vec![0; 3 * C];
    put(&mut q, 0, b"QFI\xfb");
    put(&mut q, 4, &3u32.to_be_bytes());
    put(&mut q, 20, &14u32.to_be_bytes());
    put(&mut q, 24, &(4 * C as u64).to_be_bytes());
    put(&mut q, 36, &1u32.to_be_bytes());
    put(&mut q, 40, &(C as u64).to_be_bytes());
    put(&mut q, 72, &(1u64 << 4).to_be_bytes());
    put(&mut q, 96, &4u32.to_be_bytes());
    put(&mut q, 100, &104u32.to_be_bytes());
    if let Some(name) = backing {
        put(&mut q, 8, &512u64.to_be_bytes());
        put(&mut q, 16, &(name.len() as u32).to_be_bytes());
        put(&mut q, 512, name.as_bytes());
    }
    put(&mut q, C, &((2 * C as u64) | 1 << 63).to_be_bytes());
    put(&mut q, 2 * C, &((3 * C as u64) | 1 << 63).to_be_bytes());
    put(&mut q, 2 * C + 8, &(0b101u64 | 0b010 << 32).to_be_bytes());
    put(&mut q, 2 * C + 24, &(0xffff_ffffu64 << 32).to_be_bytes());
    let data = pattern(C);
    put(&mut q, 3 * C, &data);
    let mut disk = vec![if backing.is_some() { 0x33 } else { 0 }; 4 * C];
    disk[..512].copy_from_slice(&data[..512]);
    disk[512..1024].fill(0);
    disk[1024..1536].copy_from_slice(&data[1024..1536]);
    disk[C..2 * C].fill(0);
    (q, disk)
}

#[test]
fn reads_qcow2_subclusters() {
    let dir = Dir::new("sub");
    let (q, disk) = subclusters(None);
    let path = dir.file("a.qcow2", &q);
    assert!(read_all(&path).unwrap() == disk);
    assert!(copies(&dir, &path) == disk);
    dir.file("base.raw", &[0x33; 64 << 10]);
    let (mut q, disk) = subclusters(Some("base.raw"));
    // The format of the base, as qemu says it, so that it is read as a raw one.
    put(&mut q, 104, &BACKING_FORMAT.to_be_bytes());
    put(&mut q, 108, &3u32.to_be_bytes());
    put(&mut q, 112, b"raw");
    assert!(read_all(&dir.file("o.qcow2", &q)).unwrap() == disk);
    // A subcluster cannot both be there and read as zeros.
    put(&mut q, 2 * (16 << 10) + 8, &(1u64 | 1 << 32).to_be_bytes());
    refused(&dir.file("b.qcow2", &q), "damaged");
}

/// A qcow2 image, built by hand, whose clusters are in `name`: its first and third of four, the first at byte 0.
fn data_apart(name: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut q = vec![0; 3 * Q];
    put(&mut q, 0, b"QFI\xfb");
    put(&mut q, 4, &3u32.to_be_bytes());
    put(&mut q, 20, &12u32.to_be_bytes());
    put(&mut q, 24, &(4 * Q as u64).to_be_bytes());
    put(&mut q, 36, &1u32.to_be_bytes());
    put(&mut q, 40, &(Q as u64).to_be_bytes());
    put(&mut q, 72, &(1u64 << 2).to_be_bytes());
    put(&mut q, 96, &4u32.to_be_bytes());
    put(&mut q, 100, &104u32.to_be_bytes());
    put(&mut q, 104, &DATA_FILE.to_be_bytes());
    put(&mut q, 108, &(name.len() as u32).to_be_bytes());
    put(&mut q, 112, name.as_bytes());
    put(&mut q, Q, &((2 * Q as u64) | 1 << 63).to_be_bytes());
    put(&mut q, 2 * Q, &(1u64 << 63).to_be_bytes());
    put(&mut q, 2 * Q + 16, &((2 * Q as u64) | 1 << 63).to_be_bytes());
    let mut data = vec![0; 3 * Q];
    data[..Q].fill(0x11);
    data[2 * Q..].fill(0x22);
    let mut disk = data.clone();
    disk.resize(4 * Q, 0);
    (q, data, disk)
}

#[test]
fn reads_qcow2_with_its_data_in_another_file() {
    let dir = Dir::new("apart");
    let (q, data, disk) = data_apart("d.data");
    let path = dir.file("a.qcow2", &q);
    assert!(Foreign::open(&path).is_err(), "the other file is not there");
    dir.file("d.data", &data);
    assert!(read_all(&path).unwrap() == disk);
    assert!(copies(&dir, &path) == disk);
    for name in ["../d.data", "/etc/hosts", "json:{}"] {
        refused(&dir.file("b.qcow2", &data_apart(name).0), "does not read because");
    }
    std::os::unix::fs::symlink("/etc/hosts", dir.0.join("link")).unwrap();
    refused(&dir.file("c.qcow2", &data_apart("link").0), "link");
    refused(&dir.file("s.qcow2", &data_apart("s.qcow2").0), "comes back");
}

/// Nothing written yet: the other file is empty and every cluster is the backing file's, whose name is in the image.
#[test]
fn reads_qcow2_with_an_empty_data_file_over_a_base() {
    let dir = Dir::new("apart-over");
    let (base, under) = qcow(3);
    dir.file("base.qcow2", &base);
    let (mut q, _, _) = data_apart("d.data");
    q[2 * Q..3 * Q].fill(0);
    let name = b"base.qcow2";
    put(&mut q, 8, &2048u64.to_be_bytes());
    put(&mut q, 16, &(name.len() as u32).to_be_bytes());
    put(&mut q, 2048, name);
    dir.file("d.data", &[]);
    let mut disk = under;
    disk.resize(4 * Q, 0);
    assert!(read_all(&dir.file("a.qcow2", &q)).unwrap() == disk);
}

/// A `COWD` file of 16 sectors, built byte by byte from VMware's layout: a header of four sectors, the grain directory
/// in sector 4, its table from sector 5, and sectors 3 and 9 of the disk written after it.
fn cowd_image() -> Vec<u8> {
    let mut c = vec![0; 39 * 512];
    put(&mut c, 0, b"COWD");
    for (at, value) in [(4, 1u32), (8, 3), (12, 16), (16, 1), (20, 4), (24, 1), (28, 39)] {
        put(&mut c, at, &value.to_le_bytes());
    }
    put(&mut c, 4 * 512, &5u32.to_le_bytes());
    for (n, (grain, byte)) in [(3, 0xc3u8), (9, 0xc9)].into_iter().enumerate() {
        put(&mut c, 5 * 512 + grain * 4, &(37 + n as u32).to_le_bytes());
        put(&mut c, (37 + n) * 512, &[byte; 512]);
    }
    c
}

/// The descriptors and the flat disk that a [`cowd_image`] is a snapshot of, as ESXi lays them out.
fn esxi(dir: &Dir) -> (PathBuf, Vec<u8>) {
    let base = pattern(16 * 512);
    dir.file("m-flat.vmdk", &base);
    dir.file(
        "m.vmdk",
        vmdk_text("aaaa1111", None).replace("RW 128 SPARSE \"x.vmdk\"", "RW 16 VMFS \"m-flat.vmdk\"").as_bytes(),
    );
    dir.file("m-000001-delta.vmdk", &cowd_image());
    let top = vmdk_text("bbbb2222", Some(("m.vmdk", "aaaa1111")))
        .replace("RW 128 SPARSE \"x.vmdk\"", "RW 16 VMFSSPARSE \"m-000001-delta.vmdk\"");
    let mut disk = base;
    disk[3 * 512..4 * 512].fill(0xc3);
    disk[9 * 512..10 * 512].fill(0xc9);
    (dir.file("m-000001.vmdk", top.as_bytes()), disk)
}

#[test]
fn reads_an_esxi_snapshot_over_its_disk() {
    let dir = Dir::new("cowd");
    let (top, disk) = esxi(&dir);
    assert!(read_all(&top).unwrap() == disk);
    assert!(copies(&dir, &top) == disk);
    refused(&dir.0.join("m-000001-delta.vmdk"), "Choose the .vmdk file that names it");
    let mut other = cowd_image();
    put(&mut other, 12, &32u32.to_le_bytes());
    dir.file("m-000001-delta.vmdk", &other);
    refused(&top, "not the size");
}

/// The disk that VirtualBox 7.1.10's `vbox-img convert` made the images in `made/` from: 5 MiB, zeros but for these.
fn made_disk() -> Vec<u8> {
    let mut disk = vec![0; 5 << 20];
    for (at, len) in [(0, 4096), ((1 << 20) + 512, 1536), ((5 << 20) - 512, 512)] {
        for (i, byte) in disk.iter_mut().enumerate().skip(at).take(len) {
            *byte = ((i * 7 + i / 300) % 251) as u8;
        }
    }
    disk
}

/// One of the images in `made/`, which are kept packed with DEFLATE.
fn made(packed: &[u8]) -> Vec<u8> {
    inflate(packed, 8 << 20).unwrap()
}

const MADE: &[(&str, &[u8])] = &[
    ("dyn.vdi", include_bytes!("made/dyn.vdi.deflate")),
    ("fixed.vdi", include_bytes!("made/fixed.vdi.deflate")),
    ("dyn.vhd", include_bytes!("made/dyn.vhd.deflate")),
    ("fixed.vhd", include_bytes!("made/fixed.vhd.deflate")),
    ("sparse.vmdk", include_bytes!("made/sparse.vmdk.deflate")),
    ("stream.vmdk", include_bytes!("made/stream.vmdk.deflate")),
];

#[test]
fn reads_images_that_virtualbox_made() {
    let dir = Dir::new("made");
    let disk = made_disk();
    for (name, packed) in MADE {
        let path = dir.file(name, &made(packed));
        assert!(read_all(&path).unwrap() == disk, "{name}");
        assert!(copies(&dir, &path) == disk, "{name}");
    }
}

#[test]
fn turns_down_vdi_it_cannot_read() {
    let dir = Dir::new("vdi-bad");
    let good = made(MADE[0].1);
    let check = |at: usize, value: u32, why: &str| {
        let mut bytes = good.clone();
        put(&mut bytes, at, &value.to_le_bytes());
        refused(&dir.file("a.vdi", &bytes), why);
    };
    check(68, 0x0002_0000, "version");
    check(76, 4, "since a snapshot");
    check(368 + 4, 0x4000_0000, "size");
    check(376, 3000, "layout");
    check(384, 1, "block map");
    refused(&dir.file("a.vdi", &good[..good.len() - 1]), "cut short");
}

/// Put the checksum of a VHD's footer or header right again.
fn seal(bytes: &mut [u8], at: usize, len: usize, field: usize) {
    let sum = vhd::checksum(&bytes[at..at + len], field);
    bytes[at + field..at + field + 4].copy_from_slice(&sum.to_be_bytes());
}

/// A differencing VHD over `parent.vhd` in blocks of 4 KiB, built byte by byte from Microsoft's format: of the first
/// block, sectors 1 and 2 are its own; the others, and every other block, are the parent's.
fn vhd_child(size: u64, parent_id: &[u8], name: &str) -> Vec<u8> {
    let mut v = vec![0; 8 << 10];
    let mut footer = [0; 512];
    footer[..8].copy_from_slice(b"conectix");
    footer[16..24].copy_from_slice(&512u64.to_be_bytes());
    footer[48..56].copy_from_slice(&size.to_be_bytes());
    footer[60..64].copy_from_slice(&4u32.to_be_bytes());
    footer[68..84].fill(0x77);
    seal(&mut footer, 0, 512, 64);
    put(&mut v, 0, &footer);
    put(&mut v, 512, b"cxsparse");
    put(&mut v, 512 + 16, &1536u64.to_be_bytes());
    put(&mut v, 512 + 28, &(size.div_ceil(4096) as u32).to_be_bytes());
    put(&mut v, 512 + 32, &4096u32.to_be_bytes());
    put(&mut v, 512 + 40, parent_id);
    let wide: Vec<u8> = format!(".\\{name}").encode_utf16().flat_map(u16::to_le_bytes).collect();
    put(&mut v, 512 + 576, b"W2ru");
    put(&mut v, 512 + 576 + 8, &(wide.len() as u32).to_be_bytes());
    put(&mut v, 512 + 576 + 16, &7168u64.to_be_bytes());
    put(&mut v, 7168, &wide);
    seal(&mut v, 512, 1024, 36);
    v[1536..1536 + 1280 * 4].fill(0xff);
    // The block: its bitmap in sector 16, its eight sectors from 17.
    put(&mut v, 1536, &16u32.to_be_bytes());
    put(&mut v, 8192, &[0b0110_0000]);
    put(&mut v, 8192 + 511, &[0]);
    put(&mut v, 8704, &[0x5a; 4096]);
    put(&mut v, 8704 + 4096, &footer);
    v
}

#[test]
fn a_vhd_whose_parts_are_placed_anywhere_is_said_to_be_damaged() {
    let dir = Dir::new("vhd-places");
    let (child, _) = vhd_pair(&dir);
    // Where the header, the block map and the parent's name are, each at the end of all numbers and near it.
    for (at, what) in [(16, "header"), (512 + 16, "map"), (512 + 576 + 16, "name")] {
        for place in [u64::MAX, 1 << 63, i64::MAX as u64, 1 << 40] {
            let mut bad = child.clone();
            put(&mut bad, at, &place.to_be_bytes());
            seal(&mut bad, 0, 512, 64);
            seal(&mut bad, 512, 1024, 36);
            let footer = bad[..512].to_vec();
            let end = bad.len() - 512;
            put(&mut bad, end, &footer);
            refused(&dir.file(&format!("{what}.vhd"), &bad), "cut short");
        }
    }
}

/// A fixed VHD: the disk, then the footer, which is all that says what it is.
fn vhd_fixed(disk: &[u8]) -> Vec<u8> {
    let mut footer = [0; 512];
    footer[..8].copy_from_slice(b"conectix");
    footer[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
    footer[48..56].copy_from_slice(&(disk.len() as u64).to_be_bytes());
    footer[60..64].copy_from_slice(&2u32.to_be_bytes());
    footer[68..84].fill(0x55);
    seal(&mut footer, 0, 512, 64);
    [disk, &footer].concat()
}

#[test]
fn a_fixed_vhd_is_not_taken_for_a_raw_disk_whatever_it_is_called() {
    let dir = Dir::new("vhd-fixed-raw");
    let disk = made_disk();
    for name in ["a.img", "a.raw", "a", "a.bin"] {
        let said = refuse_packed(&dir.file(name, &vhd_fixed(&disk))).expect_err(name).to_string();
        assert!(said.contains("a VHD image") && said.contains("notvm img import"), "{said}");
    }
    // The footer is not copied along.
    for name in ["a.img", "a.raw", "a.vhd"] {
        let path = dir.file(name, &vhd_fixed(&disk));
        let source = Foreign::open(&path).unwrap();
        assert_eq!((source.format(), source.size()), (Format::Vhd, disk.len() as u64), "{name}");
    }
    // The mark alone, with a sum that is not its own, is what a raw disk may well hold.
    let mut stray = vhd_fixed(&disk);
    let at = stray.len() - 512 + 100;
    stray[at] ^= 1;
    let path = dir.file("stray.img", &stray);
    refuse_packed(&path).unwrap();
    assert_eq!(Foreign::open(&path).unwrap().format(), Format::Raw);
}

#[test]
fn a_footer_is_a_fixed_vhds_only_with_its_kind_and_the_size_of_the_file() {
    let dir = Dir::new("vhd-footer-exact");
    let disk = made_disk();
    let whole = vhd_fixed(&disk);
    let foot = whole.len() - 512;
    // Another kind: a raw disk that ends in it is not refused, and is copied whole.
    let mut other = whole.clone();
    put(&mut other, foot + 60, &3u32.to_be_bytes());
    seal(&mut other, foot, 512, 64);
    let path = dir.file("kind.img", &other);
    refuse_packed(&path).unwrap();
    assert_eq!(Foreign::open(&path).unwrap().size(), other.len() as u64);
    // A size that is not the file's, less the footer: never a copy that is cut short without a word.
    let mut short = whole.clone();
    put(&mut short, foot + 48, &(disk.len() as u64 - 512).to_be_bytes());
    seal(&mut short, foot, 512, 64);
    for name in ["short.img", "short.raw", "short"] {
        let path = dir.file(name, &short);
        refuse_packed(&path).unwrap();
        refused(&path, "another size");
    }
    // One that is called a VHD and has no sound footer is damaged, not some other thing.
    for (name, bytes) in [("none.vhd", disk.clone()), ("cut.vhd", whole[..foot].to_vec())] {
        refused(&dir.file(name, &bytes), "damaged");
    }
}

#[test]
fn a_disk_that_a_machine_has_run_from_starts_as_it_did() {
    let dir = Dir::new("vhd-ran");
    let disk = made_disk();
    let start = |path: &Path, main: Option<&Path>| refuse_at_start(path, main, None, false);
    for name in ["a.img", "b.vhd", "c-flat.vmdk"] {
        let path = dir.file(name, &vhd_fixed(&disk));
        start(&path, None).expect_err(name);
        // What a run leaves beside the disk; a second disk has nothing of its own, and goes by the first, which is said.
        for left in ["nvram", "tpm", "suspend", "snapshots"] {
            let main = dir.file(&format!("main-{left}.img"), &disk);
            start(&path, Some(&main)).expect_err(left);
            let beside = dir.file(&format!("main-{left}.img.{left}"), b"x");
            assert!(start(&path, Some(&main)).unwrap().unwrap().contains(name));
            std::fs::remove_file(beside).unwrap();
        }
        // A disk that was only made or named has an identity, and has not run.
        let identity = dir.file(&format!("{name}.identity"), b"x");
        start(&path, Some(&path)).expect_err(name);
        std::fs::remove_file(identity).unwrap();
        let beside = dir.file(&format!("{name}.nvram"), b"x");
        assert_eq!(start(&path, Some(&path)).unwrap(), None);
        std::fs::remove_file(beside).unwrap();
    }
    // Variables kept elsewhere show a run of the first disk, once they are there, and so let a second one through.
    let (path, other) = (dir.file("n.img", &vhd_fixed(&disk)), dir.file("other.img", &disk));
    let nvram = dir.file("variables.fd", b"x");
    assert_eq!(refuse_at_start(&path, Some(&path), Some(&nvram), false).unwrap(), None);
    assert!(refuse_at_start(&path, Some(&other), Some(&nvram), false).unwrap().unwrap().contains("n.img"));
    std::fs::remove_file(&nvram).unwrap();
    refuse_at_start(&path, Some(&path), Some(&nvram), false).expect_err("no variables yet");
    refuse_at_start(&path, Some(&other), Some(&nvram), false).expect_err("no variables yet");
    // What was refused before is refused still.
    let qcow = dir.file("q.img", b"QFI\xfb0000");
    dir.file("q.img.nvram", b"x");
    refuse_at_start(&qcow, None, None, true).expect_err("a qcow2 image");
}

#[test]
fn a_start_that_leaves_nothing_beside_the_disk_only_says_that_it_ends_like_a_vhd() {
    let dir = Dir::new("vhd-nothing-beside");
    let path = dir.file("a.img", &vhd_fixed(&made_disk()));
    // Without firmware, and with a disk that is thrown away, nothing would ever show that the machine has run.
    let line = refuse_at_start(&path, Some(&path), None, true).unwrap().unwrap();
    assert!(line.contains("a.img") && !line.starts_with("notvm: "), "{line}");
    // What the app knows the refusal of a first disk by, to say what to do there.
    let first = refuse_at_start(&path, Some(&path), None, false).unwrap_err().to_string();
    assert!(first.ends_with("<new disk.img>`, and start from that copy"), "{first}");
    let other = dir.file("main.img", &[0; 4096]);
    let second = refuse_at_start(&path, Some(&other), None, false).unwrap_err().to_string();
    assert!(!second.contains("start from"), "{second}");
}

#[test]
fn a_file_named_as_another_programs_image_is_not_attached_as_it_is() {
    let dir = Dir::new("named-raw");
    let disk = made_disk();
    for name in ["a.vhd", "a.vhdx", "a.vdi", "a.qcow2", "a.vmdk", "a-flat.vmdk"] {
        let said = refuse_packed(&dir.file(name, &disk)).expect_err(name).to_string();
        assert!(said.contains("notvm img import"), "{said}");
    }
    // The way out for a flat part whose descriptor is gone: it is the disk as it is.
    let source = Foreign::open(&dir.file("a-flat.vmdk", &disk)).unwrap();
    assert_eq!((source.format(), source.size()), (Format::Raw, disk.len() as u64));
}

/// A [`vhd_child`] beside its parent, and the disk the two make.
fn vhd_pair(dir: &Dir) -> (Vec<u8>, Vec<u8>) {
    let parent = made(MADE[2].1);
    let id = parent[parent.len() - 512 + 68..][..16].to_vec();
    dir.file("parent.vhd", &parent);
    let mut disk = made_disk();
    disk[512..1536].fill(0x5a);
    (vhd_child(disk.len() as u64, &id, "parent.vhd"), disk)
}

#[test]
fn reads_a_differencing_vhd_over_its_parent() {
    let dir = Dir::new("vhd-over");
    let (child, disk) = vhd_pair(&dir);
    let path = dir.file("child.vhd", &child);
    assert!(read_all(&path).unwrap() == disk);
    assert!(copies(&dir, &path) == disk);
    let size = disk.len() as u64;
    refused(&dir.file("a.vhd", &vhd_child(size, &[1; 16], "parent.vhd")), "ids differ");
    refused(&dir.file("a.vhd", &vhd_child(size, &[1; 16], "gone.vhd")), "is not there");
    refused(&dir.file("a.vhd", &vhd_child(size, &[0x77; 16], "a.vhd")), "comes back");
    let mut damaged = child.clone();
    damaged[512 + 100] ^= 1;
    refused(&dir.file("a.vhd", &damaged), "header is damaged");
}

/// A sector that the bitmap says was never written is zeros, as `vbox-img` reads it, whatever the block holds there.
#[test]
fn a_dynamic_vhd_reads_unwritten_sectors_as_zeros() {
    let dir = Dir::new("vhd-unwritten");
    let mut image = made(MADE[2].1);
    let u32_at = |v: &[u8], at: usize| u32::from_be_bytes(v[at..at + 4].try_into().unwrap()) as usize;
    let table = u32_at(&image, 512 + 16 + 4);
    let block = u32_at(&image, 512 + 32);
    let bitmap = u32_at(&image, table) * 512;
    image[bitmap..bitmap + (block / 512).div_ceil(8)].fill(0);
    let mut disk = made_disk();
    let end = block.min(disk.len());
    disk[..end].fill(0);
    assert!(read_all(&dir.file("a.vhd", &image)).unwrap() == disk);
}

/// Damaged and random files of the kinds that are read through a map of blocks, mostly: open, read, never a panic.
#[test]
fn damaged_maps_are_an_error_and_never_a_panic() {
    let dir = Dir::new("damage-maps");
    let mut images: Vec<(&str, Vec<u8>)> = MADE.iter().map(|(name, packed)| (*name, made(packed))).collect();
    images.push(("child.vhd", vhd_pair(&dir).0));
    for seed in crate::fuzz::seeds("mapped importers", 1500) {
        let mut rng = Rng::new(seed);
        let (name, good) = &images[seed as usize % images.len()];
        let mut bytes = good.clone();
        rng.damage(&mut bytes);
        // With the checksums put right half the time, so that what is behind them is reached.
        if name.ends_with(".vhd") && bytes.len() >= 1536 && rng.below(2) == 0 {
            let end = bytes.len() - 512;
            seal(&mut bytes, end, 512, 64);
            seal(&mut bytes, 512, 1024, 36);
        }
        // Now and then nothing of the image but what says which kind it is.
        if rng.below(8) == 0 {
            let keep = HEAD.min(bytes.len());
            bytes.truncate(keep);
            bytes.extend(rng.blob(8192));
        }
        poke(&dir.file(name, &bytes));
    }
}

/// Open a damaged image and read some of it, as a copy would.
fn poke(path: &Path) {
    let Ok(image) = Foreign::open(path) else { return };
    let mut buf = vec![0; 9000];
    let mut at = 0;
    for _ in 0..8 {
        let Ok(Some(data)) = image.next_data(at) else { break };
        assert!(data >= at && data < image.size(), "{data} of {}", image.size());
        let n = (image.size() - data).min(buf.len() as u64);
        let _ = image.read(&mut buf[..n as usize], data);
        at = data + n;
    }
    let n = 512.min(image.size());
    let _ = image.read(&mut buf[..n as usize], image.size() - n);
}

const MB: usize = 1 << 20;

/// Put a VHDX's checksums right again.
fn seal_vhdx(bytes: &mut [u8]) {
    for (at, len) in [(64 << 10, 4096), (128 << 10, 4096), (192 << 10, 64 << 10)] {
        if let Some(part) = bytes.get_mut(at..at + len) {
            let sum = vhdx::checksum(part).to_le_bytes();
            part[4..8].copy_from_slice(&sum);
        }
    }
}

/// A VHDX of four blocks of 1 MiB, built byte by byte from Microsoft's specification (no program that writes VHDX was
/// to be had): metadata at 1 MiB, the block map at 2 MiB, blocks from 3 MiB. `blocks` are the map's entries, `parent`
/// the name and data id of what it sits on.
fn vhdx_image(data_id: u8, blocks: [u64; 4], parent: Option<(&str, &str)>) -> Vec<u8> {
    let mut v = vec![0; 6 * MB];
    put(&mut v, 0, b"vhdxfile");
    for (at, sequence) in [(64 << 10, 1u64), (128 << 10, 2)] {
        put(&mut v, at, b"head");
        put(&mut v, at + 8, &sequence.to_le_bytes());
        put(&mut v, at + 32, &[data_id; 16]);
        put(&mut v, at + 66, &1u16.to_le_bytes());
    }
    let table = 192 << 10;
    put(&mut v, table, b"regi");
    put(&mut v, table + 8, &2u32.to_le_bytes());
    for (n, (id, at)) in [(vhdx::METADATA, MB), (vhdx::BAT, 2 * MB)].into_iter().enumerate() {
        let entry = table + 16 + n * 32;
        put(&mut v, entry, &id);
        put(&mut v, entry + 16, &(at as u64).to_le_bytes());
        put(&mut v, entry + 24, &(MB as u32).to_le_bytes());
        put(&mut v, entry + 28, &1u32.to_le_bytes());
    }
    let mut parameters = (MB as u32).to_le_bytes().to_vec();
    parameters.extend(u32::from(parent.is_some() as u8 * 2).to_le_bytes());
    let mut items = vec![
        (vhdx::FILE_PARAMETERS, parameters),
        (vhdx::DISK_SIZE, (4 * MB as u64).to_le_bytes().to_vec()),
        (vhdx::LOGICAL_SECTOR, 512u32.to_le_bytes().to_vec()),
    ];
    if let Some((name, id)) = parent {
        let pairs = [("parent_linkage", format!("{{{id}}}")), ("relative_path", format!(".\\{name}"))];
        let mut locator = vec![0; 20 + 12 * pairs.len()];
        put(&mut locator, 18, &2u16.to_le_bytes());
        for (n, (key, value)) in pairs.iter().enumerate() {
            for (half, text) in [(0, *key), (1, value.as_str())] {
                let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let at = (locator.len() as u32).to_le_bytes();
                put(&mut locator, 20 + n * 12 + half * 4, &at);
                put(&mut locator, 20 + n * 12 + 8 + half * 2, &(wide.len() as u16).to_le_bytes());
                locator.extend(wide);
            }
        }
        items.push((vhdx::PARENT_LOCATOR, locator));
    }
    put(&mut v, MB, b"metadata");
    put(&mut v, MB + 10, &(items.len() as u16).to_le_bytes());
    let mut at = 64 << 10;
    for (n, (id, item)) in items.iter().enumerate() {
        let entry = MB + 32 + n * 32;
        put(&mut v, entry, id);
        put(&mut v, entry + 16, &(at as u32).to_le_bytes());
        put(&mut v, entry + 20, &(item.len() as u32).to_le_bytes());
        put(&mut v, entry + 24, &4u32.to_le_bytes());
        put(&mut v, MB + at, item);
        at += item.len();
    }
    for (n, entry) in blocks.iter().enumerate() {
        put(&mut v, 2 * MB + n * 8, &entry.to_le_bytes());
    }
    seal_vhdx(&mut v);
    v
}

/// A VHDX with blocks 0 and 2 written, and the disk it holds.
fn vhdx_base() -> (Vec<u8>, Vec<u8>) {
    let mut v = vhdx_image(0x11, [3 << 20 | 6, 2, 4 << 20 | 6, 0], None);
    put(&mut v, 3 * MB, &pattern(MB));
    put(&mut v, 4 * MB, &[0x42; MB]);
    let mut disk = vec![0; 4 * MB];
    disk[..MB].copy_from_slice(&pattern(MB));
    disk[2 * MB..3 * MB].fill(0x42);
    (v, disk)
}

const BASE_ID: &str = "11111111-1111-1111-1111-111111111111";

/// A differencing VHDX over `base.vhdx`: of block 0, sectors 1 and 2 are its own; block 1 is all its own; block 2 is
/// zeros; block 3 is the parent's. The bitmap is in the MiB at 3 MiB, entry 4096 of the map.
fn vhdx_child(name: &str, id: &str) -> Vec<u8> {
    let mut v = vhdx_image(0x22, [4 << 20 | 7, 5 << 20 | 6, 2, 0], Some((name, id)));
    put(&mut v, 2 * MB + 4096 * 8, &(3u64 << 20 | 6).to_le_bytes());
    put(&mut v, 3 * MB, &[0b0000_0110]);
    put(&mut v, 4 * MB, &[0x5a; MB]);
    put(&mut v, 5 * MB, &[0x6b; MB]);
    v
}

#[test]
fn reads_vhdx() {
    let dir = Dir::new("vhdx");
    let (base, disk) = vhdx_base();
    let path = dir.file("base.vhdx", &base);
    assert!(read_all(&path).unwrap() == disk);
    assert!(copies(&dir, &path) == disk);
    assert_eq!(looks_like(&path), Some(Format::Vhdx));

    let child = dir.file("child.vhdx", &vhdx_child("base.vhdx", BASE_ID));
    let mut over = disk;
    over[512..1536].fill(0x5a);
    over[MB..2 * MB].fill(0x6b);
    over[2 * MB..3 * MB].fill(0);
    assert!(read_all(&child).unwrap() == over);
    assert!(copies(&dir, &child) == over);
    refused(&dir.file("a.vhdx", &vhdx_child("base.vhdx", "0")), "ids differ");
    // A parent named somewhere else is found once it is beside the child, by its own name and id.
    assert!(read_all(&dir.file("moved.vhdx", &vhdx_child("..\\base.vhdx", BASE_ID))).unwrap() == over);
    refused(&dir.file("a.vhdx", &vhdx_child("..\\gone.vhdx", BASE_ID)), "is not there");
}

#[test]
fn turns_down_vhdx_it_cannot_read() {
    let dir = Dir::new("vhdx-bad");
    let (good, _) = vhdx_base();
    let check = |places: &[usize], bytes: &[u8], why: &str| {
        let mut v = good.clone();
        for &at in places {
            put(&mut v, at, bytes);
        }
        seal_vhdx(&mut v);
        refused(&dir.file("a.vhdx", &v), why);
    };
    check(&[(64 << 10) + 48, (128 << 10) + 48], &[1], "not closed cleanly");
    check(&[64 << 10, 128 << 10], b"no", "headers are damaged");
    check(&[192 << 10], b"no", "region tables are damaged");
    check(&[2 * MB], &(99u64 << 20 | 6).to_le_bytes(), "cut short");
    check(&[2 * MB], &(3u64 << 20 | 7).to_le_bytes(), "block map is damaged");
    check(&[MB + (64 << 10)], &3000u32.to_le_bytes(), "layout");
    check(&[MB + (64 << 10) + 16], &4096u32.to_le_bytes(), "sectors of 4096 bytes");
    // CRC-32C of 32 zero bytes, as RFC 3720 gives it.
    assert_eq!(vhdx::checksum(&[0; 32]), 0x8a91_36aa);
    // A region table that puts things at the far end of what a number holds.
    check(&[(192 << 10) + 32], &(u64::MAX - 100).to_le_bytes(), "region table is damaged");
    // The older header does when the newer is damaged.
    let mut v = good.clone();
    v[(128 << 10) + 100] ^= 1;
    assert!(Foreign::open(&dir.file("b.vhdx", &v)).is_ok());
}

/// Damage put into the structures of a VHDX in place (it is too large to write anew for every try), and taken out.
#[test]
fn a_damaged_vhdx_is_an_error_and_never_a_panic() {
    use std::os::unix::fs::FileExt;
    let dir = Dir::new("damage-vhdx");
    dir.file("base.vhdx", &vhdx_base().0);
    let good = vhdx_child("base.vhdx", BASE_ID);
    let path = dir.file("a.vhdx", &good);
    let places = [0, 64 << 10, 128 << 10, 192 << 10, MB, MB + (64 << 10), 2 * MB, 2 * MB + 4096 * 8];
    for seed in crate::fuzz::seeds("vhdx importer", 600) {
        let mut rng = Rng::new(seed);
        let mut bytes = good[..3 * MB].to_vec();
        for _ in 0..1 + rng.below(4) {
            let at = places[rng.below(places.len() as u64) as usize] + rng.below(256) as usize;
            let value = rng.value().to_le_bytes();
            let n = 1 << rng.below(4);
            bytes[at..at + n].copy_from_slice(&value[..n]);
        }
        if rng.below(4) != 0 {
            seal_vhdx(&mut bytes);
        }
        let file = File::options().write(true).open(&path).unwrap();
        file.write_all_at(&bytes, 0).unwrap();
        // Now and then cut short as well.
        if rng.below(16) == 0 {
            file.set_len(rng.below(good.len() as u64)).unwrap();
        }
        poke(&path);
        file.write_all_at(&good, 0).unwrap();
    }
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
        ("z.qcow2", zstd_image().0),
        ("o.qcow2", over_base(&dir).0),
        ("v.vmdk", over_vmdk(&dir).0),
        ("x.qcow2", subclusters(None).0),
        ("e.qcow2", data_apart("d.data").0),
        ("c.vmdk", std::fs::read(esxi(&dir).0).unwrap()),
    ];
    dir.file("d.data", &data_apart("d.data").1);
    // The images that the others sit on: now and then one of these is damaged instead, or as well.
    let under =
        ["base.qcow2", "mid.vmdk", "base.vmdk", "base-flat.vmdk", "p.vmdk", "d.data", "m.vmdk", "m-000001-delta.vmdk"];
    let clean: Vec<Vec<u8>> = under.iter().map(|n| std::fs::read(dir.0.join(n)).unwrap()).collect();
    let mut hurt = None;
    for seed in crate::fuzz::seeds("importers", 3000) {
        if let Some(n) = hurt.take() {
            std::fs::write(dir.0.join(under[n]), &clean[n]).unwrap();
        }
        let mut rng = Rng::new(seed);
        let (name, good) = &images[seed as usize % images.len()];
        let mut bytes = good.clone();
        if rng.below(3) != 0 {
            rng.damage(&mut bytes);
        }
        hurt = (rng.below(3) == 0).then(|| rng.below(under.len() as u64) as usize);
        if let Some(n) = hurt {
            let mut other = clean[n].clone();
            rng.damage(&mut other);
            std::fs::write(dir.0.join(under[n]), other).unwrap();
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
        // Copied whole, to a raw disk, which is what an import does.
        if image.size() <= 64 << 20 {
            let _ = image.copy_to(&dir.0.join("out.img"), 0);
            let _ = std::fs::remove_file(dir.0.join("out.img"));
        }
    }
}

const Z_PATTERN: &[u8] = include_bytes!("zstd/cluster-pattern.zst");
const Z_TEXT: &[u8] = include_bytes!("zstd/cluster-text.zst");

/// What goes in a cluster of an image made by `qcow_image`.
enum Cluster {
    /// Written as it is.
    Plain(Vec<u8>),
    /// Zeros, whatever is under it: the flag of version 3.
    Zero,
    /// Compressed, as the compression type of the image says.
    Packed(Vec<u8>),
}

/// A qcow2 image of `count` clusters of 4 KiB, with the clusters named written, and the rest not. A backing file
/// name, and the format it says it has, are put in as qemu puts them; `zstd` says what the compressed clusters are.
fn qcow_image(
    version: u32,
    zstd: bool,
    backing: Option<(&str, Option<&str>)>,
    clusters: Vec<(usize, Cluster)>,
    count: usize,
) -> Vec<u8> {
    let mut q = vec![0; 3 * Q];
    put(&mut q, 0, b"QFI\xfb");
    put(&mut q, 4, &version.to_be_bytes());
    put(&mut q, 20, &12u32.to_be_bytes());
    put(&mut q, 24, &((count * Q) as u64).to_be_bytes());
    put(&mut q, 36, &1u32.to_be_bytes());
    put(&mut q, 40, &(Q as u64).to_be_bytes());
    let mut extensions = 72;
    if version == 3 {
        extensions = if zstd { 112 } else { 104 };
        put(&mut q, 72, &(u64::from(zstd) << 3).to_be_bytes());
        put(&mut q, 96, &4u32.to_be_bytes());
        put(&mut q, 100, &(extensions as u32).to_be_bytes());
        if zstd {
            q[104] = 1;
        }
    }
    if let Some((name, format)) = backing {
        put(&mut q, 8, &1024u64.to_be_bytes());
        put(&mut q, 16, &(name.len() as u32).to_be_bytes());
        put(&mut q, 1024, name.as_bytes());
        if let Some(format) = format {
            put(&mut q, extensions, &BACKING_FORMAT.to_be_bytes());
            put(&mut q, extensions + 4, &(format.len() as u32).to_be_bytes());
            put(&mut q, extensions + 8, format.as_bytes());
        }
    }
    put(&mut q, Q, &((2 * Q as u64) | (1 << 63)).to_be_bytes());
    let mut next = 3;
    for (n, cluster) in clusters {
        let entry = match cluster {
            Cluster::Plain(data) => {
                put(&mut q, next * Q, &data);
                next += 1;
                ((next as u64 - 1) * Q as u64) | (1 << 63)
            }
            Cluster::Zero => 1,
            Cluster::Packed(data) => {
                // At an odd place, with what follows the data in its last sector being something else's.
                let at = next * Q + 100;
                put(&mut q, at, &data);
                put(&mut q, at + data.len(), &[0xff; 700]);
                let sectors = (at % 512 + data.len()).div_ceil(512) as u64;
                next = (at + data.len() + 700).div_ceil(Q);
                1 << 62 | (sectors - 1) << (62 - 4) | at as u64
            }
        };
        put(&mut q, 2 * Q + n * 8, &entry.to_be_bytes());
    }
    q.resize(q.len().max(next * Q), 0);
    q
}

/// A version 3 image with zstd-compressed clusters, and the disk it holds: cluster 1 and 2 are compressed.
fn zstd_image() -> (Vec<u8>, Vec<u8>) {
    let q = qcow_image(
        3,
        true,
        None,
        vec![
            (0, Cluster::Plain(vec![0xa1; Q])),
            (1, Cluster::Packed(Z_PATTERN.to_vec())),
            (2, Cluster::Packed(Z_TEXT.to_vec())),
            (4, Cluster::Plain(vec![0xa4; Q])),
        ],
        16,
    );
    let mut disk = vec![0; 16 * Q];
    disk[..Q].fill(0xa1);
    disk[Q..2 * Q].copy_from_slice(&pattern(Q));
    disk[2 * Q..3 * Q].copy_from_slice(&text(Q));
    disk[4 * Q..5 * Q].fill(0xa4);
    (q, disk)
}

#[test]
fn reads_qcow2_with_zstd_compressed_clusters() {
    let dir = Dir::new("qcow-zstd");
    let (q, disk) = zstd_image();
    let path = dir.file("z.qcow2", &q);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    // The compression type and the feature bit have to agree, and be ones that are read.
    let mut odd = q.clone();
    odd[104] = 2;
    refused(&dir.file("a.qcow2", &odd), "in a way notvm does not read");
    odd[104] = 0;
    refused(&dir.file("a.qcow2", &odd), "does not fit its features");
    let mut odd = q.clone();
    put(&mut odd, 72, &0u64.to_be_bytes());
    refused(&dir.file("a.qcow2", &odd), "does not fit its features");
    // A header too short to have the type is zlib, which a feature bit then contradicts.
    let mut odd = q.clone();
    put(&mut odd, 100, &104u32.to_be_bytes());
    refused(&dir.file("a.qcow2", &odd), "does not fit its features");
    // A cluster that holds zlib in an image of zstd, one that unpacks to more than a cluster, and one cut short.
    let packed = |data: Vec<u8>| qcow_image(3, true, None, vec![(0, Cluster::Packed(data))], 16);
    refused(&dir.file("a.qcow2", &packed(deflate(&pattern(Q)))), "does not unpack");
    let mut run = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58];
    run.extend((((Q + 1) << 3) as u32 | 3).to_le_bytes()[..3].iter());
    run.push(0x55);
    refused(&dir.file("a.qcow2", &packed(run)), "does not unpack");
    refused(&dir.file("a.qcow2", &packed(Z_PATTERN[..Z_PATTERN.len() / 2].to_vec())), "compressed");
    // The same compressed bytes in a zlib image are not zlib.
    let zlib_image = qcow_image(3, false, None, vec![(0, Cluster::Packed(Z_PATTERN.to_vec()))], 16);
    refused(&dir.file("a.qcow2", &zlib_image), "compressed");
}

/// A base image of clusters written with 0x10 + n, for the n given, and a version 3 image over it named `base.qcow2`:
/// cluster 1 is written, 2 is zero, 3 is zstd-compressed, and what is not named reads as the base does. The top is
/// larger than the base.
fn over_base(dir: &Dir) -> (Vec<u8>, Vec<u8>) {
    let base_clusters = [0usize, 1, 2, 5, 6, 12];
    let base = qcow_image(
        3,
        false,
        None,
        base_clusters.iter().map(|&n| (n, Cluster::Plain(vec![0x10 + n as u8; Q]))).collect(),
        8,
    );
    dir.file("base.qcow2", &base);
    let top = qcow_image(
        3,
        true,
        Some(("base.qcow2", Some("qcow2"))),
        vec![(1, Cluster::Plain(vec![0xee; Q])), (2, Cluster::Zero), (3, Cluster::Packed(Z_PATTERN.to_vec()))],
        16,
    );
    let mut disk = vec![0; 16 * Q];
    for &n in &base_clusters {
        if n < 8 {
            disk[n * Q..(n + 1) * Q].fill(0x10 + n as u8);
        }
    }
    disk[Q..2 * Q].fill(0xee);
    disk[2 * Q..3 * Q].fill(0);
    disk[3 * Q..4 * Q].copy_from_slice(&pattern(Q));
    (top, disk)
}

#[test]
fn reads_through_a_qcow2_backing_file() {
    let dir = Dir::new("backing");
    let (top, disk) = over_base(&dir);
    let path = dir.file("top.qcow2", &top);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    // The base is not changed, and a copy of the top alone is not the flattened disk.
    let base = std::fs::read(dir.0.join("base.qcow2")).unwrap();
    assert_eq!(read_all(&dir.0.join("base.qcow2")).unwrap().len(), 8 * Q);
    assert_ne!(copies(&dir, &dir.0.join("base.qcow2")), disk);
    assert_eq!(std::fs::read(dir.0.join("base.qcow2")).unwrap(), base);
    // Version 2 has no zero flag: what it does not hold is the base's.
    let v2 = qcow_image(2, false, Some(("base.qcow2", None)), vec![(1, Cluster::Plain(vec![0xee; Q]))], 16);
    let got = read_all(&dir.file("v2.qcow2", &v2)).unwrap();
    assert_eq!(&got[..Q], &[0x10; Q][..]);
    assert_eq!(&got[Q..2 * Q], &[0xee; Q][..]);
    assert_eq!(&got[2 * Q..3 * Q], &[0x12; Q][..]);
    assert_eq!(&got[8 * Q..], &vec![0; 8 * Q][..]);
    // Its format is not said: what it holds tells.
    assert_eq!(copies(&dir, &dir.file("n.qcow2", &v2)), got);
}

#[test]
fn reads_a_chain_of_images_and_a_raw_base() {
    let dir = Dir::new("chain");
    let raw: Vec<u8> = (0..16 * Q).map(|i| (i / 97) as u8).collect();
    dir.file("c.raw", &raw);
    // top -> mid -> base.qcow2 (which sits on a raw disk, said to be one).
    let base = qcow_image(3, false, Some(("c.raw", Some("raw"))), vec![(2, Cluster::Plain(vec![0xb2; Q]))], 16);
    std::fs::create_dir(dir.0.join("sub")).unwrap();
    dir.file("sub/base.qcow2", &base);
    dir.file("sub/c.raw", &raw);
    let mid = qcow_image(
        2,
        false,
        Some(("sub/base.qcow2", Some("qcow2"))),
        vec![(4, Cluster::Plain(vec![0xc4; Q])), (2, Cluster::Plain(vec![0xc2; Q]))],
        16,
    );
    dir.file("mid.qcow2", &mid);
    let top = qcow_image(2, false, Some(("mid.qcow2", None)), vec![(2, Cluster::Plain(vec![0xd2; Q]))], 16);
    let path = dir.file("top.qcow2", &top);
    let mut disk = raw.clone();
    disk[4 * Q..5 * Q].fill(0xc4);
    disk[2 * Q..3 * Q].fill(0xd2);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    assert_eq!(Foreign::open(&path).unwrap().format(), Format::Qcow2);
    // What a raw disk is not said to be is not guessed at, and nor is a format that is not read.
    let unsaid = qcow_image(3, false, Some(("c.raw", None)), vec![], 16);
    refused(&dir.file("u.qcow2", &unsaid), "does not say it is a raw disk");
    let odd = qcow_image(3, false, Some(("c.raw", Some("vpc"))), vec![], 16);
    refused(&dir.file("o.qcow2", &odd), "does not read (qcow2, VMDK and raw are)");
    let lied = qcow_image(3, false, Some(("c.raw", Some("qcow2"))), vec![], 16);
    refused(&dir.file("l.qcow2", &lied), "not a qcow2 image");
    let lied = qcow_image(3, false, Some(("mid.qcow2", Some("vmdk"))), vec![], 16);
    refused(&dir.file("l.qcow2", &lied), "not a VMDK image");
    // A base that is not there, or is not the size of a disk.
    let gone = qcow_image(3, false, Some(("missing.qcow2", None)), vec![], 16);
    refused(&dir.file("g.qcow2", &gone), "missing.qcow2");
    dir.file("empty.raw", b"");
    let empty = qcow_image(3, false, Some(("empty.raw", Some("raw"))), vec![], 16);
    refused(&dir.file("e.qcow2", &empty), "size of a disk");
}

#[test]
fn a_chain_stays_in_its_folder_and_ends() {
    let dir = Dir::new("chain-bad");
    std::fs::create_dir(dir.0.join("in")).unwrap();
    std::fs::create_dir(dir.0.join("out")).unwrap();
    let base = qcow_image(3, false, None, vec![(0, Cluster::Plain(vec![7; Q]))], 16);
    dir.file("out/base.qcow2", &base);
    dir.file("in/base.qcow2", &base);
    std::os::unix::fs::symlink(dir.0.join("out/base.qcow2"), dir.0.join("in/link.qcow2")).unwrap();
    std::os::unix::fs::symlink(dir.0.join("out"), dir.0.join("in/folder")).unwrap();
    let over = |name: &str| qcow_image(3, false, Some((name, Some("qcow2"))), vec![], 16);
    let check = |name: &str, why: &str| refused(&dir.file("in/top.qcow2", &over(name)), why);
    let absolute = dir.0.join("out/base.qcow2");
    for name in
        ["../out/base.qcow2", "./base.qcow2", "sub/../base.qcow2", "..", absolute.to_str().unwrap(), "/etc/passwd"]
    {
        check(name, "does not read because");
    }
    check("", "damaged");
    check("nbd://localhost/disk", "protocol");
    check("json:{\"driver\":\"qcow2\"}", "protocol");
    check("file:base.qcow2", "protocol");
    check("a\\b.qcow2", "not one");
    check("link.qcow2", "link");
    check("folder/base.qcow2", "link to somewhere else");
    check("nothing/base.qcow2", "nothing");
    // The one beside it is fine, and so is it when the whole image is moved.
    let beside = dir.file("in/top.qcow2", &over("base.qcow2"));
    assert_eq!(read_all(&beside).unwrap()[..Q], [7; Q]);
    std::fs::create_dir(dir.0.join("in/moved")).unwrap();
    dir.file("in/moved/base.qcow2", &base);
    let moved = dir.file("in/moved/top.qcow2", &over("base.qcow2"));
    assert_eq!(read_all(&moved).unwrap()[..Q], [7; Q]);
    // A link that was chosen is the choice of the person, so it is followed; its folder is where it is.
    let chosen = dir.0.join("in/chosen.qcow2");
    std::os::unix::fs::symlink(&beside, &chosen).unwrap();
    assert_eq!(read_all(&chosen).unwrap()[..Q], [7; Q]);

    // Itself, two that lead to each other, and a copy of the same file by another name.
    refused(&dir.file("in/self.qcow2", &over("self.qcow2")), "comes back");
    dir.file("in/a.qcow2", &over("b.qcow2"));
    dir.file("in/b.qcow2", &over("a.qcow2"));
    refused(&dir.0.join("in/a.qcow2"), "comes back");
    std::fs::hard_link(dir.0.join("in/a.qcow2"), dir.0.join("in/c.qcow2")).unwrap();
    refused(&dir.file("in/d.qcow2", &over("c.qcow2")), "comes back");
    // A chain of MAX_CHAIN images is read; one more is not.
    let long = |len: usize| {
        let deep = Dir::new("deep");
        for i in 0..len {
            let image = if i + 1 < len {
                over(&format!("{}.qcow2", i + 1))
            } else {
                qcow_image(3, false, None, vec![(0, Cluster::Plain(vec![9; Q]))], 16)
            };
            deep.file(&format!("{i}.qcow2"), &image);
        }
        let first = deep.0.join("0.qcow2");
        read_all(&first).map(|d| d[..Q] == [9; Q])
    };
    assert!(long(MAX_CHAIN).unwrap());
    let said = long(MAX_CHAIN + 1).unwrap_err().to_string();
    assert!(said.contains("more than 16 deep"), "{said}");
}

/// A sparse VMDK of 16 grains with the grains named written (with the byte) and the others absent, save 1, which is
/// zeroed; its descriptor is the text.
fn sparse_over(text: &str, written: &[(usize, u8)]) -> (Vec<u8>, Vec<u8>) {
    let mut v = header(SECTORS as u64, 0b101, (1, 2), 3, 0);
    put(&mut v, 512, text.as_bytes());
    put(&mut v, 3 * 512, &4u32.to_le_bytes());
    put(&mut v, 4 * 512 + 4, &1u32.to_le_bytes());
    v.resize(v.len().max(8 * 512), 0);
    let mut disk = vec![0; 16 * G];
    for (i, &(grain, byte)) in written.iter().enumerate() {
        let sector = 8 + 8 * i;
        put(&mut v, 4 * 512 + grain * 4, &(sector as u32).to_le_bytes());
        put(&mut v, sector * 512, &[byte; G]);
        disk[grain * G..][..G].fill(byte);
    }
    (v, disk)
}

fn vmdk_text(cid: &str, parent: Option<(&str, &str)>) -> String {
    let (hint, pcid) =
        parent.map_or((String::new(), "ffffffff"), |(n, c)| (format!("parentFileNameHint=\"{n}\"\n"), c));
    format!(
        "# Disk DescriptorFile\nversion=1\nCID={cid}\nparentCID={pcid}\ncreateType=\"monolithicSparse\"\n{hint}\nRW 128 SPARSE \"x.vmdk\"\n"
    )
}

/// A VMDK snapshot over a flat disk and a snapshot, named `base.vmdk` and `mid.vmdk`: the flat disk is the pattern,
/// the middle one writes grains 3 and 4, the top 4 and 6.
fn over_vmdk(dir: &Dir) -> (Vec<u8>, Vec<u8>) {
    let flat = pattern(16 * G);
    dir.file("base-flat.vmdk", &flat);
    let base = "# Disk DescriptorFile\nversion=1\nCID=aaaa0001\nparentCID=ffffffff\ncreateType=\"monolithicFlat\"\n\
                # Extent description\nRW 128 FLAT \"base-flat.vmdk\" 0\n";
    dir.file("base.vmdk", base.as_bytes());
    let (mid, _) = sparse_over(&vmdk_text("aaaa0002", Some(("base.vmdk", "aaaa0001"))), &[(3, 0x33), (4, 0x34)]);
    dir.file("mid.vmdk", &mid);
    let (top, _) = sparse_over(&vmdk_text("aaaa0003", Some(("mid.vmdk", "aaaa0002"))), &[(4, 0x44), (6, 0x46)]);
    let mut disk = flat;
    disk[3 * G..4 * G].fill(0x33);
    disk[4 * G..5 * G].fill(0x44);
    disk[6 * G..7 * G].fill(0x46);
    // Grain 1 is zeroed in both snapshots: zeros, not what is under it.
    disk[G..2 * G].fill(0);
    (top, disk)
}

#[test]
fn reads_vmdk_snapshots_through_their_parents() {
    let dir = Dir::new("vmdk-chain");
    let (top, disk) = over_vmdk(&dir);
    let path = dir.file("top.vmdk", &top);
    assert_eq!(read_all(&path).unwrap(), disk);
    assert_eq!(copies(&dir, &path), disk);
    // The same as a split disk whose parts sit on the middle one.
    let (part, _) = sparse_over("", &[(4, 0x44), (6, 0x46)]);
    dir.file("top-s001.vmdk", &part);
    let split =
        "# Disk DescriptorFile\nversion=1\nCID=aaaa0003\nparentCID=aaaa0002\ncreateType=\"twoGbMaxExtentSparse\"\n\
                 parentFileNameHint=\"mid.vmdk\"\n# Extent description\nRW 128 SPARSE \"top-s001.vmdk\"\n";
    assert_eq!(read_all(&dir.file("split.vmdk", split.as_bytes())).unwrap(), disk);
    assert_eq!(copies(&dir, &dir.0.join("split.vmdk")), disk);
    // A parent that is not the one the snapshot was made of.
    let (changed, _) = sparse_over(&vmdk_text("aaaa0003", Some(("mid.vmdk", "aaaa9999"))), &[]);
    refused(&dir.file("c.vmdk", &changed), "has changed since");
    // Parents that are named by what leaves the folder, are not VMDK, or are named in no way.
    for name in ["../mid.vmdk", "/etc/passwd", "sub/mid.vmdk", "nothing.vmdk"] {
        let text = vmdk_text("aaaa0003", Some((name, "aaaa0002")));
        let (v, _) = sparse_over(&text, &[]);
        let said = read_all(&dir.file("n.vmdk", &v)).unwrap_err().to_string();
        assert!(
            said.contains("does not read because") || said.contains("nothing") || said.contains("No such"),
            "{name}: {said}"
        );
    }
    dir.file("notvmdk.vmdk", b"this is not a disk");
    let (v, _) = sparse_over(&vmdk_text("aaaa0003", Some(("notvmdk.vmdk", "aaaa0002"))), &[]);
    refused(&dir.file("n.vmdk", &v), "not a VMDK image");
    let nameless = vmdk_text("aaaa0003", None).replace("parentCID=ffffffff", "parentCID=aaaa0002");
    refused(&dir.file("n.vmdk", &sparse_over(&nameless, &[]).0), "does not say which file");
    let cidless = vmdk_text("aaaa0003", Some(("mid.vmdk", "ffffffff")));
    refused(&dir.file("n.vmdk", &sparse_over(&cidless, &[]).0), "does not say which file");
    // Loops: a snapshot of itself, and two of one another.
    let (own, _) = sparse_over(&vmdk_text("aaaa0005", Some(("own.vmdk", "aaaa0005"))), &[]);
    refused(&dir.file("own.vmdk", &own), "comes back");
    dir.file("x.vmdk", &sparse_over(&vmdk_text("aaaa0006", Some(("y.vmdk", "aaaa0007"))), &[]).0);
    dir.file("y.vmdk", &sparse_over(&vmdk_text("aaaa0007", Some(("x.vmdk", "aaaa0006"))), &[]).0);
    refused(&dir.0.join("x.vmdk"), "comes back");
    // An image of qcow2 under a VMDK is not followed.
    dir.file("q.qcow2", &qcow(3).0);
    let (v, _) = sparse_over(&vmdk_text("aaaa0003", Some(("q.qcow2", "aaaa0002"))), &[]);
    refused(&dir.file("n.vmdk", &v), "not a VMDK image");
}

#[test]
fn what_else_an_image_reads_is_told_and_need_not_be_followed() {
    let dir = Dir::new("others");
    let alone = |path: &Path| Foreign::open_alone(path).map(|_| ()).map_err(|e| e.to_string());
    let names = |path: &Path| {
        let others = Foreign::open(path).unwrap().others().to_vec();
        others.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()
    };
    let (mut q, _) = qcow(3);
    let single = dir.file("b.qcow2", &q);
    assert_eq!(names(&single), Vec::<String>::new());
    assert_eq!(alone(&single), Ok(()));
    put(&mut q, 8, &200u64.to_be_bytes());
    put(&mut q, 16, &7u32.to_be_bytes());
    put(&mut q, 200, b"b.qcow2");
    let backed = dir.file("a.qcow2", &q);
    assert_eq!(names(&backed), ["b.qcow2"]);
    assert!(alone(&backed).unwrap_err().contains("by itself"));
    dir.file("d-flat.vmdk", &pattern(8 * 512));
    let split =
        dir.file("d.vmdk", split_descriptor("RW 4 FLAT \"d-flat.vmdk\"\nRW 4 FLAT \"d-flat.vmdk\" 4").as_bytes());
    assert_eq!(names(&split), ["d-flat.vmdk"]);
    assert!(alone(&split).unwrap_err().contains("by itself"));
    // A name over two lines would be read as two.
    put(&mut q, 200, b"b\nqcow2");
    refused(&dir.file("c.qcow2", &q), "its name is not one");
}
