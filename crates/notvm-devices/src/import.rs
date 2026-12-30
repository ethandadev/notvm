//! Reading other programs' disk images, qcow2, VMDK, VDI, VHD and VHDX, to copy them into notvm's own (a raw file or `.ndisk`). Only
//! ever read: a machine never runs on one.
//!
//! These files come from anywhere, so every size, offset and table is checked before it is used. Nothing they say may
//! have another file of the Mac read, save the parts of a split VMDK and the images that others sit on (a qcow2
//! backing file, the parent of a VMDK snapshot or of a differencing VHD or VHDX), which have to be in the folder of the image that was chosen, or in a
//! folder below it: a name that goes up with `..`, starts at the root, or is a link is turned down, as is a chain
//! that comes back to an image it has read or is more than [`MAX_CHAIN`] images long. Encrypted images are turned down.
use crate::image::{self, Image, Source, MAX_SIZE};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

const SECTOR: u64 = 512;
/// The most entries of a qcow2 image's first table, or of a VMDK grain directory: 32 MiB of it, as qemu allows.
const MAX_DIRECTORY: u64 = 4 << 20;
/// The largest VMDK descriptor, and the most parts it may list: 2 TiB in parts of 2 GiB is 1024.
const MAX_DESCRIPTOR: u64 = 1 << 20;
const MAX_EXTENTS: usize = 4096;
/// The most images in a chain of an image and the ones it sits on: a qcow2 image reads through its backing file
/// for what it does not hold itself, and so on. A real chain is a few images long; each is held open.
pub const MAX_CHAIN: usize = 16;
/// Left free on the volume that an image is copied to.
const KEEP_FREE: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Raw,
    Qcow2,
    Vmdk,
    Vdi,
    Vhd,
    Vhdx,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Raw => "raw",
            Format::Qcow2 => "qcow2",
            Format::Vmdk => "VMDK",
            Format::Vdi => "VDI",
            Format::Vhd => "VHD",
            Format::Vhdx => "VHDX",
        }
    }
}

fn extension(path: &Path) -> String {
    path.extension().map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase())
}

/// As much of a file's start as it takes to know what it is.
const HEAD: usize = 68;

fn is_vdi(head: &[u8]) -> bool {
    head.get(64..68) == Some(&vdi::SIGNATURE) && head.starts_with(b"<<<")
}

/// Whether the file's name says it is another program's kind of disk.
pub fn named(path: &Path) -> bool {
    matches!(extension(path).as_str(), "qcow2" | "qcow" | "vmdk" | "vhd" | "vhdx" | "vdi")
}

/// What the first bytes of the file at `path` say it is, if it is a qcow2 or sparse VMDK whatever it is called.
pub fn looks_like(path: &Path) -> Option<Format> {
    let file = plain(path, true).ok()?;
    let mut head = [0; HEAD];
    padded(&file, &mut head, 0).ok()?;
    match &head[..4] {
        b"QFI\xfb" => Some(Format::Qcow2),
        b"KDMV" => Some(Format::Vmdk),
        _ if is_vdi(&head) => Some(Format::Vdi),
        // A fixed one has its mark only at its end, and is the disk itself before it.
        _ if head.starts_with(vhd::MAGIC) => Some(Format::Vhd),
        _ if head.starts_with(vhdx::MAGIC) => Some(Format::Vhdx),
        _ => None,
    }
}

/// Turn down a file that is to be attached as a raw disk but holds another program's kind of image: a machine writing
/// to it as raw would destroy it. Told by what the file holds, whatever it is called. Anything that is not a readable
/// file is left for whatever opens it to complain about.
///
/// This is for a file that has just been chosen; one that a machine is set to start with goes through
/// [`refuse_at_start`].
pub fn refuse_packed(path: &Path) -> io::Result<()> {
    refuse(path, true)
}

/// The same for a disk that a machine is started with. One that has been run from goes on as it did in 1.5.0 and
/// before, which took a disk as raw unless its first bytes said otherwise: refusing it now would stop a machine that
/// works. `main` is the machine's first disk, by which a second one and a USB drive go, as nothing is kept beside
/// those. `nvram` is where that keeps its variables if not beside it (`--nvram`): a file there is of a run too.
/// `keeps_nothing`: this start would leave nothing beside the disk that shows a run, so it cannot be told
/// whether it has had one. The line to print, where the disk is let through and that is to be said.
pub fn refuse_at_start(
    path: &Path,
    main: Option<&Path>,
    nvram: Option<&Path>,
    keeps_nothing: bool,
) -> io::Result<Option<String>> {
    refuse(path, false)?;
    let Err(e) = refuse(path, true) else { return Ok(None) };
    let ran = |disk: &Path| has_run(disk) || main == Some(disk) && nvram.is_some_and(|file| file.exists());
    if ran(path) {
        return Ok(None);
    }
    if keeps_nothing || main.is_some_and(|main| main != path && ran(main)) {
        return Ok(Some(format!(
            "[notvm] {} ends like a fixed VHD or is named as another program's image; it is used as a raw disk",
            path.display()
        )));
    }
    // The app knows the sentence by these words, and says what to do there in its place.
    Err(if main == Some(path) { io::Error::new(e.kind(), format!("{e}, and start from that copy")) } else { e })
}

/// Whether a machine has run from the disk, by what that leaves beside it. An `.identity` does not say so: a new disk
/// has one before it has run.
fn has_run(disk: &Path) -> bool {
    ["nvram", "tpm", "suspend", "snapshots"].iter().any(|kind| {
        let mut name = disk.as_os_str().to_owned();
        name.push(".");
        name.push(kind);
        std::fs::symlink_metadata(&name).is_ok()
    })
}

fn refuse(path: &Path, chosen: bool) -> io::Result<()> {
    use std::io::Read;
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path);
    let Ok(file) = file else { return Ok(()) };
    if !file.metadata()?.is_file() {
        return Ok(());
    }
    let mut head = Vec::new();
    (&file).take(HEAD as u64).read_to_end(&mut head)?;
    let import = "copy the disk out of it into one of notvm's with `notvm img import <image> <new disk.img>`";
    let (what, instead) = if head.starts_with(b"QFI\xfb") {
        ("a qcow2 image", import)
    } else if head.starts_with(b"KDMV") || head.starts_with(b"# Disk DescriptorFile") {
        ("a VMDK image", import)
    } else if is_vdi(&head) {
        ("a VDI image", import)
    } else if head.starts_with(crate::encrypted::MAGIC) {
        ("an encrypted notvm disk under another name", "name it to end in .nenc")
    } else if head.starts_with(cowd::MAGIC) {
        ("an ESXi snapshot disk", import)
    } else if head.starts_with(vhd::MAGIC) {
        ("a VHD image", import)
    } else if head.starts_with(vhdx::MAGIC) {
        ("a VHDX image", import)
    } else if !chosen {
        return Ok(());
    } else if vhd::footed(&file)? {
        // A fixed one begins with the disk itself.
        ("a VHD image", import)
    } else if flat_part(path) {
        ("the part of a VMDK image that holds the disk", import)
    } else if named(path) {
        (
            "named as another program's disk image",
            "if it is a raw disk, name it to end in .img; if not, copy the disk out of it into one of notvm's with \
             `notvm img import <image> <new disk.img>`",
        )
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

/// Whether the file is called as the part of a VMDK image is that holds the disk as it is, beside the .vmdk that
/// names it.
fn flat_part(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().to_ascii_lowercase().ends_with("-flat.vmdk"))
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
        // A place past what a file's offset can be is refused as an argument, not found missing.
        ErrorKind::UnexpectedEof | ErrorKind::InvalidInput => bad(format!("the image is cut short: {what} is missing")),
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
    /// Reads as zeros, whatever the image under it holds.
    Zeros,
    /// Not in this image: it is what the image under it holds, or zeros if there is none.
    Unallocated,
    At(u64),
    Packed {
        at: u64,
        len: u64,
    },
    /// Cut into 32 subclusters (qcow2's `extended_l2`), of which the low half of `map` says which are at `at`, and the
    /// high half which read as zeros; the others are the image's under this one.
    Split {
        at: u64,
        map: u64,
    },
}

/// The subclusters of a cluster with extended entries.
const SUBCLUSTERS: u64 = 32;

/// A disk kept as blocks found through two levels of tables: qcow2 and sparse VMDK.
struct Blocks {
    file: File,
    /// The other file the clusters are in, if a qcow2 image keeps them in one (`data_file`).
    data: Option<File>,
    /// How long the file with the clusters is.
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
    /// The disk this one sits on: what it does not hold itself is read from there, from `base` on.
    parent: Option<Rc<Foreign>>,
    base: u64,
}

#[derive(Clone, Copy)]
enum Kind {
    Qcow2 { version: u32, zstd: bool, split: bool },
    Vmdk { zeroed: bool, packed: bool },
}

impl Blocks {
    fn clusters(&self) -> &File {
        self.data.as_ref().unwrap_or(&self.file)
    }

    fn entry_bytes(&self) -> u64 {
        match self.kind {
            Kind::Qcow2 { split: false, .. } => 8,
            Kind::Qcow2 { split: true, .. } => 16,
            Kind::Vmdk { .. } => 4,
        }
    }

    /// The entry for block `index` of the disk, read through its table; `None` if there is no table.
    fn entry(&self, index: u64) -> io::Result<Option<(u64, u64)>> {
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
        // An extended entry is two words: the usual one, and the map of its subclusters.
        let words = (self.entry_bytes() / 8).max(1) as usize;
        let at = (index % self.per_table) as usize * words;
        Ok(Some((table.entries[at], if words == 2 { table.entries[at + 1] } else { 0 })))
    }

    fn find(&self, index: u64) -> io::Result<Block> {
        let Some((entry, map)) = self.entry(index)? else { return Ok(Block::Unallocated) };
        let outside = || bad("the image points past its own end");
        match self.kind {
            Kind::Qcow2 { version, split, .. } => {
                if entry & 1 << 62 != 0 {
                    if self.data.is_some() {
                        return Err(bad("the image's table is damaged"));
                    }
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
                // In another file, the first byte is a place like any other: the top bit says a cluster is there.
                let nowhere = at == 0 && !(self.data.is_some() && entry & 1 << 63 != 0);
                if !split && version >= 3 && entry & 1 != 0 {
                    return Ok(Block::Zeros);
                }
                if split {
                    let (there, zeros) = (map & 0xffff_ffff, map >> 32);
                    if there & zeros != 0 || there != 0 && nowhere {
                        return Err(bad("the image's table is damaged"));
                    }
                    if there == 0 {
                        return Ok(if map == 0 { Block::Unallocated } else { Block::Split { at: 0, map } });
                    }
                } else if nowhere {
                    return Ok(Block::Unallocated);
                }
                if !at.is_multiple_of(self.block) {
                    return Err(bad("the image's table is damaged"));
                }
                if at >= self.length {
                    return Err(outside());
                }
                Ok(if split { Block::Split { at, map } } else { Block::At(at) })
            }
            Kind::Vmdk { zeroed, packed } => {
                if zeroed && entry == 1 {
                    return Ok(Block::Zeros);
                }
                if entry == 0 {
                    return Ok(Block::Unallocated);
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
            Block::Unallocated => self.read_parent(into, index * self.block + within)?,
            Block::At(at) => padded(self.clusters(), into, at + within)?,
            Block::Split { at, map } => {
                let sub = self.block / SUBCLUSTERS;
                let mut done = 0;
                while done < into.len() {
                    let here = within + done as u64;
                    let n = ((into.len() - done) as u64).min(sub - here % sub) as usize;
                    let into = &mut into[done..done + n];
                    let bit = here / sub;
                    if map & 1 << bit != 0 {
                        padded(self.clusters(), into, at + here)?;
                    } else if map & 1 << (bit + SUBCLUSTERS) != 0 {
                        into.fill(0);
                    } else {
                        self.read_parent(into, index * self.block + here)?;
                    }
                    done += n;
                }
            }
            Block::Packed { at, len } => {
                let mut unpacked = self.unpacked.borrow_mut();
                if unpacked.block != Some(index) {
                    let input = exactly(&self.file, at, len as usize, "compressed data")?;
                    unpacked.data = match self.kind {
                        Kind::Qcow2 { zstd: true, .. } => zstd::decode(&input, self.block as usize).map_err(|why| {
                            bad(format!("the image has compressed data that does not unpack ({why})"))
                        })?,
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

    /// What the disk under this one holds at `at` of this one's own; zeros past its end, or if there is none.
    fn read_parent(&self, into: &mut [u8], at: u64) -> io::Result<()> {
        let Some(parent) = &self.parent else {
            into.fill(0);
            return Ok(());
        };
        let at = self.base + at;
        let have = parent.size.saturating_sub(at).min(into.len() as u64) as usize;
        if have > 0 {
            parent.read(&mut into[..have], at)?;
        }
        into[have..].fill(0);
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

    /// The first place from `off` on where this image or the ones under it hold something.
    fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        let own = self.own_next_data(off)?;
        let Some(parent) = &self.parent else { return Ok(own) };
        let from = self.base + off;
        let under = if from >= parent.size { None } else { parent.next_data(from)? };
        let under = under.map(|at| at.saturating_sub(self.base)).filter(|&at| at < self.size);
        Ok(match (own, under) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        })
    }

    /// [`Blocks::next_data`] for what this image holds itself.
    fn own_next_data(&self, off: u64) -> io::Result<Option<u64>> {
        let mut index = off / self.block;
        while index < self.size.div_ceil(self.block) {
            if self.directory[(index / self.per_table) as usize] == 0 {
                index = (index / self.per_table + 1) * self.per_table;
                continue;
            }
            let present = match (self.entry(index)?, self.kind) {
                (None, _) => false,
                (Some((e, map)), Kind::Qcow2 { split: true, .. }) => e & 1 << 62 != 0 || map & 0xffff_ffff != 0,
                (Some((e, _)), Kind::Qcow2 { version, .. }) => {
                    let there = e & 0x00ff_ffff_ffff_fe00 != 0 || self.data.is_some() && e & 1 << 63 != 0;
                    e & 1 << 62 != 0 || there && !(version >= 3 && e & 1 != 0)
                }
                (Some((e, _)), Kind::Vmdk { zeroed, .. }) => e != 0 && !(zeroed && e == 1),
            };
            if present {
                return Ok(Some((index * self.block).max(off)));
            }
            index += 1;
        }
        Ok(None)
    }
}

/// Where the chain of images that is being read has been: the folder it must stay in, and the files it is made of.
struct Chain {
    /// The folder of the image that was chosen, as the system names it (links resolved).
    root: PathBuf,
    /// The device and number of each file, to know one that is met again.
    seen: Vec<(u64, u64)>,
    /// The files that were read besides the one that was chosen.
    others: Vec<PathBuf>,
    /// Set where no other file may be read.
    alone: bool,
}

impl Chain {
    fn new(path: &Path) -> io::Result<Chain> {
        let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let root = folder.canonicalize().map_err(|e| Error::new(e.kind(), format!("{}: {e}", folder.display())))?;
        Ok(Chain { root, seen: Vec::new(), others: Vec::new(), alone: false })
    }

    /// Note that `path` is read besides the image that was chosen.
    fn also(&mut self, path: &Path) -> io::Result<()> {
        if self.alone {
            return Err(unsupported(format!(
                "the image reads another file, {}, and is to be read by itself",
                path.display()
            )));
        }
        if !self.others.iter().any(|other| other == path) {
            self.others.push(path.to_path_buf());
        }
        Ok(())
    }

    /// Note that `file` is part of the chain; an error if it is already, or the chain is too long.
    fn enter(&mut self, file: &File, path: &Path) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        let id = (meta.dev(), meta.ino());
        if self.seen.contains(&id) {
            return Err(bad(format!("{} is part of a chain of images that comes back to it", path.display())));
        }
        if self.seen.len() >= MAX_CHAIN {
            return Err(unsupported(format!(
                "the images sit on one another more than {MAX_CHAIN} deep (at {}), which is not read",
                path.display()
            )));
        }
        if !self.seen.is_empty() {
            self.also(path)?;
        }
        self.seen.push(id);
        Ok(())
    }

    /// Where the image that `name` says another sits on is, if the name is one that is read: a file in the folder of
    /// the chosen image or below it, named by a relative path from the folder of the image that gives it.
    fn parent_path(&self, from: &Path, name: &str) -> io::Result<PathBuf> {
        self.named_by(from, name, "sits on another one")
    }

    /// [`Chain::parent_path`] for the file a qcow2 image keeps its clusters in.
    fn other_file(&self, from: &Path, name: &str) -> io::Result<PathBuf> {
        self.named_by(from, name, "keeps its data in another file")
    }

    fn named_by(&self, from: &Path, name: &str, does: &str) -> io::Result<PathBuf> {
        let refuse = |why: &str| {
            unsupported(format!(
                "the image {does}, {name:?}, which notvm does not read because {why}. Only a file in the same \
                 folder (or below it) is followed; put the images together, or join them first with qemu-img convert"
            ))
        };
        if name.is_empty() || name.contains('\\') || name.contains(char::is_control) {
            return Err(refuse("its name is not one"));
        }
        if name.contains(':') {
            return Err(refuse("its name is a protocol or a device, not a file"));
        }
        let path = Path::new(name);
        if path.is_absolute() {
            return Err(refuse("its name starts at the root of the disk"));
        }
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(refuse("its name leaves the folder (with .. or .)"));
        }
        let joined = from.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join(path);
        // A folder that is a link may lead out; so what it comes to has to be in the folder.
        let whole = joined.parent().unwrap_or(&joined).canonicalize();
        match whole {
            Ok(folder) if folder.starts_with(&self.root) => Ok(joined),
            Ok(_) => Err(refuse("it is in a folder that is a link to somewhere else")),
            Err(e) => Err(Error::new(e.kind(), format!("{}: {e}", joined.display()))),
        }
    }
}

/// What the image that is opened is to be: from its name and what it holds (the one that was chosen), or as the
/// image that sits on it says (what it is to be, or nothing, in which case its content says).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Chosen,
    Anything,
    Raw,
    Qcow2,
    Vmdk,
    Vhd,
    Vhdx,
}

const BACKING_FORMAT: u32 = 0xe279_2aca;
const DATA_FILE: u32 = 0x4441_5441;

/// What the extension of a kind in a qcow2 header holds. The extensions follow the header's fields, in its cluster.
fn extension_of(file: &File, want: u32, from: u64, end: u64) -> io::Result<Option<Vec<u8>>> {
    if from + 8 > end {
        return Ok(None);
    }
    let region = exactly(file, from, (end - from) as usize, "the header")?;
    let mut at = 0usize;
    while at + 8 <= region.len() {
        let kind = u32::from_be_bytes(region[at..at + 4].try_into().unwrap());
        let len = u32::from_be_bytes(region[at + 4..at + 8].try_into().unwrap()) as usize;
        if kind == 0 {
            break;
        }
        let Some(data) = region.get(at + 8..).and_then(|rest| rest.get(..len)) else {
            return Err(bad("the image's header is damaged"));
        };
        if kind == want {
            return Ok(Some(data.to_vec()));
        }
        at += 8 + len.next_multiple_of(8);
    }
    Ok(None)
}

/// The name of the image a qcow2 image sits on, and the format it says that has, if it has one.
fn qcow2_backing(
    file: &File,
    h: &[u8],
    length: u64,
    block: u64,
    extensions_at: u64,
) -> io::Result<Option<(String, Expect)>> {
    let u32_at = |h: &[u8], at: usize| u32::from_be_bytes(h[at..at + 4].try_into().unwrap());
    let u64_at = |h: &[u8], at: usize| u64::from_be_bytes(h[at..at + 8].try_into().unwrap());
    let (offset, size) = (u64_at(h, 8), u64::from(u32_at(h, 16)));
    if offset == 0 {
        return Ok(None);
    }
    // In the first cluster, after the header, and no longer than a name can be.
    if size == 0 || size > 1023 || offset < 72 || offset + size > block.min(length) {
        return Err(bad("the image's backing file name is damaged"));
    }
    let name = exactly(file, offset, size as usize, "the backing file's name")?;
    let name = String::from_utf8(name).map_err(|_| bad("the image's backing file name is damaged"))?;
    // The format is in an extension of the header.
    let format = match extension_of(file, BACKING_FORMAT, extensions_at, block.min(length))?.as_deref() {
        None => Expect::Anything,
        Some(b"raw") => Expect::Raw,
        Some(b"qcow2") => Expect::Qcow2,
        Some(b"vmdk") => Expect::Vmdk,
        Some(other) => {
            return Err(unsupported(format!(
                "the image sits on one of the format {:?}, which notvm does not read (qcow2, VMDK and raw are)",
                String::from_utf8_lossy(other)
            )))
        }
    };
    Ok(Some((name, format)))
}

fn qcow2(file: File, path: &Path, chain: &mut Chain) -> io::Result<Blocks> {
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
    let (mut zstd, mut split, mut apart) = (false, false, false);
    let mut extensions_at = 72;
    if version == 3 {
        let more = exactly(&file, 72, 33, "the header")?;
        let features = u64::from_be_bytes(more[..8].try_into().unwrap());
        let header_length = u32_at(&more, 28);
        extensions_at = u64::from(header_length).max(72);
        // Bit 0 says the reference counts may be wrong, which reading does not use.
        if features & 1 << 1 != 0 {
            return Err(bad("the image says it is damaged; repair it with qemu-img check -r all"));
        }
        apart = features & 1 << 2 != 0;
        // Bit 3: clusters are compressed with something else than zlib, which the byte after the header says.
        let method = if header_length > 104 { more[32] } else { 0 };
        match (features & 1 << 3 != 0, method) {
            (false, 0) => {}
            (true, 1) => zstd = true,
            (true, 0) | (false, 1) => return Err(bad("the image's compression type does not fit its features")),
            _ => return Err(unsupported("the image's clusters are compressed in a way notvm does not read")),
        }
        split = features & 1 << 4 != 0;
        if features >> 5 != 0 {
            return Err(unsupported("the image uses a feature of qcow2 that notvm does not know"));
        }
    }
    let bits = u32_at(&h, 20);
    // Subclusters are at least a sector, and qemu asks for clusters of 16 KiB or more.
    if !(9..=21).contains(&bits) || split && bits < 14 {
        return Err(bad("the image's cluster size is not believable"));
    }
    let block = 1u64 << bits;
    let size = u64_at(&h, 24);
    if size == 0 || size > MAX_SIZE || !size.is_multiple_of(SECTOR) {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    let per_table = block / if split { 16 } else { 8 };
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
    // The other files, last: they are only opened once this image is known to be one.
    let data = if apart {
        let name = extension_of(&file, DATA_FILE, extensions_at, block.min(length))?
            .and_then(|name| String::from_utf8(name).ok())
            .ok_or_else(|| bad("the image keeps its data in another file, and does not say which"))?;
        let other = chain.other_file(path, &name)?;
        let data = plain(&other, false)?;
        chain.enter(&data, &other)?;
        Some(data)
    } else {
        None
    };
    // Where clusters may be: in the other file, if there is one. The header and the names stay in this one.
    let clusters_length = match &data {
        Some(data) => data.metadata()?.len(),
        None => length,
    };
    let parent = match qcow2_backing(&file, &h, length, block, extensions_at)? {
        None => None,
        Some((name, format)) => {
            let under = chain.parent_path(path, &name)?;
            Some(Rc::new(Foreign::open_in(&under, false, format, chain)?))
        }
    };
    Ok(Blocks {
        file,
        data,
        length: clusters_length,
        size,
        block,
        per_table,
        directory,
        kind: Kind::Qcow2 { version, zstd, split },
        table: RefCell::default(),
        unpacked: RefCell::default(),
        parent,
        base: 0,
    })
}

/// What a VMDK's descriptor says of the disk besides its parts.
#[derive(Default, PartialEq, Eq)]
struct Described {
    cid: Option<String>,
    /// The file the disk sits on, and the CID that file must have: set when the disk keeps only its changes since a
    /// snapshot.
    parent: Option<(String, String)>,
}

/// Read a descriptor, and turn down one that is encrypted or whose parent cannot be followed.
fn describe(descriptor: &str) -> io::Result<Described> {
    let (mut cid, mut parent_cid, mut hint) = (None, None, None);
    for line in descriptor.lines().map(str::trim) {
        if line.starts_with("encryption.") || line.starts_with("encryptionKey") {
            return Err(unsupported("the disk is encrypted; take the encryption off in VMware first"));
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        if key.eq_ignore_ascii_case("CID") {
            cid = Some(value.to_ascii_lowercase());
        } else if key.eq_ignore_ascii_case("parentCID") {
            parent_cid = Some(value.to_ascii_lowercase());
        } else if key.eq_ignore_ascii_case("parentFileNameHint") {
            hint = Some(value.to_string());
        }
    }
    let parent =
        match (hint, parent_cid.filter(|c| c != "ffffffff")) {
            (None, None) => None,
            (Some(name), Some(cid)) => Some((name, cid)),
            _ => return Err(unsupported(
                "the disk keeps only the changes since a snapshot, and does not say which file the rest is in. Delete \
                 the snapshots in the program that made it, or export the machine, and import that",
            )),
        };
    Ok(Described { cid, parent })
}

/// A sparse VMDK: monolithic, stream-optimized, or one part of a split disk. A part has no descriptor of its own, and
/// is read only when a descriptor lists it (`listed`).
fn sparse(file: File, listed: bool) -> io::Result<(Blocks, Option<Described>)> {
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
    let mut described = None;
    if descriptor_at != 0 && descriptor_sectors != 0 {
        if descriptor_sectors > MAX_DESCRIPTOR / SECTOR || descriptor_at > length / SECTOR {
            return Err(bad("the image's descriptor is damaged"));
        }
        let mut text = vec![0; (descriptor_sectors * SECTOR) as usize];
        padded(&file, &mut text, descriptor_at * SECTOR)?;
        let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        described = Some(describe(&String::from_utf8_lossy(&text[..end]))?);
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
    let blocks = Blocks {
        file,
        data: None,
        length,
        size: capacity * SECTOR,
        block: grain * SECTOR,
        per_table,
        directory,
        kind: Kind::Vmdk { zeroed: flags & 1 << 2 != 0, packed },
        table: RefCell::default(),
        unpacked: RefCell::default(),
        parent: None,
        base: 0,
    };
    Ok((blocks, described))
}

/// The disk a VMDK sits on, found by what its descriptor says: it has to be a VMDK, and the one the snapshot was made
/// of (the CID it has is the one the snapshot was told to expect).
fn vmdk_parent(from: &Path, (name, cid): &(String, String), chain: &mut Chain) -> io::Result<Rc<Foreign>> {
    let under = chain.parent_path(from, name)?;
    let parent = Foreign::open_in(&under, false, Expect::Vmdk, chain)?;
    if parent.cid.as_deref() != Some(cid.as_str()) {
        return Err(bad(format!(
            "the disk sits on {name:?}, which has changed since (its CID is not the one the snapshot was made of); \
             reading it would give a disk that never existed"
        )));
    }
    Ok(Rc::new(parent))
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

fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// The disk a differencing VHD or VHDX sits on: the first of the names it gives that there is a file for, which must have the
/// id it was told to expect.
fn named_parent(from: &Path, names: &[String], id: &str, expect: Expect, chain: &mut Chain) -> io::Result<Rc<Foreign>> {
    let mut refused = bad("the image keeps only its changes to another one, and does not say which");
    for name in names {
        let under = match chain.parent_path(from, name) {
            Ok(under) if under.symlink_metadata().is_ok() => under,
            Ok(under) => {
                refused =
                    Error::new(ErrorKind::NotFound, format!("{}, which it sits on, is not there", under.display()));
                continue;
            }
            Err(e) => {
                refused = e;
                continue;
            }
        };
        let parent = Foreign::open_in(&under, false, expect, chain)?;
        if parent.cid.as_deref() != Some(id) {
            return Err(bad(format!(
                "the image sits on {name:?}, which is not the disk it was made from (their ids differ)"
            )));
        }
        return Ok(Rc::new(parent));
    }
    Err(refused)
}

/// A part's name may only be that of a `.vmdk` file in the descriptor's own directory: a descriptor that came from
/// someone else could otherwise copy any file of the Mac into the disk.
fn part_name(name: &str) -> io::Result<&str> {
    let mut components = Path::new(name).components();
    let single = matches!((components.next(), components.next()), (Some(Component::Normal(c)), None) if c == name);
    if !single || name.contains('\\') || name.contains(char::is_control) || extension(Path::new(name)) != "vmdk" {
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

/// The disk a descriptor file lists the parts of, and what the descriptor says of it.
fn descriptor(file: &File, path: &Path, chain: &mut Chain) -> io::Result<(Vec<Extent>, Described)> {
    let length = file.metadata()?.len();
    if length > MAX_DESCRIPTOR {
        return Err(bad("the VMDK descriptor is too large to be one"));
    }
    let text = exactly(file, 0, length as usize, "the descriptor")?;
    let text = String::from_utf8_lossy(&text);
    let described = describe(&text)?;
    let parent = described.parent.as_ref().map(|link| vmdk_parent(path, link, chain)).transpose()?;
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
        let mut open = |rest: &str| -> io::Result<(File, u64)> {
            let (name, after) =
                rest.trim_start().strip_prefix('"').and_then(|r| r.split_once('"')).ok_or_else(|| damaged(line))?;
            let after = after.trim();
            let offset: u64 = if after.is_empty() { 0 } else { after.parse().map_err(|_| damaged(line))? };
            let part = directory.join(part_name(name)?);
            let file = plain(&part, false)?;
            chain.also(&part)?;
            Ok((file, offset))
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
            "SPARSE" | "VMFSSPARSE" => {
                let (file, _) = open(rest)?;
                let (mut blocks, embedded) =
                    if kind == "SPARSE" { sparse(file, true)? } else { (cowd::open(file)?, None) };
                // A part that says it sits on something has to say the same as the descriptor does.
                if embedded.is_some_and(|d| d.parent.is_some() && d.parent != described.parent) {
                    return Err(unsupported("a part of the disk sits on another file than the rest of it"));
                }
                blocks.parent = parent.clone();
                blocks.base = start;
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
    Ok((extents, described))
}

enum Reader {
    Raw(Image),
    Qcow2(Box<Blocks>),
    Vmdk(Vec<Extent>),
    Mapped(Format, Box<mapped::Mapped>),
}

/// A disk image opened to be copied.
pub struct Foreign {
    reader: Reader,
    size: u64,
    /// What the images made on this one carry to know it by: a VMDK's content id, a VHD's id, a VHDX's data id.
    cid: Option<String>,
    /// Of the image that was chosen only: see [`Foreign::others`].
    others: Vec<PathBuf>,
    by_footer: bool,
}

impl Foreign {
    /// Open the image at `path`. One that sits on others (a qcow2 backing file, a VMDK snapshot) reads through them;
    /// they are opened now, and have to be in its folder or below it (see the top of this file).
    pub fn open(path: &Path) -> io::Result<Foreign> {
        Foreign::open_chosen(path, false)
    }

    /// [`Foreign::open`], but an error if the image would read any other file.
    pub fn open_alone(path: &Path) -> io::Result<Foreign> {
        Foreign::open_chosen(path, true)
    }

    /// Whether nothing but a footer says that this is another program's image: a raw disk may end so.
    pub fn known_by_footer(&self) -> bool {
        self.by_footer
    }

    /// The files that the image reads besides itself: those it sits on, its parts, the one that holds its data.
    pub fn others(&self) -> &[PathBuf] {
        &self.others
    }

    fn open_chosen(path: &Path, alone: bool) -> io::Result<Foreign> {
        if extension(path) == image::EXTENSION {
            return Err(bad("this is already a notvm disk image; `notvm img convert` copies it"));
        }
        // The file that was chosen may be a link to the image.
        let mut chain = Chain { alone, ..Chain::new(path)? };
        let mut image = Foreign::open_in(path, true, Expect::Chosen, &mut chain)?;
        image.others = chain.others;
        Ok(image)
    }

    /// Open an image of the chain. `follow` says whether a link to it will do: only for the one that was chosen.
    fn open_in(path: &Path, follow: bool, expect: Expect, chain: &mut Chain) -> io::Result<Foreign> {
        let ending = extension(path);
        let file = plain(path, follow)?;
        chain.enter(&file, path)?;
        let mut head = [0; HEAD];
        padded(&file, &mut head, 0)?;
        // An image that something sits on is not taken for a raw disk unless it is said to be one.
        let wrong = || {
            let what = match expect {
                Expect::Qcow2 => "a qcow2",
                Expect::Vhd => "a VHD",
                Expect::Vhdx => "a VHDX",
                _ => "a VMDK",
            };
            bad(format!("{} is not {what} image, as the image that sits on it says", path.display()))
        };
        if expect == Expect::Raw {
            let size = file.metadata()?.len();
            if size == 0 || size > MAX_SIZE {
                return Err(bad(format!("{} is not the size of a disk", path.display())));
            }
            return Ok(Foreign {
                reader: Reader::Raw(Image::from(file)),
                size,
                cid: None,
                others: Vec::new(),
                by_footer: false,
            });
        }
        // The footer of a fixed VHD that does not fit the file it ends: under another name than a VHD's, to read the
        // disk by it would leave out what lies past the size it gives.
        if expect == Expect::Chosen && ending != "vhd" && vhd::misfit(&file)? {
            return Err(bad("the file ends in the footer of a fixed VHD that gives another size than the file has"));
        }
        let footer_alone = !head.starts_with(vhd::MAGIC) && ending != "vhd";
        let (reader, size, cid) = if head.starts_with(b"QFI\xfb") {
            if !matches!(expect, Expect::Chosen | Expect::Anything | Expect::Qcow2) {
                return Err(wrong());
            }
            let blocks = Box::new(qcow2(file, path, chain)?);
            let size = blocks.size;
            (Reader::Qcow2(blocks), size, None)
        } else if head.starts_with(b"KDMV") {
            if !matches!(expect, Expect::Chosen | Expect::Anything | Expect::Vmdk) {
                return Err(wrong());
            }
            let (mut blocks, embedded) = sparse(file, false)?;
            let described = embedded.unwrap_or_default();
            if let Some(link) = &described.parent {
                blocks.parent = Some(vmdk_parent(path, link, chain)?);
            }
            let size = blocks.size;
            (
                Reader::Vmdk(vec![Extent { start: 0, len: size, part: Part::Sparse(Box::new(blocks)) }]),
                size,
                described.cid,
            )
        } else if head.starts_with(cowd::MAGIC) {
            return Err(unsupported(
                "this is the part of an ESXi snapshot that holds its changes. Choose the .vmdk file that names it, \
                 usually the one without \"-delta\" in its name, with the disk it was made from beside it",
            ));
        } else if head.starts_with(vhd::MAGIC)
            // One called a VHD is read as one, and said to be damaged where it is none.
            || ending == "vhd" && !head.starts_with(vhdx::MAGIC) && !is_vdi(&head)
            // A fixed one that is called something else, known by the whole of its footer.
            || expect == Expect::Chosen && !head.starts_with(vhdx::MAGIC) && !is_vdi(&head) && vhd::footed(&file)?
        {
            if !matches!(expect, Expect::Chosen | Expect::Anything | Expect::Vhd) {
                return Err(wrong());
            }
            let vhd::Vhd { mut map, id, parent } = vhd::open(file)?;
            if let Some(link) = parent {
                map.parent = Some(named_parent(path, &link.names, &hex(&link.id), Expect::Vhd, chain)?);
            }
            let size = map.size;
            (Reader::Mapped(Format::Vhd, Box::new(map)), size, Some(hex(&id)))
        } else if head.starts_with(vhdx::MAGIC) {
            if !matches!(expect, Expect::Chosen | Expect::Anything | Expect::Vhdx) {
                return Err(wrong());
            }
            let vhdx::Vhdx { mut map, id, parent } = vhdx::open(file)?;
            if let Some(link) = parent {
                map.parent = Some(named_parent(path, &link.names, &link.id, Expect::Vhdx, chain)?);
            }
            let size = map.size;
            (Reader::Mapped(Format::Vhdx, Box::new(map)), size, Some(id))
        } else if is_vdi(&head) {
            if !matches!(expect, Expect::Chosen | Expect::Anything) {
                return Err(wrong());
            }
            let map = vdi::open(file)?;
            let size = map.size;
            (Reader::Mapped(Format::Vdi, Box::new(map)), size, None)
        } else if ending == "vmdk" && head.starts_with(b"# Disk DescriptorFile") {
            if !matches!(expect, Expect::Chosen | Expect::Anything | Expect::Vmdk) {
                return Err(wrong());
            }
            // Only by its name: the text of a raw disk must never have other files read.
            let (extents, described) = descriptor(&file, path, chain)?;
            let size = extents.iter().map(|e| e.len).sum();
            (Reader::Vmdk(extents), size, described.cid)
        } else if expect == Expect::Chosen && (matches!(ending.as_str(), "img" | "raw" | "") || flat_part(path)) {
            let size = file.metadata()?.len();
            if size == 0 || size > MAX_SIZE {
                return Err(bad("the file is not the size of a disk"));
            }
            (Reader::Raw(Image::from(file)), size, None)
        } else if expect == Expect::Chosen {
            return Err(unsupported(format!(
                "{} is not a qcow2, VMDK, VDI, VHD, VHDX or raw disk image",
                path.display()
            )));
        } else if matches!(expect, Expect::Qcow2 | Expect::Vmdk | Expect::Vhd | Expect::Vhdx) {
            return Err(wrong());
        } else {
            return Err(unsupported(format!(
                "{} is what another image sits on, and is not a qcow2 or VMDK image (the one that sits on it does not \
                 say it is a raw disk, and notvm will not guess)",
                path.display()
            )));
        };
        let by_footer = matches!(reader, Reader::Mapped(Format::Vhd, _)) && footer_alone;
        Ok(Foreign { reader, size, cid, others: Vec::new(), by_footer })
    }

    pub fn format(&self) -> Format {
        match self.reader {
            Reader::Raw(_) => Format::Raw,
            Reader::Qcow2(_) => Format::Qcow2,
            Reader::Vmdk(_) => Format::Vmdk,
            Reader::Mapped(format, _) => format,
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
            Reader::Mapped(_, map) => map.next_data(off),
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
            Reader::Mapped(_, map) => map.read(buf, off),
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

mod cowd;
mod mapped;
#[cfg(test)]
mod tests;
mod vdi;
mod vhd;
mod vhdx;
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
