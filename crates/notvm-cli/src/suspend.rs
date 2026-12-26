//! The file a suspended machine waits in, next to its disk (see `docs/suspend-plan.md`).
//!
//! It holds the whole of the guest's memory, secrets included, so only the user may read it. It is used once: the
//! guest runs on from it and changes its disk, after which going back to the same memory would corrupt the disk's
//! filesystem.

use notvm_core::bus::Bus;
use notvm_core::cpus::Processors;
use notvm_core::hardware::{V1_1, V1_2};
use notvm_core::ramfile;
use notvm_core::state::{Reader, Writer};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"notvmsus";
/// Raised whenever what is written changes.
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
/// The one before the second disk was told of, still resumable: its header goes from the disk straight to the low bank.
const WITHOUT_SECOND: u32 = 3;
/// The one before the low bank of memory, still resumable: its header ends before saying how large that is.
const OLDER: u32 = 2;
/// The most a part other than memory can be: a damaged length must not make us allocate without end.
const LARGEST_PART: u64 = 1 << 30;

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

fn part(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u64).to_le_bytes())?;
    out.write_all(data)
}

fn read_part(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 8];
    input.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    if length > LARGEST_PART {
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
    // The devices first: saving them writes out what they still hold for the disk.
    let mut devices = Writer::default();
    bus.save(&mut devices)?;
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
        if shape.monitors > 1 {
            header.u32(shape.monitors);
        }
        // Last, where `low_memory` looks for it.
        header.0.extend_from_slice(&low.0);
        let _ = fs::remove_file(&partial);
        let mut file = File::options().write(true).create_new(true).mode(0o600).open(&partial)?;
        file.write_all(MAGIC)?;
        let version = match hardware {
            _ if shape.monitors > 1 => WITH_MONITORS,
            V1_2.. => WITH_HARDWARE_1_2,
            V1_1.. => WITH_HARDWARE_1_1,
            _ => VERSION,
        };
        file.write_all(&version.to_le_bytes())?;
        for data in [&header.0, &cpus.0, &devices.0] {
            part(&mut file, data)?;
        }
        for memory in memories {
            ramfile::write(&mut file, memory)?;
        }
        file.sync_all()?;
        fs::rename(&partial, &target)
    })();
    written.map_err(|e: io::Error| {
        let _ = fs::remove_file(&partial);
        format!("cannot write {}: {e}", target.display())
    })
}

/// How large the low bank was on the machine that is waiting on `disk`, if one is: its memory has to be laid out that
/// way again, whatever a machine started afresh would get. A file that cannot be read is left for `open` to refuse.
pub fn low_memory(disk: &Path) -> Option<u64> {
    let mut file = File::open(file_of(disk)).ok()?;
    let mut start = [0; 12];
    file.read_exact(&mut start).ok()?;
    if start[..8] != MAGIC[..] {
        return None;
    }
    if start[8..] == OLDER.to_le_bytes() {
        return Some(0);
    }
    let header = read_part(&mut file).ok()?;
    let last = header.len().checked_sub(8)?;
    [WITH_MONITORS, WITH_HARDWARE_1_2, WITH_HARDWARE_1_1, VERSION, WITHOUT_SECOND]
        .iter()
        .any(|v| start[8..] == v.to_le_bytes())
        .then(|| u64::from_le_bytes(header[last..].try_into().unwrap()))
}

/// A saved machine, read up to its memory.
pub struct Saved {
    pub processors: Processors,
    devices: Vec<u8>,
    rest: BufReader<File>,
}

/// The saved state of `disk`, if there is one and a machine of this shape can carry on from it.
pub fn open(disk: &Path, shape: &Shape) -> Result<Option<Saved>, String> {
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
    let version = u32::from_le_bytes(start[8..].try_into().unwrap());
    if start[..8] != MAGIC[..]
        || ![WITH_MONITORS, WITH_HARDWARE_1_2, WITH_HARDWARE_1_1, VERSION, WITHOUT_SECOND, OLDER].contains(&version)
    {
        return Err(refuse("another version of notvm wrote it"));
    }
    let mut next = || read_part(&mut rest).map_err(|_| refuse("it is damaged"));
    let (header, cpus, devices) = (next()?, next()?, next()?);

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
            VERSION | WITH_HARDWARE_1_1 | WITH_HARDWARE_1_2 | WITH_MONITORS => Some((r.bool()?, [r.u64()?, r.u64()?])),
            _ => None,
        };
        if version == WITH_MONITORS {
            shape.monitors = r.u32()?;
        }
        if version != OLDER {
            shape.low_mb = r.u64()?;
        }
        Ok::<_, String>((shape, then, second))
    })()
    .map_err(|e| refuse(&e))?;
    let (was, then, second) = saved;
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
            assert_eq!(fs::read(file_of(&disk)).unwrap()[8..12], 7u32.to_le_bytes());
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
        // 1.0.0 reads versions 4, 3 and 2, and 1.1.0 version 5 as well.
        for (hardware, version) in [(V0_9, 4u32), (V1_0, 4), (V1_1, 5), (V1_2, 6)] {
            write(&disk, &shape, hardware, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
            assert_eq!(fs::read(file_of(&disk)).unwrap()[8..12], version.to_le_bytes(), "hardware {hardware}");
            assert_eq!(low_memory(&disk), Some(256));
            let saved = open(&disk, &shape).unwrap().unwrap();
            let mut back = vec![0; 1 << 20];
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
        for (hardware, of_one) in [(V0_9, 4u32), (V1_0, 4), (V1_1, 5), (V1_2, 6)] {
            for monitors in 1..=4 {
                let shape = Shape { monitors, ..one.clone() };
                write(&disk, &shape, hardware, &processors, &Bus::default(), &[&vec![7; 1 << 20]]).unwrap();
                let bytes = fs::read(file_of(&disk)).unwrap();
                // Several monitors are 7 whatever the hardware; 1.1.0 reads nothing above 5.
                let version = if monitors > 1 { 7 } else { of_one };
                let count = if monitors > 1 { monitors.to_le_bytes().to_vec() } else { Vec::new() };
                let told = [&header[..], &count, &low].concat();
                let start = [&MAGIC[..], &version.to_le_bytes(), &(told.len() as u64).to_le_bytes(), &told].concat();
                assert_eq!(bytes[..start.len()], start, "hardware {hardware}, {monitors} monitors");
                assert_eq!(low_memory(&disk), Some(256));
                let mut back = vec![0; 1 << 20];
                let saved = open(&disk, &shape).unwrap().unwrap();
                assert_eq!(saved.restore(&Bus::default(), &mut [&mut back]).unwrap(), processors);
                assert!(back.iter().all(|&b| b == 7));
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
            bytes[8..12].copy_from_slice(&8u32.to_le_bytes());
            fs::write(file_of(&disk), &bytes).unwrap();
            assert!(refused(&shape).contains("another version"));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
