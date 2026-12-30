//! The file a suspended machine waits in, next to its disk (see `docs/suspend-plan.md`).
//!
//! It holds the whole of the guest's memory, secrets included, so only the user may read it. It is used once: the
//! guest runs on from it and changes its disk, after which going back to the same memory would corrupt the disk's
//! filesystem.
//!
//! Beside an encrypted disk all but the file's first 12 bytes is sealed (see [`notvm_devices::sealed`]), and it
//! names what the UEFI variables and the TPM held, so that others are not put beside the memory.

use notvm_core::boot::NVRAM_SIZE;
use notvm_core::bus::Bus;
use notvm_core::cpus::Processors;
use notvm_core::hardware::{V1_1, V1_2, V1_4, V1_5, V1_6};
use notvm_core::ramfile;
use notvm_core::state::{Reader, Writer};
use notvm_devices::sealed::{self, Purpose, Sealer};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"notvmsus";
/// The layout of the file. What the devices and processors put in it is told by [`WRITTEN_BY_1_6`].
const VERSION: u32 = 4;
/// The same layout, for a machine shown [`V1_1`] or later: 1.0.0 does not have that hardware, and has to
/// refuse the file instead of running the guest on without it.
const WITH_HARDWARE_1_1: u32 = 5;
/// The same again for [`V1_2`] or later, which 1.1.0 does not have: it would take the hardware for [`V1_1`]'s.
const WITH_HARDWARE_1_2: u32 = 6;
/// The layout for a machine with more than one monitor, whatever its hardware: the header says how many, and the
/// display adapter's state has each. No release that reads it lacks [`V1_2`]; hardware newer than that needs another
/// number here too. A machine with one monitor is written as before.
const WITH_MONITORS: u32 = 7;
/// Sealed: what an encrypted disk's machine writes, and all it reads. A number no release without sealing knows,
/// whatever the hardware, and its header always says how many monitors there are.
const SEALED: u32 = 8;
/// Set in the number, whichever it is, for a machine shown [`V1_4`] or later: the layout is that number's, and no
/// release without that hardware knows the sum, so none runs such a guest on with other hardware.
const HARDWARE_1_4: u32 = 0x100;
/// Set in place of [`HARDWARE_1_4`] for a machine shown [`V1_5`] or later: 1.3.0 and 1.4.0 know that one, and would run
/// the guest on without its media keys.
const HARDWARE_1_5: u32 = 0x200;
/// Set in place of the two above for a machine shown [`V1_6`] or later. The guest running on is the same without it, but
/// a notvm that lacks the hardware would start it with another firmware the next time it restarts.
const HARDWARE_1_6: u32 = 0x400;
/// Set in every number this release writes, beside the one for the hardware: the layout of the file is the same, and
/// what two of the devices keep is not (a shared folder has a number for each file, and a device whose Bus Master bit
/// is off says so). 1.5.1 and older would take that for damage, or for other devices.
///
/// Whoever changes what a device or a processor saves takes the next bit in place of this one, so that the releases
/// before say who wrote the file. The tests named `what_is_saved_is_pinned` fail until that is done.
const WRITTEN_BY_1_6: u32 = 0x800;
/// The one before the second disk was told of, still resumable: its header goes from the disk straight to the low bank.
const WITHOUT_SECOND: u32 = 3;
/// The one before the low bank of memory, still resumable: its header ends before saying how large that is.
const OLDER: u32 = 2;
/// The most a part other than memory can be: a damaged length must not make us allocate without end.
const LARGEST_PART: u64 = 1 << 30;
/// The same for the devices' part, which has the guest's pictures from the Mac's GPU in it.
const LARGEST_DEVICES: u64 = LARGEST_PART + notvm_devices::virtio_gpu::MOST_SAVED as u64;

/// What a machine is made of. It can only carry on as the same one.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub cpus: u32,
    pub memory_mb: u64,
    /// The screen's size, or nothing for a machine without one.
    pub screen: (u32, u32),
    /// How many monitors the display adapter has, each of that size at the start.
    pub monitors: u32,
    pub firmware: bool,
    pub tpm: bool,
    /// 3D acceleration and Vulkan, as asked for.
    pub accelerated: bool,
    pub vulkan: bool,
    /// How much of the memory is in the low bank.
    pub low_mb: u64,
    /// The second disk, which the memory of a system that has it open belongs to as well. Where it is may change.
    pub second: Option<PathBuf>,
}

pub fn file_of(disk: &Path) -> PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(".suspend");
    name.into()
}

/// Where a saved state is written until it is whole.
fn partial_of(disk: &Path) -> PathBuf {
    let mut name = file_of(disk).into_os_string();
    name.push(".partial");
    name.into()
}

/// Remove what is left of a suspend that the process did not live to finish: as large as the machine's memory, and of
/// no use. Only for whoever holds the disk's lock, as no other can then be writing it.
pub fn remove_unfinished(disk: &Path) {
    let _ = fs::remove_file(partial_of(disk));
}

/// What tells whether the disk has been written to: its length and when it last changed.
fn stamp(disk: &Path) -> io::Result<[u64; 3]> {
    let m = fs::metadata(disk)?;
    Ok([m.len(), m.mtime() as u64, m.mtime_nsec() as u64])
}

/// The same for the second disk, in whole seconds: it may be on a drive that keeps times no finer than two, and be
/// plugged in again since. Another machine takes longer than that to start.
const SECOND_SLACK: u64 = 2;

fn second_stamp(shape: &Shape) -> io::Result<Option<[u64; 2]>> {
    shape.second.as_deref().map(|disk| stamp(disk).map(|[length, seconds, _]| [length, seconds])).transpose()
}

fn part(out: &mut (impl Write + ?Sized), data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u64).to_le_bytes())?;
    out.write_all(data)
}

fn read_part(input: &mut impl Read) -> io::Result<Vec<u8>> {
    read_up_to(input, LARGEST_PART)
}

fn read_devices(input: &mut impl Read) -> io::Result<Vec<u8>> {
    read_up_to(input, LARGEST_DEVICES)
}

fn read_up_to(input: &mut impl Read, most: u64) -> io::Result<Vec<u8>> {
    let mut length = [0; 8];
    input.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    if length > most {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Not allocated before it is there: a length that the file does not back is an end of file, not a gigabyte.
    let mut data = Vec::new();
    input.take(length).read_to_end(&mut data)?;
    if data.len() as u64 != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(data)
}

/// What the variables and the TPM beside `disk` hold, told apart from anything else by the disk's key. Nothing is
/// all zeros.
fn beside_digests(disk: &Path, key: &Sealer) -> io::Result<[[u8; 32]; 2]> {
    let digest = |ending: &str| -> io::Result<[u8; 32]> {
        let mut name = disk.as_os_str().to_owned();
        name.push(ending);
        let path = PathBuf::from(name);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok([0; 32]),
            Err(e) => return Err(e),
        };
        // What is inside, not how it was sealed this time. One that does not open is taken as it lies.
        let inside = match ending {
            ".nvram" => sealed::load_flash(&File::open(&path)?, key, NVRAM_SIZE as usize).map(|(image, _)| image),
            _ => key.open(Purpose::Tpm, &bytes),
        };
        Ok(key.digest(&inside.unwrap_or(bytes)))
    };
    Ok([digest(".nvram")?, digest(".tpm")?])
}

/// Write a held, frozen machine to the file of `disk`. The file appears whole or not at all.
/// `hardware` is the revision the machine is shown.
pub fn write(
    disk: &Path,
    shape: &Shape,
    hardware: u32,
    processors: &Processors,
    bus: &Bus,
    memories: &[&[u8]],
) -> Result<(), String> {
    write_after(disk, shape, hardware, processors, bus, memories, || Ok(()))
}

/// The same, with `prepare` run once the devices have written out what they held and before `disk` is looked at: a
/// fork copies the running machine's files to `disk` then.
pub fn write_after(
    disk: &Path,
    shape: &Shape,
    hardware: u32,
    processors: &Processors,
    bus: &Bus,
    memories: &[&[u8]],
    prepare: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    write_with(sealed::current(), disk, shape, hardware, processors, bus, memories, prepare)
}

#[allow(clippy::too_many_arguments)]
fn write_with(
    key: Option<&Sealer>,
    disk: &Path,
    shape: &Shape,
    hardware: u32,
    processors: &Processors,
    bus: &Bus,
    memories: &[&[u8]],
    prepare: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    // The devices first: saving them writes out what they still hold for the disk.
    let mut devices = Writer::default();
    bus.save(&mut devices)?;
    if devices.0.len() as u64 > LARGEST_DEVICES {
        return Err("the machine's devices hold more than can be kept; close programs in it and try again".into());
    }
    prepare()?;
    let mut header = Writer::default();
    header.u32(shape.cpus);
    header.u64(shape.memory_mb);
    header.u32(shape.screen.0);
    header.u32(shape.screen.1);
    header.bool(shape.firmware);
    header.bool(shape.tpm);
    header.bool(shape.accelerated);
    header.bool(shape.vulkan);
    let mut low = Writer::default();
    low.u64(shape.low_mb);
    let mut cpus = Writer::default();
    processors.save(&mut cpus);

    let target = file_of(disk);
    let partial = partial_of(disk);
    let written = (|| {
        stamp(disk)?.iter().for_each(|&v| header.u64(v));
        let second = second_stamp(shape).map_err(|e| {
            io::Error::new(e.kind(), format!("the second disk, renamed, moved or unplugged since the start: {e}"))
        })?;
        header.bool(second.is_some());
        second.unwrap_or_default().iter().for_each(|&v| header.u64(v));
        if shape.monitors > 1 || key.is_some() {
            header.u32(shape.monitors);
        }
        if let Some(key) = key {
            beside_digests(disk, key)?.iter().for_each(|digest| header.0.extend_from_slice(digest));
        }
        // Last, where `low_memory` looks for it.
        header.0.extend_from_slice(&low.0);
        let _ = fs::remove_file(&partial);
        let mut file = File::options().write(true).create_new(true).mode(0o600).open(&partial)?;
        file.write_all(MAGIC)?;
        let version = match hardware {
            _ if key.is_some() => SEALED,
            _ if shape.monitors > 1 => WITH_MONITORS,
            V1_2.. => WITH_HARDWARE_1_2,
            V1_1.. => WITH_HARDWARE_1_1,
            _ => VERSION,
        };
        let newest = match hardware {
            V1_6.. => HARDWARE_1_6,
            V1_5.. => HARDWARE_1_5,
            V1_4.. => HARDWARE_1_4,
            _ => 0,
        };
        file.write_all(&(version | newest | WRITTEN_BY_1_6).to_le_bytes())?;
        let body = |out: &mut dyn Write| -> io::Result<()> {
            for data in [&header.0, &cpus.0, &devices.0] {
                part(out, data)?;
            }
            for memory in memories {
                ramfile::write(&mut &mut *out, memory)?;
            }
            Ok(())
        };
        match key {
            Some(key) => {
                let mut out = key.writer(Purpose::Suspend, &mut file)?;
                body(&mut out)?;
                out.finish()?;
            }
            None => body(&mut file)?,
        }
        file.sync_all()?;
        fs::rename(&partial, &target)
    })();
    written.map_err(|e: io::Error| {
        let _ = fs::remove_file(&partial);
        format!("cannot write {}: {e}", target.display())
    })
}

/// The layout a number says, without what it adds for the hardware and for the release that wrote it. A number with the
/// additions of two revisions is none of ours, and stays one that nothing knows.
fn layout(number: u32) -> u32 {
    let number = number & !WRITTEN_BY_1_6;
    match number & (HARDWARE_1_4 | HARDWARE_1_5 | HARDWARE_1_6) {
        added @ (HARDWARE_1_4 | HARDWARE_1_5 | HARDWARE_1_6) => number & !added,
        _ => number,
    }
}

/// How large the low bank was on the machine that is waiting on `disk`, if one is: its memory has to be laid out that
/// way again, whatever a machine started afresh would get. A file that cannot be read is left for `open` to refuse.
pub fn low_memory(disk: &Path) -> Option<u64> {
    low_memory_with(sealed::current(), disk)
}

fn low_memory_with(key: Option<&Sealer>, disk: &Path) -> Option<u64> {
    let mut file = File::open(file_of(disk)).ok()?;
    let mut start = [0; 12];
    file.read_exact(&mut start).ok()?;
    if start[..8] != MAGIC[..] {
        return None;
    }
    let version = layout(u32::from_le_bytes(start[8..].try_into().unwrap()));
    let header = match (key, version) {
        (None, OLDER) => return Some(0),
        (None, VERSION | WITHOUT_SECOND | WITH_HARDWARE_1_1 | WITH_HARDWARE_1_2 | WITH_MONITORS) => {
            read_part(&mut file).ok()?
        }
        (Some(key), SEALED) => read_part(&mut key.reader(Purpose::Suspend, BufReader::new(file)).ok()?).ok()?,
        _ => return None,
    };
    let last = header.len().checked_sub(8)?;
    Some(u64::from_le_bytes(header[last..].try_into().unwrap()))
}

/// A saved machine, read up to its memory.
pub struct Saved {
    pub processors: Processors,
    devices: Vec<u8>,
    rest: Box<dyn Read>,
}

/// The saved state of `disk`, if there is one and a machine of this shape can carry on from it.
pub fn open(disk: &Path, shape: &Shape) -> Result<Option<Saved>, String> {
    open_with(sealed::current(), disk, shape)
}

fn open_with(key: Option<&Sealer>, disk: &Path, shape: &Shape) -> Result<Option<Saved>, String> {
    let path = file_of(disk);
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let refuse =
        |why: &str| format!("cannot resume from {}: {why}. --discard-state starts the machine afresh", path.display());
    let mut rest = BufReader::new(file);
    let mut start = [0; 12];
    rest.read_exact(&mut start).map_err(|_| refuse("it is cut short"))?;
    let number = u32::from_le_bytes(start[8..].try_into().unwrap());
    let version = layout(number);
    let versions = [SEALED, WITH_MONITORS, WITH_HARDWARE_1_2, WITH_HARDWARE_1_1, VERSION, WITHOUT_SECOND, OLDER];
    let known = match number & !version {
        0 => &versions[..],
        // The two oldest are written no more, and the hardware of an addition is newer than what 4 and 5 are for.
        WRITTEN_BY_1_6 => &versions[..5],
        _ => &versions[..3],
    };
    if start[..8] != MAGIC[..] || !known.contains(&version) {
        // The app knows the last sentence by its words, and says where that is done in it.
        return Err(format!(
            "cannot resume from {}: another version of notvm wrote it. Resume the machine in that version, which is \
             probably a newer one. --discard-state starts it afresh and loses what was not saved",
            path.display()
        ));
    }
    let mut rest: Box<dyn Read> = match (key, version == SEALED) {
        (Some(key), true) => Box::new(key.reader(Purpose::Suspend, rest).map_err(|_| refuse("it is cut short"))?),
        (None, false) => Box::new(rest),
        (Some(_), false) => return Err(refuse("it is not encrypted, and so not one of this encrypted disk's")),
        (None, true) => return Err(refuse("it is encrypted, and this disk is not")),
    };
    let damaged = |_| refuse("it is damaged");
    let header = read_part(&mut rest).map_err(damaged)?;
    let cpus = read_part(&mut rest).map_err(damaged)?;
    let devices = read_devices(&mut rest).map_err(damaged)?;

    let mut r = Reader::new(&header);
    let saved = (|| {
        let mut shape = Shape {
            cpus: r.u32()?,
            memory_mb: r.u64()?,
            screen: (r.u32()?, r.u32()?),
            monitors: 1,
            firmware: r.bool()?,
            tpm: r.bool()?,
            accelerated: r.bool()?,
            vulkan: r.bool()?,
            low_mb: 0,
            second: None,
        };
        let then = [r.u64()?, r.u64()?, r.u64()?];
        let second = match version {
            SEALED | VERSION | WITH_HARDWARE_1_1 | WITH_HARDWARE_1_2 | WITH_MONITORS => {
                Some((r.bool()?, [r.u64()?, r.u64()?]))
            }
            _ => None,
        };
        if version == WITH_MONITORS || version == SEALED {
            shape.monitors = r.u32()?;
        }
        let mut beside = [[0; 32]; 2];
        if version == SEALED {
            for byte in beside.iter_mut().flatten() {
                *byte = r.u8()?;
            }
        }
        if version != OLDER {
            shape.low_mb = r.u64()?;
        }
        Ok::<_, String>((shape, then, second, beside))
    })()
    .map_err(|e| refuse(&e))?;
    let (was, then, second, beside) = saved;
    if was.monitors != shape.monitors {
        return Err(refuse(&format!("the machine was suspended with --monitors {}", was.monitors)));
    }
    if was != (Shape { second: None, ..shape.clone() }) {
        return Err(refuse(&format!(
            "the machine was suspended with {} processors and {} MiB, or another screen, firmware or 3D setting",
            was.cpus, was.memory_mb
        )));
    }
    if stamp(disk).map_err(|e| refuse(&e.to_string()))? != then {
        return Err(refuse("the disk has changed since"));
    }
    if let Some(key) = key {
        if beside_digests(disk, key).map_err(|e| refuse(&e.to_string()))? != beside {
            return Err(refuse("the UEFI variables or the TPM's state beside the disk have changed since"));
        }
    }
    if let Some((had, [length, seconds])) = second {
        let now = second_stamp(shape).map_err(|e| refuse(&format!("the second disk: {e}")))?;
        match now {
            None if had => return Err(refuse("the machine was suspended with a second disk")),
            Some(_) if !had => return Err(refuse("the machine was suspended without a second disk")),
            Some([l, s]) if l != length || s.abs_diff(seconds) > SECOND_SLACK => {
                // Not let through: a write made a whole number of hours later would look the same.
                return Err(refuse(
                    "the second disk has changed since, or is another one (a FAT drive also looks so after the \
                     Mac's time zone or summer time changes, and resumes once plugged in again under the old one)",
                ));
            }
            _ => {}
        }
    }
    let processors = Processors::restore(&mut Reader::new(&cpus)).map_err(|e| refuse(&e))?;
    Ok(Some(Saved { processors, devices, rest }))
}

impl Saved {
    /// Give the devices and the memory theirs. The memory must be untouched.
    pub fn restore(mut self, bus: &Bus, memories: &mut [&mut [u8]]) -> Result<Processors, String> {
        for memory in memories {
            ramfile::read(&mut self.rest, memory).map_err(|e| e.to_string())?;
        }
        // Nothing may follow, and a sealed stream that lacks its last chunk says so here.
        if self.rest.read(&mut [0]).map_err(|e| e.to_string())? != 0 {
            return Err("the saved state is longer than it should be".into());
        }
        let mut r = Reader::new(&self.devices);
        bus.restore(&mut r)?;
        r.finish()?;
        Ok(self.processors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_core::hardware::{V0_9, V1_0};

    #[test]
    fn a_part_is_read_as_far_as_the_file_has_it_and_a_huge_length_is_no_allocation() {
        let mut whole = Vec::new();
        part(&mut whole, b"state").unwrap();
        assert_eq!(read_part(&mut &whole[..]).unwrap(), b"state");
        // A gigabyte claimed, ten bytes there.
        let mut short = LARGEST_PART.to_le_bytes().to_vec();
        short.extend_from_slice(&[7; 10]);
        assert_eq!(read_part(&mut &short[..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        // The devices' part has the guest's pictures in it, which come to more.
        let pictures = (3u64 << 30).to_le_bytes();
        assert_eq!(read_devices(&mut &pictures[..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        // More than the most is refused outright.
        let huge = (LARGEST_PART + 1).to_le_bytes();
        assert_eq!(read_part(&mut &huge[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read_part(&mut &[0u8; 3][..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_machine_is_written_and_only_the_same_one_reads_it() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let shape = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (0, 0),
            monitors: 1,
            firmware: true,
            tpm: false,
            accelerated: false,
            vulkan: false,
            low_mb: 256,
            second: None,
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        let memory = vec![7; 1 << 20];
        assert!(open(&disk, &shape).unwrap().is_none());
        write(&disk, &shape, V1_0, &processors, &Bus::default(), &[&memory]).unwrap();
        assert_eq!(fs::metadata(file_of(&disk)).unwrap().mode() & 0o777, 0o600);

        assert_eq!(low_memory(&disk), Some(256));
        let saved = open(&disk, &shape).unwrap().unwrap();
        let mut back = vec![0; memory.len()];
        assert_eq!(saved.restore(&Bus::default(), &mut [&mut back]).unwrap(), processors);
        assert!(back == memory);

        let other = Shape { cpus: 2, ..shape.clone() };
        assert!(open(&disk, &other).err().unwrap().contains("1 processors"));
        fs::write(&disk, "a disk, written to since").unwrap();
        assert!(open(&disk, &shape).err().unwrap().contains("changed"));
        fs::write(file_of(&disk), "nonsense of some length").unwrap();
        assert!(open(&disk, &shape).is_err());
        // One saved before there was a low bank has all its memory in one, and still opens.
        fs::write(&disk, "a disk").unwrap();
        let older = Shape { low_mb: 0, ..shape.clone() };
        write(&disk, &older, V1_0, &processors, &Bus::default(), &[&memory]).unwrap();
        let mut bytes = fs::read(file_of(&disk)).unwrap();
        bytes[8..12].copy_from_slice(&OLDER.to_le_bytes());
        // Its header is the same, without the second disk and the last number.
        let length = u64::from_le_bytes(bytes[12..20].try_into().unwrap()) - 25;
        bytes[12..20].copy_from_slice(&length.to_le_bytes());
        bytes.drain(20 + length as usize..45 + length as usize);
        fs::write(file_of(&disk), bytes).unwrap();
        assert_eq!(low_memory(&disk), Some(0));
        assert!(open(&disk, &older).unwrap().is_some());
        let left = dir.join("disk.img.suspend.partial");
        fs::write(&left, "half").unwrap();
        remove_unfinished(&disk);
        assert!(!left.exists() && file_of(&disk).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// An encrypted disk's state: nothing of it in the clear, refused beside other variables or TPM, and useless
    /// cut off anywhere.
    #[test]
    fn a_sealed_state_is_read_whole_with_its_key_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-sealed-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.nenc");
        fs::write(&disk, "a disk").unwrap();
        let key = Sealer::new(&[3; 64]);
        let tpm = dir.join("disk.nenc.tpm");
        fs::write(&tpm, key.seal(Purpose::Tpm, b"one").unwrap()).unwrap();
        let shape = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (0, 0),
            firmware: true,
            tpm: true,
            accelerated: false,
            vulkan: false,
            low_mb: 256,
            second: None,
            monitors: 1,
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        let memory = b"a secret".repeat(1 << 13);
        let save = || write_with(Some(&key), &disk, &shape, V1_2, &processors, &Bus::default(), &[&memory], || Ok(()));
        save().unwrap();
        let whole = fs::read(file_of(&disk)).unwrap();
        assert_eq!(whole[8..12], 0x808u32.to_le_bytes());
        assert!(!whole.windows(8).any(|w| w == b"a secret"));

        // None, if the file does not give the machine back whole.
        let resume = |key: Option<&Sealer>| -> Option<Vec<u8>> {
            let saved = open_with(key, &disk, &shape).ok()??;
            let mut back = vec![0; memory.len()];
            saved.restore(&Bus::default(), &mut [&mut back]).ok()?;
            Some(back)
        };
        assert!(resume(Some(&key)).unwrap() == memory);
        assert_eq!(low_memory_with(Some(&key), &disk), Some(256));
        assert!(resume(None).is_none() && low_memory_with(None, &disk).is_none());
        // 1.5.1 and older wrote the number without the mark of this release, and it is read as before.
        for number in [8u32, 0x108, 0x208] {
            let mut older = whole.clone();
            older[8..12].copy_from_slice(&number.to_le_bytes());
            fs::write(file_of(&disk), older).unwrap();
            assert!(resume(Some(&key)).unwrap() == memory, "{number:#x}");
            assert_eq!(low_memory_with(Some(&key), &disk), Some(256));
        }
        fs::write(file_of(&disk), &whole).unwrap();
        assert!(resume(Some(&Sealer::new(&[4; 64]))).is_none());
        // The same state sealed again is the same TPM; another is not.
        fs::write(&tpm, key.seal(Purpose::Tpm, b"one").unwrap()).unwrap();
        assert!(resume(Some(&key)).is_some());
        fs::write(&tpm, key.seal(Purpose::Tpm, b"two").unwrap()).unwrap();
        assert!(open_with(Some(&key), &disk, &shape).err().unwrap().contains("TPM"));
        fs::write(&tpm, key.seal(Purpose::Tpm, b"one").unwrap()).unwrap();

        for cut in (0..whole.len()).step_by(211).chain(whole.len() - 80..whole.len()) {
            fs::write(file_of(&disk), &whole[..cut]).unwrap();
            assert!(resume(Some(&key)).is_none(), "cut at {cut}");
        }
        for at in (0..whole.len()).step_by(509) {
            let mut bad = whole.clone();
            bad[at] ^= 1;
            fs::write(file_of(&disk), bad).unwrap();
            assert!(resume(Some(&key)).is_none(), "byte {at}");
        }
        // One in the clear is not this disk's.
        write_with(None, &disk, &shape, V1_2, &processors, &Bus::default(), &[&memory], || Ok(())).unwrap();
        assert!(open_with(Some(&key), &disk, &shape).err().unwrap().contains("not encrypted"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_second_disk_written_to_or_changed_for_another_is_not_resumed_on() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-second-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (disk, second, other) = (dir.join("disk.img"), dir.join("data.img"), dir.join("other.img"));
        for file in [&disk, &second, &other] {
            fs::write(file, "a disk").unwrap();
        }
        let aged = |file: &Path, seconds: u64| {
            let when = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
            File::options().write(true).open(file).unwrap().set_modified(when).unwrap();
        };
        aged(&second, 100);
        let shape = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (0, 0),
            monitors: 1,
            firmware: true,
            tpm: false,
            accelerated: false,
            vulkan: false,
            low_mb: 256,
            second: Some(second.clone()),
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        write(&disk, &shape, V1_0, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
        assert_eq!(low_memory(&disk), Some(256));
        assert!(open(&disk, &shape).unwrap().is_some());
        // Renamed under a running machine, which still has it open: saving fails, and says what it could not find.
        let gone = Shape { second: Some(dir.join("renamed.img")), ..shape.clone() };
        let why = write(&disk, &gone, V1_0, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap_err();
        assert!(why.contains("the second disk"), "{why}");
        // Moved, and on a drive that rounds its times.
        let moved = Shape { second: Some(dir.join("moved.img")), ..shape.clone() };
        fs::rename(&second, dir.join("moved.img")).unwrap();
        aged(&dir.join("moved.img"), 101);
        assert!(open(&disk, &moved).unwrap().is_some());
        let refused = |shape: &Shape| open(&disk, shape).err().expect("refused");
        assert!(refused(&shape).contains("the second disk: "), "gone");
        assert!(refused(&Shape { second: Some(other), ..shape.clone() }).contains("another one"));
        assert!(refused(&Shape { second: None, ..shape.clone() }).contains("with a second disk"));
        fs::write(dir.join("moved.img"), "a dish").unwrap();
        assert!(refused(&moved).contains("changed since"));
        // FAT keeps local time: what looks like a write may only be another time zone.
        fs::write(dir.join("moved.img"), "a disk").unwrap();
        aged(&dir.join("moved.img"), 101 + 3600);
        assert!(refused(&moved).contains("time zone"));
        // The state itself stays for when the right disk is back.
        assert!(file_of(&disk).exists());
        // One written by 0.9.0 does not say what the second disk was, and still opens.
        let mut bytes = fs::read(file_of(&disk)).unwrap();
        bytes[8..12].copy_from_slice(&WITHOUT_SECOND.to_le_bytes());
        let length = u64::from_le_bytes(bytes[12..20].try_into().unwrap()) as usize;
        bytes.drain(20 + length - 25..20 + length - 8);
        bytes[12..20].copy_from_slice(&(length as u64 - 17).to_le_bytes());
        fs::write(file_of(&disk), bytes).unwrap();
        assert_eq!(low_memory(&disk), Some(256));
        assert!(open(&disk, &moved).unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_machine_with_two_monitors_has_a_version_of_its_own_and_wakes_with_two() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-monitors-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let shape = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (640, 480),
            monitors: 2,
            firmware: true,
            tpm: false,
            accelerated: false,
            vulkan: false,
            low_mb: 256,
            second: None,
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        for hardware in [V0_9, V1_0, V1_1, V1_2] {
            write(&disk, &shape, hardware, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
            assert_eq!(fs::read(file_of(&disk)).unwrap()[8..12], 0x807u32.to_le_bytes());
            assert_eq!(low_memory(&disk), Some(256));
            assert!(open(&disk, &shape).unwrap().is_some());
        }
        let one = Shape { monitors: 1, ..shape };
        assert!(open(&disk, &one).err().unwrap().contains("--monitors 2"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_machine_shown_newer_hardware_is_written_as_what_older_releases_refuse() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-hardware-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let shape = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (0, 0),
            monitors: 1,
            firmware: true,
            tpm: false,
            accelerated: false,
            vulkan: false,
            low_mb: 256,
            second: None,
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        // 1.0.0 reads versions 4, 3 and 2, 1.1.0 version 5 as well, and 1.5.1 all up to 8, with 0x100 and 0x200.
        let written = [
            (V0_9, 0x804u32),
            (V1_0, 0x804),
            (V1_1, 0x805),
            (V1_2, 0x806),
            (V1_4, 0x906),
            (V1_5, 0xa06),
            (V1_6, 0xc06),
        ];
        for (hardware, version) in written {
            write(&disk, &shape, hardware, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
            assert_eq!(fs::read(file_of(&disk)).unwrap()[8..12], version.to_le_bytes(), "hardware {hardware}");
            assert_eq!(low_memory(&disk), Some(256));
            let saved = open(&disk, &shape).unwrap().unwrap();
            let mut back = vec![0; 1 << 20];
            assert_eq!(saved.restore(&Bus::default(), &mut [&mut back]).unwrap(), processors);
            // As those releases wrote it, without the mark of this one: read as before.
            let mut bytes = fs::read(file_of(&disk)).unwrap();
            bytes[8..12].copy_from_slice(&(version & !0x800).to_le_bytes());
            fs::write(file_of(&disk), bytes).unwrap();
            assert_eq!(low_memory(&disk), Some(256));
            let saved = open(&disk, &shape).unwrap().unwrap();
            assert_eq!(saved.restore(&Bus::default(), &mut [&mut back]).unwrap(), processors);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_hardware_with_every_number_of_monitors_is_told_apart_and_read_back() {
        let dir = std::env::temp_dir().join(format!("notvm-suspend-kinds-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let one = Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (640, 480),
            monitors: 1,
            firmware: true,
            tpm: false,
            accelerated: false,
            vulkan: true,
            low_mb: 256,
            second: None,
        };
        let processors = Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 };
        // The header as 1.0.0 and 1.1.0 write it, field by field.
        let mut header = Vec::new();
        header.extend(1u32.to_le_bytes());
        header.extend(1u64.to_le_bytes());
        header.extend([640u32, 480].iter().flat_map(|v| v.to_le_bytes()));
        header.extend([1, 0, 0, 1]);
        header.extend(stamp(&disk).unwrap().iter().flat_map(|v| v.to_le_bytes()));
        header.extend([0; 17]);
        let low = 256u64.to_le_bytes();
        let refused = |shape: &Shape| open(&disk, shape).err().expect("refused");
        let written = [
            (V0_9, 0x804u32),
            (V1_0, 0x804),
            (V1_1, 0x805),
            (V1_2, 0x806),
            (V1_4, 0x906),
            (V1_5, 0xa06),
            (V1_6, 0xc06),
        ];
        for (hardware, of_one) in written {
            for monitors in 1..=4 {
                let shape = Shape { monitors, ..one.clone() };
                write(&disk, &shape, hardware, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
                let bytes = fs::read(file_of(&disk)).unwrap();
                // Several monitors are 7 whatever the hardware.
                let several = of_one & !0xff | 7;
                let version = if monitors > 1 { several } else { of_one };
                let count = if monitors > 1 { monitors.to_le_bytes().to_vec() } else { Vec::new() };
                let told = [&header[..], &count, &low].concat();
                let start = [&MAGIC[..], &version.to_le_bytes(), &(told.len() as u64).to_le_bytes(), &told].concat();
                assert_eq!(bytes[..start.len()], start, "hardware {hardware}, {monitors} monitors");
                // And as 1.5.1 and older wrote it, without the mark of this release.
                for number in [version, version & !0x800] {
                    let mut bytes = bytes.clone();
                    bytes[8..12].copy_from_slice(&number.to_le_bytes());
                    fs::write(file_of(&disk), bytes).unwrap();
                    assert_eq!(low_memory(&disk), Some(256));
                    let mut back = vec![0; 1 << 20];
                    let saved = open(&disk, &shape).unwrap().unwrap();
                    assert_eq!(saved.restore(&Bus::default(), &mut [&mut back]).unwrap(), processors);
                    assert!(back.iter().all(|&b| b == 7));
                }
                for other in (1..=4).filter(|&m| m != monitors) {
                    let why = refused(&Shape { monitors: other, ..one.clone() });
                    assert!(why.contains(&format!("--monitors {monitors}")), "{why}");
                }
            }
        }
        // One layout under the other's number is not taken for it.
        for (monitors, number) in [(1, 7u32), (2, 6)] {
            let shape = Shape { monitors, ..one.clone() };
            write(&disk, &shape, V1_2, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
            let mut bytes = fs::read(file_of(&disk)).unwrap();
            bytes[8..12].copy_from_slice(&number.to_le_bytes());
            fs::write(file_of(&disk), &bytes).unwrap();
            refused(&shape);
            // Nor are one after ours, and the two oldest, which this release does not write.
            for unknown in [9u32, 0x809, 0x803, 0x802, 0x103, 0x204, 0xc05] {
                bytes[8..12].copy_from_slice(&unknown.to_le_bytes());
                fs::write(file_of(&disk), &bytes).unwrap();
                let why = refused(&shape);
                assert!(why.contains("another version") && why.contains("Resume the machine in that version"), "{why}");
                assert!(why.ends_with(". --discard-state starts it afresh and loses what was not saved"), "{why}");
            }
            // Nor is a number with the additions of two revisions, or with one that comes after ours.
            for added in [0x300u32, 0x500, 0x600, 0x700, 0xb00, 0xd00, 0xf00, 0x1000, 0x1800] {
                bytes[8..12].copy_from_slice(&(number | added).to_le_bytes());
                fs::write(file_of(&disk), &bytes).unwrap();
                assert!(refused(&shape).contains("another version"), "{added:#x}");
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
