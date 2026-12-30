//! Encrypted disks (`.nenc`): AES-256-XTS by the sector under a random key, which is kept in the header wrapped by a
//! key derived from the password. `docs/encryption.md` has the format and what it does not protect.
use crate::crypto::{self, Prf, Secret, Xts};
use crate::disk_file::DiskFile;
use crate::image::{self, barrier, punch, reach, read_zero_filled, MAX_SIZE};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

pub const EXTENSION: &str = "nenc";
pub(crate) const MAGIC: &[u8; 8] = b"NOTVMENC";
const VERSION: u32 = 1;
const SECTOR: u64 = 512;
const CLUSTER: u64 = 64 << 10;
const KDF_PBKDF2_SHA512: u32 = 1;
/// The header is at 0 and again here.
const SECOND_HEADER: u64 = 4096;
const HEADER: usize = 176;
/// What the header's HMAC covers.
const SIGNED: usize = HEADER - 32;
/// One bit for each cluster of the disk, set once the cluster holds data.
const MAP: u64 = CLUSTER;
/// Where cluster 0 is. The map of a disk of the largest size ends well before.
const DATA: u64 = 8 << 20;
/// Bytes of the map written together.
const MAP_PAGE: usize = 4096;
/// The fewest rounds a new header is given, whatever this Mac's speed is.
const FEWEST_ROUNDS: u32 = 600_000;
/// The most that is read: a damaged or hostile header must not keep the Mac busy for minutes. A second's worth on
/// any Mac is far below it (see [`rounds`]), and so is what a disk made on a faster one asks.
const MOST_ROUNDS: u32 = 20_000_000;
/// How long deriving the key is to take.
const DERIVATION_MSEC: u32 = 1000;

/// In the header's flags: the UEFI variables and the TPM's state beside the disk are sealed with its key, and ones
/// in the clear are not to be taken for them.
const STATE_SEALED: u32 = 1;

/// What a password opens: the key a disk's data is encrypted with, followed by the disk's size and flags as the header
/// that the password vouched for gives them. The header the file is read by later may be another, changed one.
pub type DataKey = Secret;
/// The bytes a [`DataKey`] has.
pub const UNLOCKED: usize = KEY + 8 + 4;
const KEY: usize = 64;

/// Whether `path` is named as an encrypted disk. As with `.ndisk`, it is the name that says, never the contents.
pub fn is_encrypted(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// The rounds of PBKDF2 for a new password on this Mac.
pub fn rounds() -> u32 {
    crypto::calibrate(DERIVATION_MSEC).clamp(FEWEST_ROUNDS, MOST_ROUNDS)
}

struct Header {
    size: u64,
    /// In bytes that 1.0 left zero and did not look at.
    flags: u32,
    rounds: u32,
    salt: [u8; 32],
    wrapped: [u8; 72],
}

/// The wrapping key and the header's authentication key.
fn derive(password: &[u8], salt: &[u8], rounds: u32) -> io::Result<Secret> {
    let mut keys = vec![0; 64];
    crypto::pbkdf2(Prf::Sha512, password, salt, rounds, &mut keys)?;
    Ok(Secret::new(keys))
}

impl Header {
    fn seal(size: u64, flags: u32, key: &[u8], password: &[u8], rounds: u32) -> io::Result<[u8; HEADER]> {
        let mut salt = [0; 32];
        crypto::random(&mut salt)?;
        let keys = derive(password, &salt, rounds)?;
        let wrapped = crypto::wrap(&keys[..32], key)?;
        let wrapped = wrapped.try_into().map_err(|_| Error::other("the key is not 64 bytes"))?;
        Ok(Header { size, flags, rounds, salt, wrapped }.bytes(&keys[32..]))
    }

    fn bytes(&self, mac_key: &[u8]) -> [u8; HEADER] {
        let mut h = [0; HEADER];
        h[..8].copy_from_slice(MAGIC);
        h[8..12].copy_from_slice(&VERSION.to_le_bytes());
        h[12..16].copy_from_slice(&(SECTOR as u32).to_le_bytes());
        h[16..20].copy_from_slice(&(CLUSTER as u32).to_le_bytes());
        h[20..24].copy_from_slice(&KDF_PBKDF2_SHA512.to_le_bytes());
        h[24..28].copy_from_slice(&self.rounds.to_le_bytes());
        h[28..32].copy_from_slice(&self.flags.to_le_bytes());
        h[32..40].copy_from_slice(&self.size.to_le_bytes());
        h[40..72].copy_from_slice(&self.salt);
        h[72..144].copy_from_slice(&self.wrapped);
        let mac = crypto::hmac_sha256(mac_key, &h[..SIGNED]);
        h[SIGNED..].copy_from_slice(&mac);
        h
    }

    /// Read without the password: nothing here is known to be true until the HMAC has been checked.
    fn parse(h: &[u8; HEADER]) -> io::Result<Header> {
        let u32_at = |at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
        if &h[..8] != MAGIC
            || u32_at(8) != VERSION
            || u64::from(u32_at(12)) != SECTOR
            || u64::from(u32_at(16)) != CLUSTER
            || u32_at(20) != KDF_PBKDF2_SHA512
        {
            return Err(invalid("not an encrypted notvm disk of a version this notvm reads"));
        }
        let size = u64::from_le_bytes(h[32..40].try_into().unwrap());
        let rounds = u32_at(24);
        if rounds > MOST_ROUNDS {
            return Err(invalid(&format!(
                "the encrypted disk's header asks for {rounds} rounds of key derivation, more than the \
                 {MOST_ROUNDS} this notvm takes: it is damaged, or not made by notvm"
            )));
        }
        if size == 0 || size > MAX_SIZE || !size.is_multiple_of(CLUSTER) || rounds == 0 {
            return Err(invalid("the encrypted disk's header is damaged"));
        }
        Ok(Header {
            size,
            flags: u32_at(28),
            rounds,
            salt: h[40..72].try_into().unwrap(),
            wrapped: h[72..144].try_into().unwrap(),
        })
    }
}

fn invalid(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

fn headers(file: &File) -> io::Result<[[u8; HEADER]; 2]> {
    let mut both = [[0; HEADER]; 2];
    read_zero_filled(file, &mut both[0], 0)?;
    read_zero_filled(file, &mut both[1], SECOND_HEADER)?;
    Ok(both)
}

/// The size the header gives, which only the password can vouch for.
pub fn size_of(file: &File) -> io::Result<u64> {
    let [first, second] = headers(file)?;
    Ok(Header::parse(&first).or_else(|e| Header::parse(&second).map_err(|_| e))?.size)
}

/// The data key of the disk in `file`, the disk's size and its flags, all vouched for by the password.
fn open_header(file: &File, password: &[u8]) -> io::Result<(DataKey, u64, u32)> {
    let mut unreadable = None;
    let mut refused = false;
    for bytes in headers(file)? {
        let header = match Header::parse(&bytes) {
            Ok(header) => header,
            Err(e) => {
                unreadable = Some(e);
                continue;
            }
        };
        let keys = derive(password, &header.salt, header.rounds)?;
        let mac = crypto::hmac_sha256(&keys[32..], &bytes[..SIGNED]);
        if crypto::same(&mac, &bytes[SIGNED..]) {
            return Ok((crypto::unwrap(&keys[..32], &header.wrapped)?, header.size, header.flags));
        }
        refused = true;
    }
    Err(match unreadable {
        Some(e) if !refused => e,
        _ => Error::new(ErrorKind::PermissionDenied, "wrong password, or the disk's header was changed or damaged"),
    })
}

/// The key to the disk at `path`, opened as `file`.
pub fn unlock(file: &File, password: &[u8]) -> io::Result<DataKey> {
    let (key, size, flags) = open_header(file, password)?;
    let mut unlocked = Vec::with_capacity(UNLOCKED);
    unlocked.extend_from_slice(&key);
    unlocked.extend_from_slice(&size.to_le_bytes());
    unlocked.extend_from_slice(&flags.to_le_bytes());
    Ok(Secret::new(unlocked))
}

/// The data key (two AES-256 keys) in what [`unlock`] gave, and whether the state beside the disk is sealed.
pub(crate) fn parts(unlocked: &[u8]) -> io::Result<(&[u8], u64, bool)> {
    if unlocked.len() != UNLOCKED {
        return Err(invalid("not the key of an encrypted disk"));
    }
    let size = u64::from_le_bytes(unlocked[KEY..KEY + 8].try_into().unwrap());
    let flags = u32::from_le_bytes(unlocked[KEY + 8..].try_into().unwrap());
    Ok((&unlocked[..KEY], size, flags & STATE_SEALED != 0))
}

/// Say in the header that the state beside the disk is sealed now. `file` is open for writing and held by nobody
/// else.
pub fn set_state_sealed(file: &File, password: &[u8], rounds: u32) -> io::Result<()> {
    let (key, size, flags) = open_header(file, password)?;
    write_headers(file, &Header::seal(size, flags | STATE_SEALED, &key, password, rounds)?)
}

fn write_headers(file: &File, header: &[u8; HEADER]) -> io::Result<()> {
    // One after the other, each on the drive before the next is touched: one of the two is always whole.
    file.write_all_at(header, 0)?;
    file.sync_all()?;
    file.write_all_at(header, SECOND_HEADER)?;
    file.sync_all()
}

/// A change of the header that was cut off between its two copies leaves the one before at 4096, and with a new
/// password the old one still opens it. Once `password` has opened the first copy, write that over the second if they
/// differ. `file` is open for writing and held by nobody else.
pub fn repair_second_header(file: &File, password: &[u8]) -> io::Result<()> {
    let [first, second] = headers(file)?;
    if first == second {
        return Ok(());
    }
    let Ok(header) = Header::parse(&first) else { return Ok(()) };
    let keys = derive(password, &header.salt, header.rounds)?;
    if !crypto::same(&crypto::hmac_sha256(&keys[32..], &first[..SIGNED]), &first[SIGNED..]) {
        return Ok(());
    }
    file.write_all_at(&first, SECOND_HEADER)?;
    file.sync_all()
}

/// A header as 1.0 wrote it.
#[cfg(test)]
pub(crate) fn clear_flags(file: &File, password: &[u8], rounds: u32) {
    let (key, size, _) = open_header(file, password).unwrap();
    write_headers(file, &Header::seal(size, 0, &key, password, rounds).unwrap()).unwrap();
}

/// Make a new, empty encrypted disk of `size` bytes at `path`, which must not exist. `rounds` is [`rounds`] outside
/// tests.
pub fn create(path: &Path, size: u64, password: &[u8], rounds: u32) -> io::Result<()> {
    if !is_encrypted(path) {
        return Err(invalid("the name of an encrypted notvm disk ends in .nenc"));
    }
    if size == 0 || size > MAX_SIZE {
        return Err(invalid("the size must be between 1 byte and 2 TiB"));
    }
    if password.is_empty() {
        return Err(invalid("the password is empty"));
    }
    let size = size.next_multiple_of(CLUSTER);
    let mut bytes = vec![0; KEY];
    // XTS wants two different keys.
    while bytes[..KEY / 2] == bytes[KEY / 2..] {
        crypto::random(&mut bytes)?;
    }
    let key = Secret::new(bytes);
    // What is put beside a new disk is sealed by whoever puts it there, so nothing is ever to be taken from there in
    // the clear.
    let header = Header::seal(size, STATE_SEALED, &key, password, rounds)?;
    let file = File::options().write(true).create_new(true).mode(0o600).open(path)?;
    // As long as it can get, where that takes no room, so that nothing is ever written past its end.
    let written = write_headers(&file, &header)
        .and_then(|()| file.set_len(DATA))
        .and_then(|()| image::lengthen(&file, DATA + size));
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Wrap the data key with `new` in place of `old`. `file` is open for writing and held by nobody else.
pub fn change_password(file: &File, old: &[u8], new: &[u8], rounds: u32) -> io::Result<()> {
    if new.is_empty() {
        return Err(invalid("the password is empty"));
    }
    let (key, size, flags) = open_header(file, old)?;
    write_headers(file, &Header::seal(size, flags, &key, new, rounds)?)
}

/// Make the disk hold `size` bytes, which must be more than it holds now. Its data does not move.
pub fn grow(file: &File, size: u64, password: &[u8], rounds: u32) -> io::Result<()> {
    let (key, old, flags) = open_header(file, password)?;
    let size = size.next_multiple_of(CLUSTER);
    if size <= old {
        return Err(invalid("a disk can only be made bigger"));
    }
    if size > MAX_SIZE {
        return Err(invalid("the size must be at most 2 TiB"));
    }
    write_headers(file, &Header::seal(size, flags, &key, password, rounds)?)
}

fn map_bytes(size: u64) -> usize {
    size.div_ceil(CLUSTER).div_ceil(8) as usize
}

/// An open encrypted disk.
pub struct Encrypted {
    file: DiskFile,
    size: u64,
    xts: Xts,
    map: Vec<u8>,
    /// Pages of the map that differ from the file's.
    dirty: BTreeSet<usize>,
    /// Discarded clusters, whose space is given back once the file's map no longer names them.
    freed: BTreeSet<usize>,
}

impl Encrypted {
    pub fn open(file: File, unlocked: &[u8]) -> io::Result<Encrypted> {
        let (key, size, _) = parts(unlocked)?;
        if size == 0 || size > MAX_SIZE || !size.is_multiple_of(CLUSTER) {
            return Err(invalid("not the key of an encrypted disk"));
        }
        let mut map = vec![0; map_bytes(size)];
        read_zero_filled(&file, &mut map, MAP)?;
        Ok(Encrypted {
            file: file.into(),
            size,
            xts: Xts::new(key)?,
            map,
            dirty: BTreeSet::new(),
            freed: BTreeSet::new(),
        })
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// Make the file as long as the disk can make it: one made by notvm 1.1 or before, or grown since, is shorter.
    pub(crate) fn lengthen(&self) -> io::Result<()> {
        image::lengthen(&self.file, DATA + self.size)
    }

    fn present(&self, cluster: usize) -> bool {
        self.map[cluster / 8] & (1 << (cluster % 8)) != 0
    }

    fn mark(&mut self, cluster: usize, present: bool) {
        let bit = 1 << (cluster % 8);
        match present {
            true => self.map[cluster / 8] |= bit,
            false => self.map[cluster / 8] &= !bit,
        }
        self.dirty.insert(cluster / 8 / MAP_PAGE);
    }

    fn check(&self, off: u64, len: usize) -> io::Result<()> {
        match off.checked_add(len as u64) {
            Some(end) if end <= self.size => Ok(()),
            _ => Err(Error::new(ErrorKind::InvalidInput, "past the end of the disk")),
        }
    }

    /// The plaintext of `count` sectors from `first`, all in clusters that are present.
    fn load(&self, first: u64, count: usize) -> io::Result<Vec<u8>> {
        let mut sealed = vec![0; count * SECTOR as usize];
        self.file.read_zero_filled(&mut sealed, DATA + first * SECTOR)?;
        let mut plain = vec![0; sealed.len()];
        let pairs = sealed.chunks(SECTOR as usize).zip(plain.chunks_mut(SECTOR as usize));
        for (i, (from, to)) in pairs.enumerate() {
            self.xts.decrypt(first + i as u64, from, to)?;
        }
        Ok(plain)
    }

    /// Encrypt `plain`, whole sectors from `first`, and write it.
    fn store(&self, first: u64, plain: &[u8]) -> io::Result<()> {
        let mut sealed = vec![0; plain.len()];
        let pairs = plain.chunks(SECTOR as usize).zip(sealed.chunks_mut(SECTOR as usize));
        for (i, (from, to)) in pairs.enumerate() {
            self.xts.encrypt(first + i as u64, from, to)?;
        }
        self.file.write_all_at(&sealed, DATA + first * SECTOR)
    }

    pub(crate) fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        self.check(off, buf.len())?;
        for (cluster, _, from, n) in pieces(off, buf.len()) {
            let into = &mut buf[from..from + n];
            if !self.present(cluster) {
                into.fill(0);
                continue;
            }
            let at = off + from as u64;
            let (first, end) = (at / SECTOR, (at + n as u64).div_ceil(SECTOR));
            let plain = self.load(first, (end - first) as usize)?;
            let skip = (at % SECTOR) as usize;
            into.copy_from_slice(&plain[skip..skip + n]);
        }
        Ok(())
    }

    pub(crate) fn write(&mut self, buf: &[u8], off: u64) -> io::Result<()> {
        self.check(off, buf.len())?;
        for (cluster, within, from, n) in pieces(off, buf.len()) {
            let data = &buf[from..from + n];
            if !self.present(cluster) {
                // Written whole, so that every sector of a cluster that is marked holds ciphertext.
                let mut whole = vec![0; CLUSTER as usize];
                whole[within as usize..within as usize + n].copy_from_slice(data);
                // The file may be only as long as what was written to it so far: a machine's is made longer at its first
                // write, but on a drive without holes nothing is.
                reach(&self.file, DATA + cluster as u64 * CLUSTER, CLUSTER)?;
                self.store(cluster as u64 * (CLUSTER / SECTOR), &whole)?;
                self.freed.remove(&cluster);
                self.mark(cluster, true);
                continue;
            }
            let at = off + from as u64;
            let (first, end) = (at / SECTOR, (at + n as u64).div_ceil(SECTOR));
            let skip = (at % SECTOR) as usize;
            if skip == 0 && n.is_multiple_of(SECTOR as usize) {
                self.store(first, data)?;
                continue;
            }
            // Part of a sector: what is around it is kept.
            let mut plain = self.load(first, (end - first) as usize)?;
            plain[skip..skip + n].copy_from_slice(data);
            self.store(first, &plain)?;
        }
        Ok(())
    }

    /// Make `len` bytes at `off` read as zeros. A cluster that holds nothing does already.
    pub(crate) fn write_zeroes(&mut self, off: u64, len: u64, deallocate: bool) -> io::Result<()> {
        self.check(off, usize::try_from(len).map_err(|_| Error::from(ErrorKind::InvalidInput))?)?;
        for (cluster, _, from, n) in pieces(off, len as usize) {
            if !self.present(cluster) {
                continue;
            }
            if deallocate && n as u64 == CLUSTER {
                self.discard(off + from as u64, CLUSTER);
            } else {
                self.write(&vec![0; n], off + from as u64)?;
            }
        }
        Ok(())
    }

    /// The data reaches the drive before the map that says it is there.
    pub(crate) fn flush(&mut self) -> io::Result<()> {
        barrier(&self.file)?;
        if self.dirty.is_empty() {
            return Ok(());
        }
        for &page in &self.dirty {
            let first = page * MAP_PAGE;
            let last = self.map.len().min(first + MAP_PAGE);
            self.file.write_all_at(&self.map[first..last], MAP + first as u64)?;
        }
        barrier(&self.file)?;
        self.dirty.clear();
        for cluster in std::mem::take(&mut self.freed) {
            punch(&self.file, DATA + cluster as u64 * CLUSTER, CLUSTER);
        }
        Ok(())
    }

    pub(crate) fn discard(&mut self, off: u64, len: u64) {
        let first = off.div_ceil(CLUSTER);
        let last = off.saturating_add(len).min(self.size) / CLUSTER;
        for cluster in first as usize..last as usize {
            if self.present(cluster) {
                self.mark(cluster, false);
                self.freed.insert(cluster);
            }
        }
    }

    pub(crate) fn next_data(&self, off: u64) -> Option<u64> {
        let clusters = self.size.div_ceil(CLUSTER) as usize;
        let cluster = ((off / CLUSTER) as usize..clusters).find(|&c| self.present(c))?;
        Some((cluster as u64 * CLUSTER).max(off))
    }
}

impl Drop for Encrypted {
    fn drop(&mut self) {
        let _ = self.flush();
        // APFS fills a short gap with zeros when something is written beyond it, as the first cluster is: give back
        // what lies between the map and the data.
        let after_map = MAP + (map_bytes(self.size) as u64).next_multiple_of(CLUSTER);
        punch(&self.file, after_map, DATA - after_map);
    }
}

/// The parts of `[off, off+len)` in each cluster it touches: (cluster, offset within it, offset in the range, length).
fn pieces(off: u64, len: usize) -> impl Iterator<Item = (usize, u64, usize, usize)> {
    let mut done = 0;
    std::iter::from_fn(move || {
        if done >= len {
            return None;
        }
        let at = off + done as u64;
        let within = at % CLUSTER;
        let n = (len - done).min((CLUSTER - within) as usize);
        let piece = ((at / CLUSTER) as usize, within, done, n);
        done += n;
        Some(piece)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fuzz::Rng;
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    /// Few, so that the tests are quick. Nothing outside tests makes a header with so few.
    pub(crate) const ROUNDS: u32 = 1000;
    const PASSWORD: &[u8] = b"correct horse battery staple";

    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-encrypted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(path: &Path) -> File {
        File::options().read(true).write(true).open(path).unwrap()
    }

    fn open(path: &Path, password: &[u8]) -> io::Result<Encrypted> {
        let file = file(path);
        let key = unlock(&file, password)?;
        Encrypted::open(file, &key)
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn what_is_written_comes_back_and_the_file_does_not_show_it() {
        let dir = directory("round");
        let path = dir.join("a.nenc");
        create(&path, 64 << 20, PASSWORD, ROUNDS).unwrap();
        assert!(create(&path, 64 << 20, PASSWORD, ROUNDS).is_err(), "a disk is never made over another");
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let secret = b"a very private sentence, repeated. ".repeat(3000);
        let mut disk = open(&path, PASSWORD).unwrap();
        disk.write(&secret, CLUSTER - 700).unwrap();
        let mut back = vec![0xee; secret.len()];
        disk.read(&mut back, CLUSTER - 700).unwrap();
        assert_eq!(back, secret);
        // What was never written reads as zeros, in a cluster that holds data and in one that does not.
        let mut around = [0xee; 8];
        disk.read(&mut around, CLUSTER - 708).unwrap();
        assert_eq!(around, [0; 8]);
        disk.read(&mut around, 32 << 20).unwrap();
        assert_eq!(around, [0; 8]);
        assert!(disk.write(&[1], 64 << 20).is_err());
        drop(disk);
        let raw = std::fs::read(&path).unwrap();
        assert!(!contains(&raw, b"very private"));
        assert!(!contains(&raw, PASSWORD));
        let used = std::fs::metadata(&path).unwrap().blocks() * 512;
        assert!(used < 2 << 20, "the file is sparse: {used}");
        let again = open(&path, PASSWORD).unwrap();
        again.read(&mut back, CLUSTER - 700).unwrap();
        assert_eq!(back, secret);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_is_as_long_as_its_disk_from_the_start_and_an_older_one_is_made_so() {
        let dir = directory("length");
        let path = dir.join("a.nenc");
        // The size the app gives a machine: only its length is set, and nothing is written far into it.
        let size = 500_107_862_016 / CLUSTER * CLUSTER;
        create(&path, size, PASSWORD, ROUNDS).unwrap();
        let state = || std::fs::metadata(&path).map(|m| (m.len(), m.blocks() * 512)).unwrap();
        let (length, room) = state();
        assert_eq!(length, DATA + size);
        assert!(room < 1 << 20, "a new disk takes {room} bytes");
        file(&path).set_len(DATA).unwrap();
        let disk = open(&path, PASSWORD).unwrap();
        disk.lengthen().unwrap();
        disk.lengthen().unwrap();
        let (length, room) = state();
        assert_eq!(length, DATA + size);
        assert!(room < 1 << 20, "a longer disk takes {room} bytes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_write_far_past_the_end_of_the_file_does_not_fill_the_gap() {
        let dir = directory("gap");
        let path = dir.join("a.nenc");
        create(&path, 64 << 20, PASSWORD, ROUNDS).unwrap();
        // As notvm 1.1 left a new one.
        file(&path).set_len(DATA).unwrap();
        let mut disk = open(&path, PASSWORD).unwrap();
        crate::image::fills_no_gap(&path, |off| {
            disk.write(&[3; CLUSTER as usize], off).unwrap();
            disk.flush().unwrap();
        });
        drop(disk);
        let again = open(&path, PASSWORD).unwrap();
        for (off, byte) in [(0, 3), (30 << 20, 0), (48 << 20, 3), (50 << 20, 0)] {
            let mut back = [0xee; 16];
            again.read(&mut back, off).unwrap();
            assert_eq!(back, [byte; 16], "at {off}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn matches_a_plain_disk_through_random_writes_discards_and_reopens() {
        let dir = directory("random");
        let path = dir.join("a.nenc");
        let size = 24 * CLUSTER;
        create(&path, size, PASSWORD, ROUNDS).unwrap();
        let mut disk = open(&path, PASSWORD).unwrap();
        let mut model = vec![0u8; size as usize];
        let mut rng = Rng::new(11);
        for step in 0..600 {
            let off = rng.next() % size;
            let len = (rng.next() % (3 * CLUSTER)).min(size - off) as usize;
            match rng.next() % 8 {
                7 => {
                    disk.write_zeroes(off, len as u64, step % 2 == 0).unwrap();
                    model[off as usize..off as usize + len].fill(0);
                }
                0 => {
                    disk.discard(off, len as u64);
                    // Only whole clusters are given up.
                    let (first, last) = (off.div_ceil(CLUSTER), (off + len as u64) / CLUSTER);
                    if first < last {
                        model[(first * CLUSTER) as usize..(last * CLUSTER) as usize].fill(0);
                    }
                }
                1 => disk.flush().unwrap(),
                2 if step % 5 == 0 => {
                    drop(disk);
                    disk = open(&path, PASSWORD).unwrap();
                }
                3 | 4 => {
                    let mut got = vec![0; len];
                    disk.read(&mut got, off).unwrap();
                    assert_eq!(got, model[off as usize..off as usize + len], "step {step}");
                }
                n => {
                    // Small and odd sizes as well as large ones.
                    let len = if n == 5 { len.min(1 + (rng.next() % 1500) as usize) } else { len };
                    let data: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
                    disk.write(&data, off).unwrap();
                    model[off as usize..off as usize + len].copy_from_slice(&data);
                }
            }
        }
        drop(disk);
        let mut got = vec![0; size as usize];
        open(&path, PASSWORD).unwrap().read(&mut got, 0).unwrap();
        assert_eq!(got, model);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files damaged in the header (which only the password can vouch for, so mostly the answer is "wrong password"),
    /// the map and the data, opened with the right password and used as a disk is. A header that asks for a great many
    /// rounds is skipped: asking them is what such a header is for, and what [`MOST_ROUNDS`] bounds.
    #[test]
    fn damaged_encrypted_disks_are_errors_and_never_panics() {
        let dir = directory("fuzz");
        let path = dir.join("a.nenc");
        let size = 24 * CLUSTER;
        create(&path, size, PASSWORD, ROUNDS).unwrap();
        let mut rng = Rng::new(3);
        let mut disk = open(&path, PASSWORD).unwrap();
        for _ in 0..10 {
            let off = rng.below(size - 100_000);
            disk.write(&rng.blob(100_000), off).unwrap();
        }
        disk.discard(2 * CLUSTER, CLUSTER);
        drop(disk);
        let good = std::fs::read(&path).unwrap();
        let slow = |bytes: &[u8]| {
            [0, SECOND_HEADER as usize].iter().any(|&at| {
                bytes.get(at + 24..at + 28).is_some_and(|r| u32::from_le_bytes(r.try_into().unwrap()) > 50_000)
            })
        };
        let (mut opened, mut refused) = (0, 0);
        for seed in crate::fuzz::seeds("nenc", 300) {
            let mut rng = Rng::new(seed);
            let mut bytes = good.clone();
            match rng.below(3) {
                // The headers, and now and then both of them.
                0 => {
                    let mut head = bytes[..HEADER].to_vec();
                    rng.damage(&mut head);
                    head.truncate(HEADER);
                    bytes[..head.len()].copy_from_slice(&head);
                    if rng.below(3) == 0 {
                        bytes[SECOND_HEADER as usize..SECOND_HEADER as usize + head.len()].copy_from_slice(&head);
                    }
                }
                // The map, and the data.
                1 => {
                    for _ in 0..1 + rng.below(8) {
                        let at = MAP as usize + rng.below(64) as usize;
                        bytes[at] = rng.next() as u8;
                    }
                }
                _ => {
                    for _ in 0..1 + rng.below(8) {
                        let at = DATA as usize + rng.below(bytes.len() as u64 - DATA) as usize;
                        bytes[at] = rng.next() as u8;
                    }
                }
            }
            if rng.below(8) == 0 {
                bytes.truncate(rng.below(bytes.len() as u64) as usize);
            }
            if slow(&bytes) {
                continue;
            }
            std::fs::write(&path, &bytes).unwrap();
            let _ = size_of(&file(&path));
            let Ok(mut disk) = open(&path, PASSWORD) else {
                refused += 1;
                continue;
            };
            opened += 1;
            let size = disk.size();
            for _ in 0..24 {
                let at = rng.below(size + 8);
                let len = rng.below(200_000) as usize;
                let mut buf = vec![0; len];
                match rng.below(6) {
                    0 | 1 => drop(disk.read(&mut buf, at)),
                    2 => drop(disk.write(&rng.bytes(len.min(70_000)), at)),
                    3 => disk.discard(at, rng.value() >> rng.below(40)),
                    4 => drop(disk.next_data(at)),
                    _ => drop(disk.flush()),
                }
            }
            drop(disk);
            // Changing the password and growing are headers written again.
            let f = file(&path);
            let _ = change_password(&f, PASSWORD, b"another", ROUNDS);
            let _ = grow(&f, size + CLUSTER, b"another", ROUNDS);
        }
        // The run is no use if nothing got past the password, or everything did.
        assert!(opened > 0 && refused > 0, "{opened} opened, {refused} refused");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_same_data_does_not_look_the_same_twice() {
        let dir = directory("same");
        let paths = [dir.join("a.nenc"), dir.join("b.nenc")];
        let mut sealed = Vec::new();
        for path in &paths {
            create(path, 2 * CLUSTER, PASSWORD, ROUNDS).unwrap();
            open(path, PASSWORD).unwrap().write(&[0x5a; 1024], 0).unwrap();
            sealed.push(std::fs::read(path).unwrap()[DATA as usize..DATA as usize + 1024].to_vec());
        }
        assert_ne!(sealed[0][..512], sealed[0][512..], "sectors have their own tweaks");
        assert_ne!(sealed[0], sealed[1], "disks have their own keys");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wrong_password_and_a_changed_header_are_refused() {
        let dir = directory("header");
        let path = dir.join("a.nenc");
        create(&path, 4 * CLUSTER, PASSWORD, ROUNDS).unwrap();
        let refused = |password: &[u8]| {
            let e = unlock(&file(&path), password).err().expect("opened");
            (e.kind(), e.to_string())
        };
        assert_eq!(refused(b"correct horse battery stapl").0, ErrorKind::PermissionDenied);
        assert_eq!(refused(b"").0, ErrorKind::PermissionDenied);

        let good = std::fs::read(&path).unwrap();
        // The size, the rounds, the salt, the wrapped key and the HMAC itself.
        for at in [32 + 2, 24, 40, 72, 100, 143, 144, 175] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            std::fs::write(&path, &bad).unwrap();
            // The second copy still opens it.
            unlock(&file(&path), PASSWORD).unwrap();
            bad[SECOND_HEADER as usize + at] ^= 1;
            std::fs::write(&path, &bad).unwrap();
            let (_, said) = refused(PASSWORD);
            assert!(said.contains("damaged"), "byte {at}: {said}");
        }
        // A size changed in the first copy only is not taken up: the disk is the size that the password vouched for.
        let mut bad = good.clone();
        bad[32 + 4] = 1;
        std::fs::write(&path, &bad).unwrap();
        assert_eq!(open(&path, PASSWORD).unwrap().size(), 4 * CLUSTER);
        // Rounds that would take hours are not tried.
        let mut bad = good.clone();
        for copy in [0, SECOND_HEADER as usize] {
            bad[copy + 24..copy + 28].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        std::fs::write(&path, &bad).unwrap();
        assert_eq!(refused(PASSWORD).0, ErrorKind::InvalidData);
        std::fs::write(&path, [0; 8192]).unwrap();
        assert_eq!(refused(PASSWORD).0, ErrorKind::InvalidData);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_password_keeps_the_data_and_ends_the_old_one() {
        let dir = directory("passwd");
        let path = dir.join("a.nenc");
        create(&path, 4 * CLUSTER, PASSWORD, ROUNDS).unwrap();
        open(&path, PASSWORD).unwrap().write(b"kept", 100).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(change_password(&file(&path), b"not it", b"another password", ROUNDS).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        change_password(&file(&path), PASSWORD, b"another password", ROUNDS).unwrap();
        assert!(unlock(&file(&path), PASSWORD).is_err());
        let mut got = [0; 4];
        open(&path, b"another password").unwrap().read(&mut got, 100).unwrap();
        assert_eq!(&got, b"kept");
        assert_eq!(std::fs::read(&path).unwrap()[DATA as usize..], before[DATA as usize..], "no data was rewritten");

        let bigger = 100 * CLUSTER;
        assert!(grow(&file(&path), CLUSTER, b"another password", ROUNDS).is_err());
        grow(&file(&path), bigger, b"another password", ROUNDS).unwrap();
        let mut disk = open(&path, b"another password").unwrap();
        assert_eq!(disk.size(), bigger);
        disk.read(&mut got, 100).unwrap();
        assert_eq!(&got, b"kept");
        disk.write(b"far", bigger - 3).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_password_change_cut_off_between_the_copies_is_finished_by_the_new_password() {
        let dir = directory("cut-passwd");
        let path = dir.join("a.nenc");
        create(&path, 4 * CLUSTER, PASSWORD, ROUNDS).unwrap();
        let old = headers(&file(&path)).unwrap()[1];
        change_password(&file(&path), PASSWORD, b"another password", ROUNDS).unwrap();
        file(&path).write_all_at(&old, SECOND_HEADER).unwrap();
        // The old password changes nothing: it must not undo the new one.
        let cut = std::fs::read(&path).unwrap();
        repair_second_header(&file(&path), PASSWORD).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), cut);
        assert!(unlock(&file(&path), PASSWORD).is_ok());
        repair_second_header(&file(&path), b"another password").unwrap();
        assert!(unlock(&file(&path), PASSWORD).is_err());
        assert!(unlock(&file(&path), b"another password").is_ok());
        let both = headers(&file(&path)).unwrap();
        assert_eq!(both[0], both[1]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_header_asking_for_absurd_rounds_is_refused_with_a_clear_error_before_any_work() {
        let dir = directory("rounds");
        let path = dir.join("a.nenc");
        create(&path, 4 * CLUSTER, PASSWORD, ROUNDS).unwrap();
        let mut bytes = [0; HEADER];
        std::fs::File::open(&path).unwrap().read_exact_at(&mut bytes, 0).unwrap();
        let started = std::time::Instant::now();
        for rounds in [MOST_ROUNDS + 1, u32::MAX] {
            bytes[24..28].copy_from_slice(&rounds.to_le_bytes());
            let error = Header::parse(&bytes).err().expect("absurd rounds were taken");
            assert!(error.to_string().contains("rounds of key derivation"), "{error}");
        }
        bytes[24..28].copy_from_slice(&MOST_ROUNDS.to_le_bytes());
        assert!(Header::parse(&bytes).is_ok());
        assert!(started.elapsed().as_secs() < 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
