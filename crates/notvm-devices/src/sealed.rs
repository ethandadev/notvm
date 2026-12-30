//! What lies beside an encrypted disk and holds its machine's secrets (the UEFI variables, the TPM's state, the
//! fingerprint reader's templates, the memory of a suspended machine), encrypted and authenticated under keys made from the disk's: AES-256-CTR, then
//! HMAC-SHA256 over the ciphertext, both CommonCrypto's (see [`crate::crypto`]). `docs/encryption.md` has the format.
//!
//! The stream is a random 32-byte salt and chunks: a length (the top bit set on the last), the ciphertext, the MAC of
//! the chunk's number, that length word and the ciphertext. Nothing is given out before its MAC has been checked, and
//! a stream cut short at a chunk's end lacks the last one.
use crate::crypto::{self, Secret};
use crate::encrypted::{self, DataKey};
use crate::image::barrier;
use std::fs::{self, File};
use std::io::{self, Error, ErrorKind, Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What a sealed file that is not a suspended machine starts with.
const MAGIC: &[u8; 8] = b"NOTVMSLD";
const CHUNK: usize = 1 << 20;
const LAST: u32 = 1 << 31;
const SALT: usize = 32;
/// The most a sealed file is read as.
const LARGEST: u64 = 64 << 20;
/// Where the slots of the variables' file start: a multiple of this.
const SLOT_STEP: u64 = 64 << 10;

/// What a stream holds. Each has keys of its own, so that one is never taken for another.
#[derive(Clone, Copy)]
pub enum Purpose {
    Nvram = 1,
    Tpm = 2,
    Suspend = 3,
    Fingerprint = 4,
}

/// The key everything beside one disk is sealed with.
pub struct Sealer(Secret);

static CURRENT: OnceLock<Sealer> = OnceLock::new();
static REQUIRED: OnceLock<bool> = OnceLock::new();

/// From now on this process, which runs one machine, seals what is beside that machine's disk with `key`.
pub fn use_key(key: &DataKey) -> io::Result<()> {
    let (bytes, _, required) = encrypted::parts(key)?;
    let _ = CURRENT.set(Sealer::new(bytes));
    let _ = REQUIRED.set(required);
    Ok(())
}

/// The key of this process's machine, if its disk is encrypted.
pub fn current() -> Option<&'static Sealer> {
    CURRENT.get()
}

/// The key to seal a file of the machine's with, given what the file starts with now. None if it is to be kept in the
/// clear: the disk is not encrypted, or nothing was sealed yet and this run changes nothing (`--disposable`).
/// An error if the file is in the clear where it must not be, or sealed where no key is.
pub fn for_contents(start: &[u8]) -> io::Result<Option<&'static Sealer>> {
    decide(current(), REQUIRED.get() == Some(&true), start)
}

fn decide<'a>(key: Option<&'a Sealer>, required: bool, start: &[u8]) -> io::Result<Option<&'a Sealer>> {
    match (key, is_sealed(start)) {
        (Some(key), true) => Ok(Some(key)),
        (Some(key), false) if required && start.is_empty() => Ok(Some(key)),
        (Some(_), false) if required => Err(damaged(
            "it is not encrypted, and the encrypted disk says it was: someone put another file there. Move it away \
             to start with an empty one",
        )),
        (None, true) => Err(damaged("it is encrypted with a disk's key, and this machine's disk is not encrypted")),
        _ => Ok(None),
    }
}

pub fn is_sealed(start: &[u8]) -> bool {
    start.starts_with(MAGIC)
}

fn damaged(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

fn changed() -> Error {
    damaged("it was changed or damaged, or is another disk's")
}

/// One stream's two keys.
struct Keys {
    encrypt: Secret,
    authenticate: Secret,
}

impl Keys {
    fn chunk(&self, number: u64, word: u32, data: &[u8]) -> [u8; 32] {
        let mut covered = Vec::with_capacity(12 + data.len());
        covered.extend_from_slice(&number.to_le_bytes());
        covered.extend_from_slice(&word.to_le_bytes());
        covered.extend_from_slice(data);
        crypto::hmac_sha256(&self.authenticate, &covered)
    }

    /// The counter has the chunk's number above the 64 bits its blocks count in.
    fn crypt(&self, number: u64, data: &mut [u8]) -> io::Result<()> {
        let mut counter = [0; 16];
        counter[..8].copy_from_slice(&number.to_be_bytes());
        crypto::ctr(&self.encrypt, &counter, data)
    }
}

impl Sealer {
    /// `key` is the disk's data key.
    pub fn new(key: &[u8]) -> Sealer {
        Sealer(Secret::new(key.to_vec()))
    }

    /// HMAC as the key derivation function: a label, what the key is for, and the stream's salt.
    fn derive(&self, label: &str, purpose: u8, salt: &[u8]) -> Secret {
        let mut about = label.as_bytes().to_vec();
        about.push(purpose);
        about.extend_from_slice(salt);
        Secret::new(crypto::hmac_sha256(&self.0, &about).to_vec())
    }

    fn keys(&self, purpose: Purpose, salt: &[u8]) -> Keys {
        Keys {
            encrypt: self.derive("notvm seal encrypt", purpose as u8, salt),
            authenticate: self.derive("notvm seal authenticate", purpose as u8, salt),
        }
    }

    /// A digest of `data` that only a holder of the disk's key can make.
    pub fn digest(&self, data: &[u8]) -> [u8; 32] {
        crypto::hmac_sha256(&self.derive("notvm seal digest", 0, &[]), data)
    }

    pub fn writer<W: Write>(&self, purpose: Purpose, mut out: W) -> io::Result<Writer<W>> {
        let mut salt = [0; SALT];
        crypto::random(&mut salt)?;
        out.write_all(&salt)?;
        Ok(Writer { out, keys: self.keys(purpose, &salt), buffer: Vec::with_capacity(CHUNK), number: 0 })
    }

    pub fn reader<R: Read>(&self, purpose: Purpose, mut input: R) -> io::Result<Reader<R>> {
        let mut salt = [0; SALT];
        input.read_exact(&mut salt)?;
        Ok(Reader { input, keys: self.keys(purpose, &salt), buffer: Vec::new(), at: 0, number: 0, last: false })
    }

    /// `plain` as a sealed file.
    pub fn seal(&self, purpose: Purpose, plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut writer = self.writer(purpose, MAGIC.to_vec())?;
        writer.write_all(plain)?;
        writer.finish()
    }

    /// What a sealed file holds. What follows the stream is not looked at.
    pub fn open(&self, purpose: Purpose, sealed: &[u8]) -> io::Result<Vec<u8>> {
        let stream = sealed.strip_prefix(MAGIC).ok_or_else(changed)?;
        let mut plain = Vec::new();
        self.reader(purpose, stream).and_then(|mut r| r.read_to_end(&mut plain)).map_err(|_| changed())?;
        Ok(plain)
    }
}

pub struct Writer<W: Write> {
    out: W,
    keys: Keys,
    /// Plaintext that is not written yet: at most a chunk.
    buffer: Vec<u8>,
    number: u64,
}

impl<W: Write> Writer<W> {
    fn emit(&mut self, last: u32) -> io::Result<()> {
        let word = self.buffer.len() as u32 | last;
        self.keys.crypt(self.number, &mut self.buffer)?;
        let mac = self.keys.chunk(self.number, word, &self.buffer);
        self.out.write_all(&word.to_le_bytes())?;
        self.out.write_all(&self.buffer)?;
        self.out.write_all(&mac)?;
        self.buffer.clear();
        self.number += 1;
        Ok(())
    }

    /// Write the last chunk. Without this the stream reads as cut short.
    pub fn finish(mut self) -> io::Result<W> {
        self.emit(LAST)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Writer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buffer.len() == CHUNK {
            self.emit(0)?;
        }
        let n = data.len().min(CHUNK - self.buffer.len());
        self.buffer.extend_from_slice(&data[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

pub struct Reader<R: Read> {
    input: R,
    keys: Keys,
    buffer: Vec<u8>,
    at: usize,
    number: u64,
    last: bool,
}

impl<R: Read> Reader<R> {
    fn next(&mut self) -> io::Result<()> {
        let mut word = [0; 4];
        self.input.read_exact(&mut word)?;
        let word = u32::from_le_bytes(word);
        let length = (word & !LAST) as usize;
        if length > CHUNK {
            return Err(changed());
        }
        self.buffer.resize(length, 0);
        self.at = 0;
        let mut mac = [0; 32];
        let read = self.input.read_exact(&mut self.buffer).and_then(|()| self.input.read_exact(&mut mac));
        if read.is_err() || !crypto::same(&mac, &self.keys.chunk(self.number, word, &self.buffer)) {
            self.buffer.clear();
            return Err(changed());
        }
        self.keys.crypt(self.number, &mut self.buffer)?;
        self.number += 1;
        self.last = word & LAST != 0;
        Ok(())
    }
}

impl<R: Read> Read for Reader<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.at == self.buffer.len() && !self.last {
            self.next()?;
        }
        let n = into.len().min(self.buffer.len() - self.at);
        into[..n].copy_from_slice(&self.buffer[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// The bytes [`Sealer::seal`] makes of `length` bytes.
fn sealed_length(length: usize) -> usize {
    MAGIC.len() + SALT + length + length.div_ceil(CHUNK).max(1) * 36
}

fn slot_length(size: usize) -> u64 {
    (sealed_length(8 + size) as u64).next_multiple_of(SLOT_STEP)
}

/// The variables' flash of `size` bytes as sealed in `file`, and how often it has been written. It is kept twice,
/// and written in turn, so that a write that was cut off leaves the one before. An empty file is an erased flash.
pub fn load_flash(file: &File, key: &Sealer, size: usize) -> io::Result<(Vec<u8>, u64)> {
    let length = file.metadata()?.len();
    if length == 0 {
        return Ok((vec![0xff; size], 0));
    }
    let slot = |number: u64| {
        let mut sealed = vec![0; sealed_length(8 + size)];
        file.read_exact_at(&mut sealed, number * slot_length(size)).ok()?;
        let mut plain = key.open(Purpose::Nvram, &sealed).ok().filter(|p| p.len() == 8 + size)?;
        let written = u64::from_le_bytes(plain[..8].try_into().unwrap());
        plain.drain(..8);
        Some((plain, written))
    };
    [slot(0), slot(1)].into_iter().flatten().max_by_key(|(_, written)| *written).ok_or_else(changed)
}

/// Write the flash for the `written`th time, over the older of the two.
pub fn store_flash(file: &File, key: &Sealer, image: &[u8], written: u64) -> io::Result<()> {
    let mut plain = written.to_le_bytes().to_vec();
    plain.extend_from_slice(image);
    let sealed = key.seal(Purpose::Nvram, &plain)?;
    file.write_all_at(&sealed, written % 2 * slot_length(image.len()))?;
    // On the drive before the other slot, the one still good, is written over.
    barrier(file)
}

/// The start of the file at `path`, and whether its variables' flash is sealed: the second slot counts, for a first
/// one that a power cut left torn.
pub fn flash_start(file: &File, size: usize) -> io::Result<Vec<u8>> {
    let mut start = [0; 8];
    for at in [slot_length(size), 0] {
        let n = file.read_at(&mut start, at)?;
        if is_sealed(&start[..n]) {
            return Ok(start[..n].to_vec());
        }
    }
    let n = file.read_at(&mut start, 0)?;
    Ok(start[..n].to_vec())
}

fn read_whole(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(file) => file.take(LARGEST).read_to_end(&mut bytes).map(|_| Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Put `bytes` at `path` whole or not at all.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".sealing");
    let new = PathBuf::from(name);
    match fs::remove_file(&new) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut out = File::options().write(true).create_new(true).mode(0o600).open(&new)?;
    let done = out.write_all(bytes).and_then(|()| out.sync_all()).and_then(|()| fs::rename(&new, path));
    done.inspect_err(|_| drop(fs::remove_file(&new)))
}

fn seal_flash(path: &Path, key: &Sealer, size: usize) -> io::Result<()> {
    let mut image = match File::open(path) {
        Ok(file) if is_sealed(&flash_start(&file, size)?) => return Ok(()),
        Ok(_) => read_whole(path)?.unwrap_or_default(),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    // As the flash reads a file that is short.
    image.resize(size, 0xff);
    let mut plain = 0u64.to_le_bytes().to_vec();
    plain.append(&mut image);
    replace(path, &key.seal(Purpose::Nvram, &plain)?)
}

/// Before a machine with an encrypted disk starts: seal the variables and the TPM's state that 1.0 left in the clear,
/// then have the disk's header say so. Stopped at any point, the next start finishes it. The fingerprint reader's
/// templates, which 1.5 and older kept in the clear whatever the header says, are sealed whenever found so. `beside`
/// are those three files, in that order. `disk` is open for writing and held by nobody else, `key` is what `password`
/// unlocked it to. True if the header was rewritten, so that `key` no longer says what it says.
pub fn prepare(
    disk: &File,
    key: &DataKey,
    password: &[u8],
    beside: [&Path; 3],
    flash_size: usize,
    rounds: impl FnOnce() -> u32,
) -> io::Result<bool> {
    let [nvram, tpm, fingerprint] = beside;
    let (bytes, _, done) = encrypted::parts(key)?;
    let key = Sealer::new(bytes);
    let about = |path: &Path, e: io::Error| Error::new(e.kind(), format!("{}: {e}", path.display()));
    let seal_as = |path: &Path, purpose: Purpose| -> io::Result<()> {
        match read_whole(path)?.filter(|s| !s.is_empty() && !is_sealed(s)) {
            Some(plain) => key.seal(purpose, &plain).and_then(|s| replace(path, &s)),
            None => Ok(()),
        }
    };
    // The templates are never in the way of a start: one that is no list of them is left for the reader to put aside,
    // and one that cannot be sealed now is sealed another time.
    if let Ok(Some(plain)) = read_whole(fingerprint) {
        if !plain.is_empty() && !is_sealed(&plain) && crate::usb_fingerprint::templates_in(&plain).is_some() {
            let _ = key.seal(Purpose::Fingerprint, &plain).and_then(|s| replace(fingerprint, &s));
        }
    }
    if done {
        // Made now if it is not there, whole: a first write by the machine, cut off, would leave neither slot.
        if !nvram.exists() {
            seal_flash(nvram, &key, flash_size).map_err(|e| about(nvram, e))?;
        }
        return Ok(false);
    }
    seal_flash(nvram, &key, flash_size).map_err(|e| about(nvram, e))?;
    seal_as(tpm, Purpose::Tpm).map_err(|e| about(tpm, e))?;
    encrypted::set_state_sealed(disk, password, rounds())?;
    Ok(true)
}

/// Give a disk made from another one its variables, TPM's state and fingerprint templates, sealed with the new disk's
/// key if it has one and in the clear if not. `from` and `to` are each those three files, and what [`crate::encrypted::unlock`]
/// gave for that disk if it is encrypted. A file that is not there is left out.
pub fn carry(
    from: ([&Path; 3], Option<&DataKey>),
    to: ([&Path; 3], Option<&DataKey>),
    flash_size: usize,
) -> io::Result<()> {
    let parts = |key: Option<&DataKey>| -> io::Result<Option<(Sealer, bool)>> {
        key.map(|key| encrypted::parts(key).map(|(bytes, _, required)| (Sealer::new(bytes), required))).transpose()
    };
    let (old, new) = (parts(from.1)?, parts(to.1)?);
    let required = old.as_ref().is_some_and(|(_, required)| *required);
    let old = old.as_ref().map(|(key, _)| key);
    let new = new.as_ref().map(|(key, _)| key);
    let ([from_nvram, from_tpm, from_finger], [to_nvram, to_tpm, to_finger]) = (from.0, to.0);
    let about = |path: &Path, e: io::Error| Error::new(e.kind(), format!("{}: {e}", path.display()));
    let flash = || -> io::Result<()> {
        let file = match File::open(from_nvram) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut image = match decide(old, required, &flash_start(&file, flash_size)?)? {
            Some(key) => load_flash(&file, key, flash_size)?.0,
            None => read_whole(from_nvram)?.unwrap_or_default(),
        };
        // As the flash reads a file that is short.
        image.resize(flash_size, 0xff);
        let kept = match new {
            Some(key) => {
                let mut plain = 0u64.to_le_bytes().to_vec();
                plain.append(&mut image);
                key.seal(Purpose::Nvram, &plain)?
            }
            None => image,
        };
        replace(to_nvram, &kept)
    };
    let whole = |from: &Path, to: &Path, purpose: Purpose, required: bool| -> io::Result<()> {
        let Some(mut state) = read_whole(from)? else { return Ok(()) };
        if let Some(key) = decide(old, required, &state)?.filter(|_| !state.is_empty()) {
            state = key.open(purpose, &state)?;
        }
        match new.filter(|_| !state.is_empty()) {
            Some(key) => replace(to, &key.seal(purpose, &state)?),
            None => replace(to, &state),
        }
    };
    flash().map_err(|e| about(from_nvram, e))?;
    whole(from_tpm, to_tpm, Purpose::Tpm, required).map_err(|e| about(from_tpm, e))?;
    // Never `required`: the header's word is older than the sealing of this one. One that cannot be read or unsealed
    // is left where it is, and the new disk's machine starts without fingerprints.
    let finger = || -> io::Result<Option<Vec<u8>>> {
        let Some(state) = read_whole(from_finger)? else { return Ok(None) };
        Ok(Some(match decide(old, false, &state)?.filter(|_| !state.is_empty()) {
            Some(key) => key.open(Purpose::Fingerprint, &state)?,
            None => state,
        }))
    };
    match finger() {
        Ok(Some(plain)) => match new.filter(|_| !plain.is_empty()) {
            Some(key) => key.seal(Purpose::Fingerprint, &plain).and_then(|s| replace(to_finger, &s)),
            None => replace(to_finger, &plain),
        }
        .map_err(|e| about(to_finger, e)),
        Ok(None) => Ok(()),
        Err(e) => {
            eprintln!("notvm: the new disk's machine has no fingerprints, add them again: {}", about(from_finger, e));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> Sealer {
        Sealer::new(&[byte; 64])
    }

    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-sealed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn what_is_sealed_is_read_back_and_nothing_else_is() {
        for length in [0, 1, 100, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK] {
            let plain: Vec<u8> = (0..length).map(|i| (i * 7) as u8).collect();
            let sealed = key(1).seal(Purpose::Tpm, &plain).unwrap();
            assert_eq!(sealed.len(), sealed_length(length), "{length}");
            assert!(is_sealed(&sealed));
            assert_eq!(key(1).open(Purpose::Tpm, &sealed).unwrap(), plain);
            assert!(key(2).open(Purpose::Tpm, &sealed).is_err(), "another disk's");
            assert!(key(1).open(Purpose::Nvram, &sealed).is_err(), "another purpose");
        }
        assert_ne!(key(1).seal(Purpose::Tpm, b"same").unwrap(), key(1).seal(Purpose::Tpm, b"same").unwrap());
    }

    #[test]
    fn every_changed_byte_and_every_cut_is_noticed() {
        let sealed = key(1).seal(Purpose::Tpm, b"the measurements and the keys").unwrap();
        for at in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[at] ^= 1;
            assert!(key(1).open(Purpose::Tpm, &bad).is_err(), "byte {at}");
            assert!(key(1).open(Purpose::Tpm, &sealed[..at]).is_err(), "cut at {at}");
        }
        // Cut where a chunk ends, and two chunks changed round.
        let long = key(1).seal(Purpose::Tpm, &vec![3; CHUNK + 10]).unwrap();
        let first = MAGIC.len() + SALT;
        assert!(key(1).open(Purpose::Tpm, &long[..first + CHUNK + 36]).is_err());
        let mut twice = long[..first + CHUNK + 36].to_vec();
        twice.extend_from_slice(&long[first..first + CHUNK + 36]);
        assert!(key(1).open(Purpose::Tpm, &twice).is_err());
    }

    #[test]
    fn a_file_in_the_clear_is_refused_once_the_disk_says_it_is_sealed() {
        let key = key(1);
        let sealed = key.seal(Purpose::Tpm, b"state").unwrap();
        assert!(decide(Some(&key), true, &sealed).unwrap().is_some());
        assert!(decide(Some(&key), true, b"").unwrap().is_some());
        assert!(decide(Some(&key), true, b"variables").is_err());
        assert!(decide(Some(&key), false, b"variables").unwrap().is_none());
        assert!(decide(Some(&key), false, b"").unwrap().is_none());
        assert!(decide(None, false, b"variables").unwrap().is_none());
        assert!(decide(None, false, &sealed).is_err());
    }

    /// A write of the flash stopped after each number of its bytes leaves the flash as it was before.
    #[test]
    fn a_flash_write_cut_off_anywhere_leaves_the_one_before() {
        let dir = directory("slots");
        let path = dir.join("d.nvram");
        let file = File::options().read(true).write(true).create(true).truncate(false).open(&path).unwrap();
        let size = 256;
        assert_eq!(load_flash(&file, &key(1), size).unwrap(), (vec![0xff; size], 0));
        for written in 1..4u64 {
            store_flash(&file, &key(1), &vec![written as u8; size], written).unwrap();
        }
        let before = fs::read(&path).unwrap();
        store_flash(&file, &key(1), &vec![4; size], 4).unwrap();
        let after = fs::read(&path).unwrap();
        // The fourth write, an even one, goes over the first slot.
        let at = 0;
        for cut in 0..sealed_length(8 + size) {
            let mut torn = before.clone();
            torn.resize(torn.len().max(at + cut), 0);
            torn[at..at + cut].copy_from_slice(&after[at..at + cut]);
            fs::write(&path, &torn).unwrap();
            let file = File::open(&path).unwrap();
            assert_eq!(load_flash(&file, &key(1), size).unwrap(), (vec![3; size], 3), "cut at {cut}");
        }
        fs::write(&path, &after).unwrap();
        assert_eq!(load_flash(&File::open(&path).unwrap(), &key(1), size).unwrap(), (vec![4; size], 4));
        assert!(load_flash(&File::open(&path).unwrap(), &key(2), size).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_1_0_left_in_the_clear_is_sealed_once() {
        let dir = directory("prepare");
        let (disk, nvram, tpm) = (dir.join("d.nenc"), dir.join("d.nenc.nvram"), dir.join("d.nenc.tpm"));
        encrypted::create(&disk, 1 << 20, b"a password", 1000).unwrap();
        // As 1.0 made it: no flag.
        let file = File::options().read(true).write(true).open(&disk).unwrap();
        encrypted::clear_flags(&file, b"a password", 1000);
        fs::write(&nvram, b"variables").unwrap();
        fs::write(&tpm, b"tpm state").unwrap();
        let unlock = || encrypted::unlock(&file, b"a password").unwrap();
        assert!(!encrypted::parts(&unlock()).unwrap().2);
        let finger = dir.join("d.nenc.fingerprint");
        // Two templates, as the reader writes them: one a line, in hex.
        let [first_list, second_list] = ["00", "01"].map(|byte| format!("43{}\n", byte.repeat(79)).into_bytes());
        fs::write(&finger, &first_list).unwrap();
        let run = || prepare(&file, &unlock(), b"a password", [&nvram, &tpm, &finger], 256, || 1000).unwrap();
        assert!(run(), "the header says more now");
        let unlocked = unlock();
        let (bytes, _, done) = encrypted::parts(&unlocked).unwrap();
        assert!(done);
        let key = Sealer::new(bytes);
        let (image, _) = load_flash(&File::open(&nvram).unwrap(), &key, 256).unwrap();
        assert_eq!((&image[..9], image[9]), (&b"variables"[..], 0xff));
        assert_eq!(key.open(Purpose::Tpm, &fs::read(&tpm).unwrap()).unwrap(), b"tpm state");
        let templates = |path: &Path| key.open(Purpose::Fingerprint, &fs::read(path).unwrap()).unwrap();
        assert_eq!(templates(&finger), first_list);
        // As 1.5 left one: the header says sealed, and the templates are in the clear.
        fs::write(&finger, &second_list).unwrap();
        assert!(!run());
        assert_eq!(templates(&finger), second_list);
        // One that is no list of templates, or that is no file, does not keep the machine from starting.
        fs::write(&finger, b"damaged").unwrap();
        assert!(!run());
        assert_eq!(fs::read(&finger).unwrap(), b"damaged");
        fs::remove_file(&finger).unwrap();
        fs::create_dir(&finger).unwrap();
        assert!(!run());
        fs::remove_dir(&finger).unwrap();
        let (first, second) = (fs::read(&nvram).unwrap(), fs::read(&tpm).unwrap());
        assert!(!run(), "nothing to do, so the key need not be derived again");
        assert_eq!((fs::read(&nvram).unwrap(), fs::read(&tpm).unwrap()), (first, second));
        // Stopped between the files and the header: finished the next time, nothing sealed twice.
        encrypted::clear_flags(&file, b"a password", 1000);
        run();
        assert_eq!(key.open(Purpose::Tpm, &fs::read(&tpm).unwrap()).unwrap(), b"tpm state");
        assert!(encrypted::parts(&unlock()).unwrap().2);
        fs::remove_dir_all(dir).unwrap();
    }
}
