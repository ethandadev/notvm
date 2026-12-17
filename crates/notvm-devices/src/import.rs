//! Reading other programs' disk images, qcow2 and VMDK, to copy them into notvm's own (a raw file or `.ndisk`). Only
//! ever read: a machine never runs on one.
//!
//! These files come from anywhere, so every size, offset and table is checked before it is used. Nothing they say may
//! have another file of the Mac read, save the parts of a split VMDK, which are beside the file that lists them.
//! Images that sit on top of another one (backing files, snapshot deltas) and encrypted ones are turned down.
use crate::image::{self, Image, Source, MAX_SIZE};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Component, Path};

const SECTOR: u64 = 512;
/// The most entries of a qcow2 image's first table, or of a VMDK grain directory: 32 MiB of it, as qemu allows.
const MAX_DIRECTORY: u64 = 4 << 20;
/// The largest VMDK descriptor, and the most parts it may list: 2 TiB in parts of 2 GiB is 1024.
const MAX_DESCRIPTOR: u64 = 1 << 20;
const MAX_EXTENTS: usize = 4096;
/// Left free on the volume that an image is copied to.
const KEEP_FREE: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Raw,
    Qcow2,
    Vmdk,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Raw => "raw",
            Format::Qcow2 => "qcow2",
            Format::Vmdk => "VMDK",
        }
    }
}

fn extension(path: &Path) -> String {
    path.extension().map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase())
}

/// Whether the file's name says it is another program's kind of disk.
pub fn named(path: &Path) -> bool {
    matches!(extension(path).as_str(), "qcow2" | "qcow" | "vmdk" | "vhd" | "vhdx" | "vdi")
}

/// What the first bytes of the file at `path` say it is, if it is a qcow2 or sparse VMDK whatever it is called.
pub fn looks_like(path: &Path) -> Option<Format> {
    let file = plain(path, true).ok()?;
    let mut magic = [0; 4];
    file.read_exact_at(&mut magic, 0).ok()?;
    match &magic {
        b"QFI\xfb" => Some(Format::Qcow2),
        b"KDMV" => Some(Format::Vmdk),
        _ => None,
    }
}

/// Turn down a file that is to be attached as a raw disk but holds another program's kind of image: a machine writing
/// to it as raw would destroy it. Told by what the file holds, whatever it is called. Anything that is not a readable
/// file is left for whatever opens it to complain about.
pub fn refuse_packed(path: &Path) -> io::Result<()> {
    use std::io::Read;
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path);
    let Ok(file) = file else { return Ok(()) };
    if !file.metadata()?.is_file() {
        return Ok(());
    }
    let mut head = Vec::new();
    file.take(32).read_to_end(&mut head)?;
    let import = "copy the disk out of it into one of notvm's with `notvm img import <image> <new disk.img>`";
    let raw = "make a raw copy first with `qemu-img convert -O raw`";
    let (what, instead) = if head.starts_with(b"QFI\xfb") {
        ("a qcow2 image", import)
    } else if head.starts_with(b"KDMV") || head.starts_with(b"# Disk DescriptorFile") {
        ("a VMDK image", import)
    } else if head.starts_with(crate::encrypted::MAGIC) {
        ("an encrypted notvm disk under another name", "name it to end in .nenc")
    } else if head.starts_with(b"COWD") {
        ("an ESXi snapshot disk", raw)
    } else if head.starts_with(b"conectix") || head.starts_with(b"vhdxfile") {
        ("a VHD or VHDX image", raw)
    } else {
        return Ok(());
    };
    Err(unsupported(format!(
        "{} is {what}, which cannot be used as a disk as it is (writing to it as a raw one would destroy it); {instead}",
        path.display()
    )))
}

fn bad(what: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, what.into())
}

fn unsupported(what: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, what.into())
}

/// Open a file to read, and hold it so that no machine writes to it meanwhile. Only a file: a pipe or a device would
/// have the copy wait for ever, or read what is not an image. `follow` says whether a link to one will do.
fn plain(path: &Path, follow: bool) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | if follow { 0 } else { libc::O_NOFOLLOW })
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => bad(format!("{} is a link, which is not followed", path.display())),
            _ => Error::new(e.kind(), format!("{}: {e}", path.display())),
        })?;
    if !file.metadata()?.is_file() {
        return Err(bad(format!("{} is not a file", path.display())));
    }
    file.try_lock_shared().map_err(|_| Error::other(format!("{} is in use by a machine", path.display())))?;
    Ok(file)
}

/// The bytes at `off`, all of which the file must have.
fn exactly(file: &File, off: u64, len: usize, what: &str) -> io::Result<Vec<u8>> {
    let mut buf = vec![0; len];
    file.read_exact_at(&mut buf, off).map_err(|e| match e.kind() {
        ErrorKind::UnexpectedEof => bad(format!("the image is cut short: {what} is missing")),
        _ => e,
    })?;
    Ok(buf)
}

/// Read what there is at `off`; what is past the end of the file is zeros.
fn padded(file: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        match file.read_at(&mut buf[done..], off + done as u64) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    buf[done..].fill(0);
    Ok(())
}

#[link(name = "compression")]
extern "C" {
    /// From macOS's libcompression. Writes at most `dst_size` bytes and returns how many, 0 if the input is bad.
    fn compression_decode_buffer(
        dst: *mut u8,
        dst_size: usize,
        src: *const u8,
        src_size: usize,
        scratch: *mut u8,
        algorithm: i32,
    ) -> usize;
}

/// Plain DEFLATE (RFC 1951), despite the name.
const COMPRESSION_ZLIB: i32 = 0x205;

/// Unpack a raw DEFLATE stream that may be followed by anything, and must hold at most `most` bytes. What it held.
fn inflate(input: &[u8], most: usize) -> io::Result<Vec<u8>> {
    // One byte more, to tell a stream that is too long from one that fits.
    let mut out = vec![0; most + 1];
    // SAFETY: both pointers go with their lengths, and the library allocates its own working space when given none.
    let n = unsafe {
        compression_decode_buffer(
            out.as_mut_ptr(),
            out.len(),
            input.as_ptr(),
            input.len(),
            std::ptr::null_mut(),
            COMPRESSION_ZLIB,
        )
    };
    if n == 0 || n > most {
        return Err(bad("the image has compressed data that does not unpack"));
    }
    out.truncate(n);
    Ok(out)
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // The most bytes that can be added before the sums have to be brought back down.
    for block in data.chunks(5552) {
        for &byte in block {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

/// A zlib stream (RFC 1950), which is DEFLATE with two bytes before and a checksum after.
fn unzlib(input: &[u8], most: usize) -> io::Result<Vec<u8>> {
    let damaged = || bad("the image has compressed data that does not unpack");
    let [method, flags, body @ .., a, b, c, d] = input else { return Err(damaged()) };
    if method & 0x0f != 8 || flags & 0x20 != 0 || u16::from_be_bytes([*method, *flags]) % 31 != 0 {
        return Err(damaged());
    }
    let out = inflate(body, most)?;
    if adler32(&out) != u32::from_be_bytes([*a, *b, *c, *d]) {
        return Err(damaged());
    }
    Ok(out)
}

/// The block last unpacked: a compressed block is often larger than what is read at once.
#[derive(Default)]
struct Unpacked {
    block: Option<u64>,
    data: Vec<u8>,
}

/// The last second-level table read.
#[derive(Default)]
struct Table {
    at: Option<u64>,
    entries: Vec<u64>,
}

/// Where a block of a qcow2 image or sparse VMDK is.
#[derive(Clone, Copy)]
enum Block {
    Zeros,
    At(u64),
    Packed { at: u64, len: u64 },
}

/// A disk kept as blocks found through two levels of tables: qcow2 and sparse VMDK.
struct Blocks {
    file: File,
    length: u64,
    size: u64,
    block: u64,
    /// Entries in each second-level table.
    per_table: u64,
    /// Where each second-level table is, in bytes; 0 for none.
    directory: Vec<u64>,
    kind: Kind,
    table: RefCell<Table>,
    unpacked: RefCell<Unpacked>,
}

#[derive(Clone, Copy)]
enum Kind {
    Qcow2 { version: u32 },
    Vmdk { zeroed: bool, packed: bool },
}

impl Blocks {
    fn entry_bytes(&self) -> u64 {
        match self.kind {
            Kind::Qcow2 { .. } => 8,
            Kind::Vmdk { .. } => 4,
        }
    }

    /// The entry for block `index` of the disk, read through its table; `None` if there is no table.
    fn entry(&self, index: u64) -> io::Result<Option<u64>> {
        let at = self.directory[(index / self.per_table) as usize];
        if at == 0 {
            return Ok(None);
        }
        let mut table = self.table.borrow_mut();
        if table.at != Some(at) {
            let bytes = exactly(&self.file, at, (self.per_table * self.entry_bytes()) as usize, "a table")?;
            table.entries = match self.kind {
                Kind::Qcow2 { .. } => bytes.as_chunks::<8>().0.iter().map(|&e| u64::from_be_bytes(e)).collect(),
                Kind::Vmdk { .. } => bytes.as_chunks::<4>().0.iter().map(|&e| u32::from_le_bytes(e).into()).collect(),
            };
            table.at = Some(at);
        }
        Ok(Some(table.entries[(index % self.per_table) as usize]))
    }

    fn find(&self, index: u64) -> io::Result<Block> {
        let Some(entry) = self.entry(index)? else { return Ok(Block::Zeros) };
        let outside = || bad("the image points past its own end");
        match self.kind {
            Kind::Qcow2 { version } => {
                if entry & 1 << 62 != 0 {
                    let bits = self.block.trailing_zeros();
                    let split = 62 - (bits - 8);
                    let at = entry & ((1 << split) - 1);
                    let sectors = ((entry >> split) & ((1 << (bits - 8)) - 1)) + 1;
                    if at == 0 || at >= self.length {
                        return Err(outside());
                    }
                    let len = (sectors * SECTOR - at % SECTOR).min(self.length - at);
                    return Ok(Block::Packed { at, len });
                }
                let at = entry & 0x00ff_ffff_ffff_fe00;
                if version >= 3 && entry & 1 != 0 || at == 0 {
                    return Ok(Block::Zeros);
                }
                if !at.is_multiple_of(self.block) {
                    return Err(bad("the image's table is damaged"));
                }
                if at >= self.length {
                    return Err(outside());
                }
                Ok(Block::At(at))
            }
            Kind::Vmdk { zeroed, packed } => {
                if entry == 0 || zeroed && entry == 1 {
                    return Ok(Block::Zeros);
                }
                let at = entry * SECTOR;
                if at >= self.length {
                    return Err(outside());
                }
                if !packed {
                    return Ok(Block::At(at));
                }
                // A marker: which sector of the disk this is, and how long what follows is.
                let marker = exactly(&self.file, at, 12, "a compressed block")?;
                let sector = u64::from_le_bytes(marker[..8].try_into().unwrap());
                let len = u64::from(u32::from_le_bytes(marker[8..].try_into().unwrap()));
                if sector != index * (self.block / SECTOR) || len == 0 || len > 2 * self.block {
                    return Err(bad("the image has a damaged compressed block"));
                }
                Ok(Block::Packed { at: at + 12, len })
            }
        }
    }

    fn read_block(&self, index: u64, within: u64, into: &mut [u8]) -> io::Result<()> {
        match self.find(index)? {
            Block::Zeros => into.fill(0),
            Block::At(at) => padded(&self.file, into, at + within)?,
            Block::Packed { at, len } => {
                let mut unpacked = self.unpacked.borrow_mut();
                if unpacked.block != Some(index) {
                    let input = exactly(&self.file, at, len as usize, "compressed data")?;
                    unpacked.data = match self.kind {
                        Kind::Qcow2 { .. } => inflate(&input, self.block as usize)?,
                        Kind::Vmdk { .. } => unzlib(&input, self.block as usize)?,
                    };
                    // All of the block, save that the last of a disk may stop where the disk does.
                    let whole = self.block.min(self.size - index * self.block);
                    if (unpacked.data.len() as u64) < whole {
                        return Err(bad("the image has a compressed block that is too short"));
                    }
                    unpacked.data.resize(self.block as usize, 0);
                    unpacked.block = Some(index);
                }
                into.copy_from_slice(&unpacked.data[within as usize..within as usize + into.len()]);
            }
        }
        Ok(())
    }

    fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        let mut done = 0;
        while done < buf.len() {
            let at = off + done as u64;
            let within = at % self.block;
            let n = ((buf.len() - done) as u64).min(self.block - within) as usize;
            self.read_block(at / self.block, within, &mut buf[done..done + n])?;
            done += n;
        }
        Ok(())
    }

    fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        let mut index = off / self.block;
        while index < self.size.div_ceil(self.block) {
            if self.directory[(index / self.per_table) as usize] == 0 {
                index = (index / self.per_table + 1) * self.per_table;
                continue;
            }
            let present = match (self.entry(index)?, self.kind) {
                (None, _) => false,
                (Some(e), Kind::Qcow2 { version }) => {
                    e & 1 << 62 != 0 || e & 0x00ff_ffff_ffff_fe00 != 0 && !(version >= 3 && e & 1 != 0)
                }
                (Some(e), Kind::Vmdk { zeroed, .. }) => e != 0 && !(zeroed && e == 1),
            };
            if present {
                return Ok(Some((index * self.block).max(off)));
            }
            index += 1;
        }
        Ok(None)
    }
}

fn qcow2(file: File) -> io::Result<Blocks> {
    let length = file.metadata()?.len();
    let h = exactly(&file, 0, 72, "the header")?;
    let u32_at = |h: &[u8], at: usize| u32::from_be_bytes(h[at..at + 4].try_into().unwrap());
    let u64_at = |h: &[u8], at: usize| u64::from_be_bytes(h[at..at + 8].try_into().unwrap());
    let version = u32_at(&h, 4);
    if !(2..=3).contains(&version) {
        return Err(unsupported(format!("qcow version {version} is not one notvm reads (2 and 3 are)")));
    }
    if u32_at(&h, 32) != 0 {
        return Err(unsupported(
            "the image is encrypted, which notvm does not read. Make a copy without encryption first: \
             qemu-img convert, with the image's password, to qcow2 or raw",
        ));
    }
    if u64_at(&h, 8) != 0 {
        return Err(unsupported(
            "the image keeps only its changes to another image (a backing file), which notvm does not follow. \
             Join them first: qemu-img convert -O qcow2 <image> <whole image>",
        ));
    }
    if version == 3 {
        let more = exactly(&file, 72, 33, "the header")?;
        let features = u64::from_be_bytes(more[..8].try_into().unwrap());
        let header_length = u32_at(&more, 28);
        // Bit 0 says the reference counts may be wrong, which reading does not use.
        if features & 1 << 1 != 0 {
            return Err(bad("the image says it is damaged; repair it with qemu-img check -r all"));
        }
        if features & 1 << 2 != 0 {
            return Err(unsupported("the image keeps its data in another file, which notvm does not read"));
        }
        if features & 1 << 3 != 0 || header_length > 104 && more[32] != 0 {
            return Err(unsupported(
                "the image is compressed with zstd, which notvm does not read. Convert it first: \
                 qemu-img convert -O qcow2 <image> <new image>",
            ));
        }
        if features & 1 << 4 != 0 {
            return Err(unsupported("the image uses subclusters (extended_l2), which notvm does not read"));
        }
        if features >> 5 != 0 {
            return Err(unsupported("the image uses a feature of qcow2 that notvm does not know"));
        }
    }
    let bits = u32_at(&h, 20);
    if !(9..=21).contains(&bits) {
        return Err(bad("the image's cluster size is not believable"));
    }
    let block = 1u64 << bits;
    let size = u64_at(&h, 24);
    if size == 0 || size > MAX_SIZE || !size.is_multiple_of(SECTOR) {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    let per_table = block / 8;
    let needed = size.div_ceil(block * per_table);
    if needed > MAX_DIRECTORY {
        return Err(unsupported("the image is too large for clusters as small as its own"));
    }
    let (entries, at) = (u64::from(u32_at(&h, 36)), u64_at(&h, 40));
    if entries < needed || at == 0 || !at.is_multiple_of(block) || at > length {
        return Err(bad("the image's first table is damaged"));
    }
    let bytes = exactly(&file, at, needed as usize * 8, "the first table")?;
    let directory = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&e| {
            let table = u64::from_be_bytes(e) & 0x00ff_ffff_ffff_fe00;
            let whole = table.is_multiple_of(block) && table.checked_add(block).is_some_and(|end| end <= length);
            (table == 0 || whole).then_some(table).ok_or_else(|| bad("the image's first table is damaged"))
        })
        .collect::<io::Result<Vec<u64>>>()?;
    Ok(Blocks {
        file,
        length,
        size,
        block,
        per_table,
        directory,
        kind: Kind::Qcow2 { version },
        table: RefCell::default(),
        unpacked: RefCell::default(),
    })
}

/// What a VMDK's descriptor says about the whole disk: turns down those that are not whole.
fn whole_and_clear(descriptor: &str) -> io::Result<()> {
    for line in descriptor.lines().map(str::trim) {
        if line.starts_with("encryption.") || line.starts_with("encryptionKey") {
            return Err(unsupported("the disk is encrypted; take the encryption off in VMware first"));
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        if key.eq_ignore_ascii_case("parentFileNameHint")
            || key.eq_ignore_ascii_case("parentCID") && !value.eq_ignore_ascii_case("ffffffff")
        {
            return Err(unsupported(
                "the disk keeps only the changes since a snapshot, not the whole disk. Delete the snapshots in the \
                 program that made it, or export the machine, and import that",
            ));
        }
    }
    Ok(())
}

/// A sparse VMDK: monolithic, stream-optimized, or one part of a split disk. A part has no descriptor of its own, and
/// is read only when a descriptor lists it (`listed`).
fn sparse(file: File, listed: bool) -> io::Result<Blocks> {
    let length = file.metadata()?.len();
    let mut h = exactly(&file, 0, SECTOR as usize, "the header")?;
    let u32_at = |h: &[u8], at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
    let u64_at = |h: &[u8], at: usize| u64::from_le_bytes(h[at..at + 8].try_into().unwrap());
    if &h[..4] != b"KDMV" {
        return Err(bad("not a sparse VMDK"));
    }
    // Stream-optimized images are written in one pass, and say where the directory is only at their end.
    if u64_at(&h, 56) == u64::MAX {
        let at = length.checked_sub(3 * SECTOR).ok_or_else(|| bad("the image is cut short: it has no footer"))?;
        let footer = exactly(&file, at, 2 * SECTOR as usize, "the footer")?;
        let (marker, header) = footer.split_at(SECTOR as usize);
        if u32_at(marker, 8) != 0
            || u32_at(marker, 12) != 3
            || &header[..4] != b"KDMV"
            || u64_at(header, 56) == u64::MAX
        {
            return Err(bad("the image is cut short: it has no footer"));
        }
        h = header.to_vec();
    }
    let version = u32_at(&h, 4);
    if !(1..=3).contains(&version) {
        return Err(unsupported(format!("sparse VMDK version {version} is not one notvm reads")));
    }
    let flags = u32_at(&h, 8);
    if flags & 1 != 0 && &h[73..77] != b"\n \r\n" {
        return Err(bad("the image was damaged in transfer (its line endings were changed)"));
    }
    let packed = flags & 1 << 16 != 0;
    let algorithm = u16::from_le_bytes([h[77], h[78]]);
    if packed && (algorithm != 1 || flags & 1 << 17 == 0) || !packed && algorithm != 0 {
        return Err(unsupported("the image is compressed in a way notvm does not read"));
    }
    let (capacity, grain) = (u64_at(&h, 12), u64_at(&h, 20));
    let per_table = u64::from(u32_at(&h, 44));
    if capacity == 0 || capacity > MAX_SIZE / SECTOR {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    if !grain.is_power_of_two() || grain > 4096 || per_table == 0 || per_table > 512 {
        return Err(bad("the image's layout is not believable"));
    }
    let needed = capacity.div_ceil(grain * per_table);
    if needed > MAX_DIRECTORY {
        return Err(unsupported("the image is too large for grains as small as its own"));
    }
    let (descriptor_at, descriptor_sectors) = (u64_at(&h, 28), u64_at(&h, 36));
    if descriptor_at != 0 && descriptor_sectors != 0 {
        if descriptor_sectors > MAX_DESCRIPTOR / SECTOR || descriptor_at > length / SECTOR {
            return Err(bad("the image's descriptor is damaged"));
        }
        let mut text = vec![0; (descriptor_sectors * SECTOR) as usize];
        padded(&file, &mut text, descriptor_at * SECTOR)?;
        let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        whole_and_clear(&String::from_utf8_lossy(&text[..end]))?;
    } else if !listed {
        return Err(unsupported(
            "this is one part of a split disk. Choose the .vmdk file that lists the parts, usually the one without \
             a number in its name",
        ));
    }
    let gd = u64_at(&h, 56);
    if gd == 0 || gd > length / SECTOR {
        return Err(bad("the image's grain directory is damaged"));
    }
    let bytes = exactly(&file, gd * SECTOR, needed as usize * 4, "the grain directory")?;
    let directory = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&e| {
            let table = u64::from(u32::from_le_bytes(e)) * SECTOR;
            let whole = table + per_table * 4 <= length;
            (table == 0 || whole).then_some(table).ok_or_else(|| bad("the image's grain directory is damaged"))
        })
        .collect::<io::Result<Vec<u64>>>()?;
    Ok(Blocks {
        file,
        length,
        size: capacity * SECTOR,
        block: grain * SECTOR,
        per_table,
        directory,
        kind: Kind::Vmdk { zeroed: flags & 1 << 2 != 0, packed },
        table: RefCell::default(),
        unpacked: RefCell::default(),
    })
}

enum Part {
    Zeros,
    /// From this byte of the file on.
    Flat(File, u64),
    Sparse(Box<Blocks>),
}

/// A stretch of a VMDK disk, as its descriptor lists them.
struct Extent {
    start: u64,
    len: u64,
    part: Part,
}

/// A part's name may only be that of a `.vmdk` file in the descriptor's own directory: a descriptor that came from
/// someone else could otherwise copy any file of the Mac into the disk.
fn part_name(name: &str) -> io::Result<&str> {
    let mut components = Path::new(name).components();
    let single = matches!((components.next(), components.next()), (Some(Component::Normal(c)), None) if c == name);
    if !single || name.contains(['\\', '\0']) || extension(Path::new(name)) != "vmdk" {
        return Err(bad(format!(
            "the disk lists a part, {name:?}, which is not a .vmdk file beside it; only such parts are read"
        )));
    }
    Ok(name)
}

/// A split disk has a file open for every part, and the usual limit, 256, is soon reached.
fn allow_many_files() {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the structure is the one both calls take.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            limit.rlim_cur = limit.rlim_cur.max(limit.rlim_max.min(MAX_EXTENTS as u64 + 64));
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

/// The disk a descriptor file lists the parts of.
fn descriptor(file: &File, path: &Path) -> io::Result<Vec<Extent>> {
    let length = file.metadata()?.len();
    if length > MAX_DESCRIPTOR {
        return Err(bad("the VMDK descriptor is too large to be one"));
    }
    let text = exactly(file, 0, length as usize, "the descriptor")?;
    let text = String::from_utf8_lossy(&text);
    whole_and_clear(&text)?;
    let directory = path.parent().unwrap_or(Path::new(""));
    let damaged = |line: &str| bad(format!("the VMDK descriptor has a line notvm cannot read: {line:?}"));
    allow_many_files();
    let mut extents = Vec::new();
    let mut start = 0u64;
    // Of all the parts together, so that many cannot take up more memory than one.
    let mut directories = 0;
    for line in text.lines().map(str::trim) {
        let Some((access, rest)) = line.split_once(char::is_whitespace) else { continue };
        if !matches!(access, "RW" | "RDONLY" | "NOACCESS") {
            continue;
        }
        if access == "NOACCESS" || extents.len() >= MAX_EXTENTS {
            return Err(unsupported("the VMDK descriptor lists parts notvm does not read"));
        }
        let (sectors, rest) = rest.trim_start().split_once(char::is_whitespace).ok_or_else(|| damaged(line))?;
        let rest = rest.trim_start();
        let (kind, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let sectors: u64 = sectors.parse().map_err(|_| damaged(line))?;
        let len = sectors.checked_mul(SECTOR).filter(|&n| n > 0 && n <= MAX_SIZE - start);
        let len = len.ok_or_else(|| bad("the disk's size is not believable (up to 2 TiB is read)"))?;
        // The name is in quotes, and may have spaces; an offset may follow.
        let open = |rest: &str| -> io::Result<(File, u64)> {
            let (name, after) =
                rest.trim_start().strip_prefix('"').and_then(|r| r.split_once('"')).ok_or_else(|| damaged(line))?;
            let after = after.trim();
            let offset: u64 = if after.is_empty() { 0 } else { after.parse().map_err(|_| damaged(line))? };
            Ok((plain(&directory.join(part_name(name)?), false)?, offset))
        };
        let part = match kind {
            "ZERO" => Part::Zeros,
            "FLAT" | "VMFS" => {
                let (file, offset) = open(rest)?;
                let have = file.metadata()?.len();
                let from = offset.checked_mul(SECTOR).filter(|&from| from <= have && len <= have - from);
                let from = from.ok_or_else(|| bad("a part of the disk is shorter than the descriptor says"))?;
                Part::Flat(file, from)
            }
            "SPARSE" => {
                let (file, _) = open(rest)?;
                let blocks = sparse(file, true)?;
                if blocks.size != len {
                    return Err(bad("a part of the disk is not the size the descriptor says"));
                }
                directories += blocks.directory.len() as u64;
                if directories > MAX_DIRECTORY || matches!(blocks.kind, Kind::Vmdk { packed: true, .. }) {
                    return Err(unsupported("the VMDK descriptor lists parts notvm does not read"));
                }
                Part::Sparse(Box::new(blocks))
            }
            other => return Err(unsupported(format!("notvm does not read VMDK parts of the kind {other:?}"))),
        };
        extents.push(Extent { start, len, part });
        start += len;
    }
    if extents.is_empty() {
        return Err(bad("the VMDK descriptor lists no parts"));
    }
    Ok(extents)
}

enum Reader {
    Raw(Image),
    Qcow2(Box<Blocks>),
    Vmdk(Vec<Extent>),
}

/// A disk image opened to be copied.
pub struct Foreign {
    reader: Reader,
    size: u64,
}

impl Foreign {
    pub fn open(path: &Path) -> io::Result<Foreign> {
        let ending = extension(path);
        if ending == image::EXTENSION {
            return Err(bad("this is already a notvm disk image; `notvm img convert` copies it"));
        }
        // The file that was chosen may be a link to the image.
        let file = plain(path, true)?;
        let mut head = [0; 64];
        padded(&file, &mut head, 0)?;
        let whole = |blocks: Blocks| {
            let size = blocks.size;
            (Box::new(blocks), size)
        };
        let (reader, size) = if head.starts_with(b"QFI\xfb") {
            let (blocks, size) = whole(qcow2(file)?);
            (Reader::Qcow2(blocks), size)
        } else if head.starts_with(b"KDMV") {
            let blocks = sparse(file, false)?;
            let size = blocks.size;
            (Reader::Vmdk(vec![Extent { start: 0, len: size, part: Part::Sparse(Box::new(blocks)) }]), size)
        } else if head.starts_with(b"COWD") {
            return Err(unsupported("this is an ESXi snapshot disk (COWD), which notvm does not read"));
        } else if head.starts_with(b"conectix") || head.starts_with(b"vhdxfile") {
            return Err(unsupported("VHD and VHDX disks are not read; convert it first: qemu-img convert -O raw"));
        } else if ending == "vmdk" && head.starts_with(b"# Disk DescriptorFile") {
            // Only by its name: the text of a raw disk must never have other files read.
            let extents = descriptor(&file, path)?;
            let size = extents.iter().map(|e| e.len).sum();
            (Reader::Vmdk(extents), size)
        } else if matches!(ending.as_str(), "img" | "raw" | "") {
            let size = file.metadata()?.len();
            if size == 0 || size > MAX_SIZE {
                return Err(bad("the file is not the size of a disk"));
            }
            (Reader::Raw(Image::Raw(file)), size)
        } else {
            return Err(unsupported(format!("{} is not a qcow2, VMDK or raw disk image", path.display())));
        };
        Ok(Foreign { reader, size })
    }

    pub fn format(&self) -> Format {
        match self.reader {
            Reader::Raw(_) => Format::Raw,
            Reader::Qcow2(_) => Format::Qcow2,
            Reader::Vmdk(_) => Format::Vmdk,
        }
    }

    /// The size of the disk this holds.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Copy the disk into a new image at `to`, raw or `.ndisk` by its name; a new `.ndisk` is at least `size` bytes.
    pub fn copy_to(&self, to: &Path, size: u64) -> io::Result<()> {
        self.copy_locked(to, size, None)
    }

    /// [`Foreign::copy_to`], into an encrypted disk if `lock` is given.
    pub fn copy_locked(&self, to: &Path, size: u64, lock: Option<image::Lock>) -> io::Result<()> {
        if named(to) {
            return Err(bad("notvm writes raw disks (.img, .raw) and .ndisk, not this kind"));
        }
        image::write_new(self, to, size, KEEP_FREE, lock)
    }
}

impl Source for Foreign {
    fn size(&self) -> io::Result<u64> {
        Ok(self.size)
    }

    fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        match &self.reader {
            Reader::Raw(image) => image.next_data(off),
            Reader::Qcow2(blocks) => blocks.next_data(off),
            Reader::Vmdk(extents) => {
                for extent in extents.iter().filter(|e| e.start + e.len > off) {
                    let within = off.saturating_sub(extent.start);
                    let found = match &extent.part {
                        Part::Zeros => None,
                        Part::Flat(file, from) => {
                            image::next_in_file(file, from + within)?.map(|at| at - from).filter(|&at| at < extent.len)
                        }
                        Part::Sparse(blocks) => blocks.next_data(within)?.filter(|&at| at < extent.len),
                    };
                    if let Some(at) = found {
                        return Ok(Some(extent.start + at));
                    }
                }
                Ok(None)
            }
        }
    }

    fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        if off.checked_add(buf.len() as u64).is_none_or(|end| end > self.size) {
            return Err(Error::new(ErrorKind::InvalidInput, "past the end of the disk"));
        }
        match &self.reader {
            Reader::Raw(image) => image.read(buf, off),
            Reader::Qcow2(blocks) => blocks.read(buf, off),
            Reader::Vmdk(extents) => {
                let mut done = 0;
                let first = extents.partition_point(|e| e.start + e.len <= off);
                for extent in &extents[first..] {
                    if done == buf.len() {
                        break;
                    }
                    let within = off + done as u64 - extent.start;
                    let n = ((buf.len() - done) as u64).min(extent.len - within) as usize;
                    let into = &mut buf[done..done + n];
                    match &extent.part {
                        Part::Zeros => into.fill(0),
                        Part::Flat(file, from) => padded(file, into, from + within)?,
                        Part::Sparse(blocks) => blocks.read(into, within)?,
                    }
                    done += n;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests;
mod zstd;

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn another_programs_image_is_not_taken_as_a_raw_disk_whatever_it_is_called() {
        let dir = std::env::temp_dir().join(format!("notvm-refuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, head) in [
            ("a.img", &b"QFI\xfb\0\0\0\x03"[..]),
            ("b.raw", b"KDMV\x01\0\0\0"),
            ("c.img", b"# Disk DescriptorFile\nversion=1\n"),
            ("d", b"COWD"),
            ("e.img", b"conectix"),
            ("f.img", b"vhdxfile"),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, head).unwrap();
            let said = refuse_packed(&path).expect_err(name).to_string();
            assert!(said.contains("cannot be used as a disk"), "{said}");
            assert!(said.contains("notvm img import") || said.contains("qemu-img convert"), "{said}");
            assert_eq!(std::fs::read(&path).unwrap(), head, "{name} was changed");
        }
        for (name, head) in [("empty.img", &b""[..]), ("short.img", b"QF"), ("zeros.img", &[0; 4096])] {
            std::fs::write(dir.join(name), head).unwrap();
            refuse_packed(&dir.join(name)).unwrap();
        }
        // Left to whatever opens them: nothing there, and not a file.
        refuse_packed(&dir.join("nothing")).unwrap();
        refuse_packed(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
