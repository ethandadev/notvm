//! The drive under a guest that does everything at once: several processors with several commands each under way to
//! the same few clusters, while the machine is killed, loses its power, is reset and is suspended. What every read and
//! every copy of the disk's file showed is then held against what the guest had asked for, and when.
//!
//! Every block of 512 bytes the guest writes carries the number of its write, so that a block says where it is from.
//! The rule is that of a register: once a write was answered, nothing that begins later shows what was there before
//! it, and what one read has shown no later one takes back. After a crash the same goes for what was flushed.
//!
//! `cargo test` runs a few seconds of it. `NOTVM_STRESS_SECS` says for how many seconds instead, `NOTVM_STRESS_THREADS`
//! how many processors the guest has (8), `NOTVM_STRESS_KIND` which kind of disk alone (its place in `FORMATS`),
//! `NOTVM_STRESS_LOAD` which load alone (0 to 4, see [`rounds`]), and `NOTVM_STRESS_SEED` begins with other numbers:
//!
//! ```text
//! NOTVM_STRESS_SECS=600 cargo test --release -p notvm-devices stress -- --nocapture
//! ```
use super::*;
use crate::encrypted;
use crate::fuzz::Rng;
use notvm_core::bus::{Bus, Device};
use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::fence;
use std::time::Duration;

const CLUSTER: u64 = 64 << 10;
/// Blocks in a cluster.
const PER: u64 = CLUSTER / LBA;
/// The disk's size. Its table is of two pages, and **no write can be further than this past the end of a file**.
const SIZE: u64 = 36 << 20;
/// How much of the disk an image underneath has.
const UNDER: u64 = 34 << 20;
/// The clusters the guest uses (the first, how many): on both sides of where the table's second page begins, and some
/// that no image underneath has.
const LIVE: [(u64, u64); 3] = [(0, 16), (504, 16), (556, 16)];
const LIVE_BLOCKS: usize = 48 * PER as usize;
/// The write of all that was on the disk before the guest began.
const FIRST: u32 = 1;
const NEVER: u64 = u64::MAX;
/// What no write put there.
const FOREIGN: u32 = u32::MAX;

const RAM: u64 = 0x4000_0000;
const ENTRIES: u32 = 64;
/// The most blocks in one command.
const MOST: u64 = 4 * PER;
/// Pages for a command's data, which may begin inside one.
const SLOT_PAGES: u64 = MOST * LBA / PAGE + 1;
/// One more for its list of pages.
const SLOT: u64 = (SLOT_PAGES + 1) * PAGE;
const SLOTS: usize = 6;
/// What each processor has of guest memory: its two queues, and the room for its commands.
const EACH: u64 = 2 * PAGE + SLOTS as u64 * SLOT;

fn sq_at(q: usize) -> u64 {
    RAM + 2 * PAGE + (q as u64 - 1) * EACH
}

fn cq_at(q: usize) -> u64 {
    sq_at(q) + PAGE
}

/// The place of a block among those the guest uses.
fn live(lba: u64) -> usize {
    let mut before = 0;
    for (first, n) in LIVE {
        if (first * PER..(first + n) * PER).contains(&lba) {
            return (before + lba - first * PER) as usize;
        }
        before += n * PER;
    }
    panic!("block {lba} is not one the guest uses");
}

// ---- what a block says ----

/// Word `i` of block `lba` as write `id` has it. `variant` is for memory that the guest changes meanwhile.
fn word(id: u32, lba: u64, i: usize, variant: u8) -> u64 {
    u64::from(id) << 32 | lba << 14 | (i as u64) << 8 | u64::from(variant)
}

fn block(id: u32, lba: u64, variant: u8) -> [u8; 512] {
    let mut out = [0; 512];
    for (i, w) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        *w = word(id, lba, i, variant).to_le_bytes();
    }
    out
}

/// Which write the block is from (0 if it is all zeros), and whether it is other than the write's memory was at first.
///
/// Memory that the guest changes while it is being written may arrive in part as it was and in part as it is, down to
/// the byte: macOS takes the last word of a piece of memory a byte at a time if the piece is 8 bytes longer than a
/// multiple of 16. (A C program shows it for `pwrite` and `pwritev`.) A drive may do so as well.
fn decode(lba: u64, bytes: &[u8]) -> Result<(u32, bool), String> {
    let words = || bytes.as_chunks::<8>().0.iter().map(|&w| u64::from_le_bytes(w)).enumerate();
    let is_from = |id: u32| {
        let mut changed = false;
        for (i, w) in words() {
            let whole = word(id, lba, i, 0);
            if w & !0xff != whole {
                let of_it = |(byte, whole): (&u8, &u8)| *byte == 0 || byte == whole;
                if !w.to_le_bytes()[1..].iter().zip(&whole.to_le_bytes()[1..]).all(of_it) {
                    return Err(format!("block {lba} is mixed: word {i} is {w:#x} beside write {id:#x}"));
                }
            }
            changed |= w != whole;
        }
        Ok((id, changed))
    };
    let mut last = 0;
    let mut why = None;
    for (_, w) in words().filter(|&(_, w)| w != 0) {
        // Its number may be in part there itself.
        let id = (w >> 32) as u32;
        if id != last || why.is_none() {
            match is_from(id) {
                Ok(from) => return Ok(from),
                Err(e) => why = why.or(Some(e)),
            }
        }
        last = id;
    }
    why.map_or(Ok((0, false)), Err)
}

// ---- what was asked for, and what was seen ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Read,
    Write,
    Zero,
    Discard,
    Flush,
    /// It never reached the controller: nothing may be seen of it.
    Nothing,
}

/// One command, or one range of a discard. Times are those of a clock that only counts.
#[derive(Clone, Debug)]
struct Op {
    id: u32,
    kind: Kind,
    lba: u64,
    n: u64,
    /// Before the doorbell was rung for it; after that, when the controller had it; and when its answer was seen.
    began: u64,
    taken: u64,
    ended: u64,
    ok: bool,
    fua: bool,
    /// Its memory was changed while it was under way.
    changed: bool,
    /// What a read showed of each block.
    seen: Vec<u32>,
}

impl Op {
    fn new(id: u32, kind: Kind, lba: u64, n: u64) -> Op {
        let (began, taken, ended) = (NEVER, NEVER, NEVER);
        Op { id, kind, lba, n, began, taken, ended, ok: false, fua: false, changed: false, seen: Vec::new() }
    }

    /// One that went well, between these moments.
    fn done(self, began: u64, ended: u64) -> Op {
        Op { began, taken: began, ended, ok: true, ..self }
    }
}

const READ: &str = "a read";
const KILL: &str = "a kill";
const END: &str = "the disk in the end";
const CLONE: &str = "a clone of a disk in use";
const COPY: &str = "a copy after a flush";

/// What the disk held after a crash between two moments, or what a copy did.
struct Crash {
    what: &'static str,
    from: u64,
    to: u64,
    /// When the disk's file was read, if this was put together from reads of it: from when to when each took. None for
    /// a copy that macOS made.
    reads: Vec<(u64, u64)>,
    seen: Vec<u32>,
}

/// A block that was seen to be other than its write's memory was at first.
struct Changed {
    id: u32,
    lba: u64,
    /// What showed it.
    what: &'static str,
    /// Nothing is left in it but one word.
    lone: bool,
}

/// In the number of a block with nothing left but one word that is not whole, until [`History::take_torn_for_zeros`].
const LONE: u32 = 1 << 31;

#[derive(Default)]
struct History {
    ops: Vec<Op>,
    crashes: Vec<Crash>,
    /// Writes whose blocks were seen to be other than their memory was at first.
    changed: Vec<Changed>,
    /// Clones of the disk in use that showed something in the clusters nobody wrote to, or could not be opened.
    odd_clones: usize,
    /// About the blocks that are [`FOREIGN`].
    foreign: Vec<String>,
    /// The disk's volume is of APFS and gets full, and writes fill holes in its file: those of a raw disk, and those a
    /// discard left inside a cluster of an `.ndisk`. macOS then shows what the drive had before in the places that a
    /// write is given: to a read beside that write, in a crash before it was flushed, and to anybody if it fails, until
    /// a later one goes well. (A C program without this project's code sees the same.) Nothing else is excused.
    ///
    /// With room on the volume too, a read beside a write that fills a hole shows such old places, of a raw disk and of
    /// an `.ndisk`. That is not excused: [`DiskFile`] keeps the two apart.
    shows_old_places: bool,
}

/// Something that may have made a block what it is.
#[derive(Clone, Copy, Debug)]
struct Cause {
    id: u32,
    began: u64,
    /// `NEVER` for what was not answered, or failed.
    ended: u64,
    /// Since when a crash does not undo it.
    lasting: u64,
    /// It leaves nothing of what was there: not a discard, which may do nothing, and not what failed.
    certain: bool,
    zeros: bool,
}

/// For a moment, the latest beginning among the causes whose time by `key` is before it. What had ended before that
/// beginning is gone.
struct Floor(Vec<(u64, u64)>);

impl Floor {
    fn new(causes: &[Cause], key: impl Fn(&Cause) -> u64) -> Floor {
        let mut times: Vec<_> = causes.iter().filter(|c| c.certain).map(|c| (key(c), c.began)).collect();
        times.sort_unstable();
        let mut latest = 0;
        for (_, began) in &mut times {
            latest = latest.max(*began);
            *began = latest;
        }
        Floor(times)
    }

    fn at(&self, at: u64) -> u64 {
        let n = self.0.partition_point(|&(time, _)| time < at);
        if n == 0 {
            0
        } else {
            self.0[n - 1].1
        }
    }
}

impl History {
    /// Which write each of these blocks is from.
    fn decode(&mut self, first: u64, bytes: &[u8], what: &'static str) -> Vec<u32> {
        let blocks = (first..).zip(bytes.chunks(LBA as usize));
        blocks
            .map(|(lba, bytes)| match decode(lba, bytes) {
                Ok((id, changed)) => {
                    let words = bytes.as_chunks::<8>().0.iter().filter(|w| **w != [0; 8]).count();
                    let lone = changed && words == 1;
                    self.changed.extend(changed.then_some(Changed { id, lba, what, lone }));
                    if lone {
                        id | LONE
                    } else {
                        id
                    }
                }
                Err(why) => {
                    self.foreign.push(why);
                    FOREIGN
                }
            })
            .collect()
    }

    fn append(&mut self, other: History) {
        self.ops.extend(other.ops);
        self.crashes.extend(other.crashes);
        self.changed.extend(other.changed);
        self.odd_clones += other.odd_clones;
        self.foreign.extend(other.foreign);
    }

    /// What a block of the disk can say: the numbers of this round's writes, and of what was there before.
    fn numbers(&self) -> HashSet<u32> {
        self.ops.iter().filter(|o| o.kind == Kind::Write).map(|o| o.id).chain([0, FIRST]).collect()
    }

    /// A block that the guest was changing to zeros can hold one last word of its write, and of that a part: then the
    /// number read from it is not whole. Such a block is taken for zeros, which the write allows as it was changed. Any
    /// other number stays as it was read. How many there were: in reads, in the disk's file, and in copies.
    fn take_torn_for_zeros(&mut self) -> [usize; 3] {
        let mut writes: Vec<Vec<(u32, bool)>> = vec![Vec::new(); LIVE_BLOCKS];
        for op in self.ops.iter().filter(|o| o.kind == Kind::Write) {
            (op.lba..op.lba + op.n).for_each(|lba| writes[live(lba)].push((op.id, op.changed)));
        }
        let part_of =
            |part: u32, id: u32| part.to_le_bytes().iter().zip(id.to_le_bytes()).all(|(&p, b)| p == 0 || p == b);
        let torn = |at: usize, id: u32| {
            let of = &writes[at];
            id != FIRST
                && of.iter().all(|w| w.0 != id)
                && of.iter().any(|&(whole, changed)| changed && part_of(id, whole))
        };
        let settle = |at: usize, id: &mut u32| {
            if *id != FOREIGN && *id & LONE != 0 {
                *id ^= LONE;
                if torn(at, *id) {
                    *id = 0;
                }
            }
        };
        for op in &mut self.ops {
            (op.lba..).zip(&mut op.seen).for_each(|(lba, id)| settle(live(lba), id));
        }
        for crash in &mut self.crashes {
            crash.seen.iter_mut().enumerate().for_each(|(at, id)| settle(at, id));
        }
        let mut found = [0; 3];
        self.changed.retain(|c| {
            let torn = c.lone && torn(live(c.lba), c.id);
            if torn {
                found[match c.what {
                    READ => 0,
                    KILL | END => 1,
                    _ => 2,
                }] += 1;
            }
            !torn
        });
        found
    }

    /// Hold everything that was seen against everything that was asked for. `first` says which blocks were written
    /// before it all.
    fn judge(&self, first: &[bool]) -> Result<(), String> {
        // Each flush, by when it began, with the first answer to any that began then or later.
        let mut flushes: Vec<(u64, u64)> =
            self.ops.iter().filter(|o| o.kind == Kind::Flush && o.ok).map(|o| (o.began, o.ended)).collect();
        flushes.sort_unstable();
        for i in (1..flushes.len()).rev() {
            flushes[i - 1].1 = flushes[i - 1].1.min(flushes[i].1);
        }
        let flushed = |taken: u64| {
            let n = flushes.partition_point(|&(began, _)| began <= taken);
            flushes.get(n).map_or(NEVER, |&(_, ended)| ended)
        };
        let before = |&written: &bool| {
            let id = if written { FIRST } else { 0 };
            vec![Cause { id, began: 0, ended: 0, lasting: 0, certain: true, zeros: !written }]
        };
        let mut causes: Vec<Vec<Cause>> = first.iter().map(before).collect();
        // What was read of each block: when that began and ended, and what it was.
        let mut reads: Vec<Vec<(u64, u64, u32)>> = vec![Vec::new(); first.len()];
        let mut may_change = HashSet::new();
        // The writes of each block that failed: when they began and ended.
        let mut failed: Vec<Vec<(u64, u64)>> = vec![Vec::new(); first.len()];
        for op in &self.ops {
            let blocks = || (op.lba..op.lba + op.n).map(live);
            match op.kind {
                Kind::Flush | Kind::Nothing => {}
                Kind::Read => blocks().zip(&op.seen).for_each(|(at, &id)| reads[at].push((op.began, op.ended, id))),
                Kind::Write | Kind::Zero | Kind::Discard => {
                    if op.changed {
                        may_change.insert(op.id);
                    }
                    let write = op.kind == Kind::Write;
                    let lasting = flushed(op.taken).min(if op.fua { op.ended } else { NEVER });
                    let cause = Cause {
                        id: if write { op.id } else { 0 },
                        began: op.began,
                        ended: if op.ok { op.ended } else { NEVER },
                        lasting: if op.ok { lasting } else { NEVER },
                        certain: op.ok && op.kind != Kind::Discard,
                        zeros: !write || op.changed,
                    };
                    blocks().for_each(|at| causes[at].push(cause));
                    if !op.ok && self.shows_old_places {
                        blocks().for_each(|at| failed[at].push((op.began, op.ended)));
                    }
                }
            }
        }
        let known = self.numbers();
        let wrong = |c: &&Changed| !may_change.contains(&c.id) && (c.what != CLONE || known.contains(&c.id));
        if let Some(Changed { id, lba, what, .. }) = self.changed.iter().find(wrong) {
            return Err(format!("{what}: block {lba} of write {id:#x} is not what its memory held"));
        }
        for (at, causes) in causes.iter().enumerate() {
            let fail = |what: String, to: u64| {
                let mut near: Vec<Cause> = causes.iter().filter(|c| c.began < to).copied().collect();
                near.sort_unstable_by_key(|c| c.began);
                let near = &near[near.len().saturating_sub(12)..];
                let foreign = &self.foreign[..self.foreign.len().min(5)];
                format!("block {at} of those in use: {what}; the last done to it: {near:#?}; foreign: {foreign:?}")
            };
            let possible = |id: u32, to: u64, floor: u64| {
                causes.iter().any(|c| (if id == 0 { c.zeros } else { c.id == id }) && c.began < to && c.ended >= floor)
            };
            // From when a write failed until one that began later is there for certain.
            let anything = |key: fn(&Cause) -> u64| -> Vec<(u64, u64)> {
                let good = |&(began, ended): &(u64, u64)| {
                    (began, causes.iter().filter(|c| c.certain && c.began > ended).map(key).min().unwrap_or(NEVER))
                };
                failed[at].iter().map(good).collect()
            };
            let within = |spans: &[(u64, u64)], from: u64, to: u64| spans.iter().any(|s| to > s.0 && from < s.1);
            let spans = anything(|c| c.ended);
            let beside_a_write = |from: u64, to: u64, key: fn(&Cause) -> u64| {
                causes.iter().any(|c| c.certain && c.id != 0 && c.began < to && key(c) > from)
            };
            let excused_read = |from: u64, to: u64, id| {
                id == FOREIGN && self.shows_old_places && beside_a_write(from, to, |c| c.ended)
            };
            let excused_crash = |crash: &Crash| {
                let id = crash.seen[at];
                id == FOREIGN && self.shows_old_places && beside_a_write(crash.from, crash.to, |c| c.lasting)
                    || crash.reads.iter().any(|&(from, to)| excused_read(from, to, id))
            };
            reads[at].retain(|&(from, to, id)| !within(&spans, from, to) && !excused_read(from, to, id));
            let floor = Floor::new(causes, |c| c.ended);
            for &(from, to, id) in &reads[at] {
                if !possible(id, to, floor.at(from)) {
                    return Err(fail(format!("a read from {from} to {to} shows {id:#x}"), to));
                }
            }
            let floor = Floor::new(causes, |c| c.lasting);
            let spans = anything(|c| c.lasting);
            for crash in self.crashes.iter().filter(|c| !within(&spans, c.from, c.to)) {
                let (from, to, id) = (crash.from, crash.to, crash.seen[at]);
                if crash.what == CLONE && !known.contains(&id) {
                    continue;
                }
                if !possible(id, to, floor.at(from)) && !excused_crash(crash) {
                    return Err(fail(format!("{} from {from} to {to} left {id:#x}", crash.what), to));
                }
            }
            one_after_the_other(causes, &reads[at]).map_err(|why| fail(why, NEVER))?;
        }
        Ok(())
    }
}

/// Whether there is an order of all writes of a block in which every read shows the last one before it (Gibbons and
/// Korach, "Testing Shared Memories": each write has a number of its own). A value that was certainly there from one
/// moment to a later one leaves no room for another in between. What is all zeros could be from several, so reads of
/// that are left to the other rule.
fn one_after_the_other(causes: &[Cause], reads: &[(u64, u64, u32)]) -> Result<(), String> {
    // Of each value: the first end, and the last beginning, of anything that wrote or read it.
    let mut spans: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    let mut short: Vec<(u64, u64, u32)> = Vec::new();
    for c in causes {
        if c.id != 0 {
            spans.insert(c.id, (c.ended, c.began));
        } else if c.certain {
            short.push((c.began, c.ended, 0));
        }
    }
    for &(from, to, id) in reads.iter().filter(|r| r.2 != 0) {
        let span = spans.get_mut(&id).ok_or(format!("a read shows {id:#x}, which was not written here"))?;
        *span = (span.0.min(to), span.1.max(from));
    }
    let mut held: Vec<(u64, u64, u32)> = Vec::new();
    for (id, (end, begin)) in spans {
        if end < begin {
            held.push((end, begin, id))
        } else {
            short.push((begin, end, id))
        }
    }
    held.sort_unstable();
    if let Some(w) = held.windows(2).find(|w| w[1].0 < w[0].1) {
        return Err(format!("it was {:#x} and {:#x} in turns: {w:?}", w[0].2, w[1].2));
    }
    for (begin, end, id) in short {
        let n = held.partition_point(|h| h.0 < begin);
        if n > 0 && end < held[n - 1].1 {
            return Err(format!("{id:#x}, from {begin} to {end}, came and went while it was {:?}", held[n - 1]));
        }
    }
    Ok(())
}

// ---- the disks ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    Raw,
    Encrypted,
    Alone,
    OverRaw,
    OverImage,
}

const FORMATS: [Format; 5] = [Format::Alone, Format::OverRaw, Format::OverImage, Format::Raw, Format::Encrypted];

struct Disk {
    path: PathBuf,
    /// Where copies are put together: beside the disk, or on another volume if this one gets full.
    scratch: PathBuf,
    key: Option<encrypted::DataKey>,
    under: Option<(PathBuf, Vec<u8>)>,
    /// Where in the file the data begins, after what says where it is.
    data: u64,
    /// Which blocks held something before the guest began.
    first: Vec<bool>,
}

fn open_rw(path: &Path) -> File {
    File::options().read(true).write(true).open(path).unwrap()
}

/// A new raw file of `size` bytes.
fn raw(path: &Path, size: u64) -> Image {
    let file = File::options().read(true).write(true).create_new(true).open(path).unwrap();
    file.set_len(size).unwrap();
    file.into()
}

/// Write some of the blocks in use of a disk of `size` bytes, and note which.
fn fill(image: &mut Image, size: u64, first: &mut [bool], rng: &mut Rng) {
    for (start, n) in LIVE.iter().filter(|(start, n)| (start + n) * CLUSTER <= size) {
        let mut at = start * PER;
        while at < (start + n) * PER {
            let long = [1, 8, 24, 128, 256][rng.below(5) as usize].min((start + n) * PER - at);
            if rng.below(10) < 6 {
                let data: Vec<u8> = (at..at + long).flat_map(|lba| block(FIRST, lba, 0)).collect();
                image.write(&data, at * LBA).unwrap();
                (at..at + long).for_each(|lba| first[live(lba)] = true);
            }
            at += long;
        }
    }
    image.flush().unwrap();
}

impl Disk {
    fn make(format: Format, dir: &Path, scratch: &Path, rng: &mut Rng) -> Disk {
        let name = |ending: &str| dir.join(format!("disk.{ending}"));
        let mut first = vec![false; LIVE_BLOCKS];
        let (mut key, mut under) = (None, None);
        let (path, data) = match format {
            Format::Raw => {
                drop(raw(&name("img"), if rng.below(2) == 0 { SIZE } else { 0 }));
                (name("img"), 0)
            }
            Format::Encrypted => {
                encrypted::create(&name("nenc"), SIZE, b"password", encrypted::tests::ROUNDS).unwrap();
                key = Some(encrypted::unlock(&open_rw(&name("nenc")), b"password").unwrap());
                (name("nenc"), 8 << 20)
            }
            Format::Alone => {
                image::create(&name("ndisk"), SIZE, None).unwrap();
                (name("ndisk"), 2 * CLUSTER)
            }
            Format::OverRaw | Format::OverImage => {
                let below = Path::new(if format == Format::OverRaw { "under.img" } else { "under.ndisk" });
                let at = dir.join(below);
                let mut image = if format == Format::OverRaw {
                    raw(&at, UNDER)
                } else {
                    image::create(&at, UNDER, None).unwrap();
                    Image::open(open_rw(&at), &at).unwrap()
                };
                fill(&mut image, UNDER, &mut first, rng);
                drop(image);
                if scratch != dir {
                    std::fs::copy(&at, scratch.join(below)).unwrap();
                    let time = std::fs::metadata(&at).unwrap().modified().unwrap();
                    open_rw(&scratch.join(below)).set_modified(time).unwrap();
                }
                under = Some((at.clone(), std::fs::read(&at).unwrap()));
                image::create(&name("ndisk"), SIZE, Some(below)).unwrap();
                (name("ndisk"), 2 * CLUSTER)
            }
        };
        let mut disk = Disk { path, scratch: scratch.into(), key, under, data, first };
        let long = std::fs::metadata(&disk.path).unwrap().len() > 0;
        if disk.under.is_none() && long && rng.below(2) == 0 {
            fill(&mut disk.open(), SIZE, &mut disk.first, rng);
        }
        disk
    }

    fn open(&self) -> Image {
        Image::open_with(open_rw(&self.path), &self.path, self.key.as_ref()).unwrap()
    }

    fn drive(&self, ram: &Arc<GuestRam>) -> Nvme {
        let mut n = Nvme::new(ram.clone(), self.open(), 40, |_, _| (), "model", "serial", SIZE).unwrap();
        n.set_hardware(notvm_core::hardware::V1_1);
        n
    }

    /// What each block in use is from, in the disk at `path`.
    fn look(&self, path: &Path, history: &mut History, what: &'static str) -> Result<Vec<u32>, String> {
        let image = Image::open_with(open_rw(path), path, self.key.as_ref()).map_err(|e| e.to_string())?;
        let mut seen = Vec::with_capacity(LIVE_BLOCKS);
        for (first, n) in LIVE {
            let mut bytes = vec![0xee; (n * CLUSTER) as usize];
            image.read(&mut bytes, first * CLUSTER).map_err(|e| e.to_string())?;
            seen.extend(history.decode(first * PER, &bytes, what));
            // And the clusters around them, which nobody wrote to.
            for near in [first.checked_sub(1), Some(first + n)].into_iter().flatten() {
                let mut bytes = vec![0xee; CLUSTER as usize];
                image.read(&mut bytes, near * CLUSTER).map_err(|e| e.to_string())?;
                if bytes.iter().any(|&b| b != 0) {
                    return Err(format!("something was written to cluster {near}"));
                }
            }
        }
        Ok(seen)
    }
}

/// A copy of `from` as it is at one moment, but for the latest writes: some may not have got into it yet. `false` if
/// there is no room for it.
fn clone(from: &Path, to: &Path) -> bool {
    let _ = std::fs::remove_file(to);
    let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: two names that end in a zero.
    if unsafe { libc::clonefile(name(from).as_ptr(), name(to).as_ptr(), 0) } == 0 {
        return true;
    }
    let e = std::io::Error::last_os_error();
    assert_eq!(e.raw_os_error(), Some(libc::ENOSPC), "clonefile: {e}");
    false
}

type Pages = BTreeMap<u64, [u8; 4096]>;

/// The pages of a file that are not all zeros, each as it is when it is read. As the drive reads them: not beside a
/// write to the same place, of which macOS would show more than was ever in the file.
fn contents(path: &Path) -> Pages {
    let file = DiskFile::from(File::open(path).unwrap());
    pages(&file, |bytes, at| file.read_zero_filled(bytes, at))
}

fn pages(file: &File, read: impl Fn(&mut [u8], u64) -> std::io::Result<()>) -> Pages {
    let mut out = BTreeMap::new();
    let mut at = 0;
    while let Some(data) = image::next_in_file(file, at).unwrap() {
        at = data / PAGE * PAGE;
        let mut bytes = vec![0; 256 << 10];
        read(&mut bytes, at).unwrap();
        for page in bytes.as_chunks::<4096>().0 {
            if page.iter().any(|&b| b != 0) {
                out.insert(at, *page);
            }
            at += PAGE;
        }
    }
    out
}

/// What was read of the file, and from when to when that took.
type Begun = (Pages, (u64, u64));

/// The disk's file as the drive certainly has it: what was in it when the last barrier that has finished began. Of
/// what was written since, a loss of power leaves any part, in any order.
///
/// It is read, not cloned: a clone has what the barrier put on the drive only if the barrier is as good as it says,
/// which [`Fate::kill`] is there to see.
struct Lasting {
    path: PathBuf,
    clock: Arc<AtomicU64>,
    next: AtomicU64,
    /// Of the barriers that have begun, by their numbers.
    begun: Mutex<BTreeMap<u64, Begun>>,
    now: Mutex<(u64, Pages, (u64, u64))>,
}

impl Lasting {
    fn new(path: &Path, clock: Arc<AtomicU64>) -> Lasting {
        let now = Mutex::new((0, contents(path), (0, 0)));
        Lasting { path: path.into(), clock, next: AtomicU64::new(1), begun: Mutex::default(), now }
    }
}

impl image::Watch for Lasting {
    fn begins(&self) -> u64 {
        let number = self.next.fetch_add(1, Ordering::SeqCst);
        let from = self.clock.fetch_add(1, Ordering::SeqCst);
        let pages = contents(&self.path);
        let to = self.clock.fetch_add(1, Ordering::SeqCst);
        self.begun.lock().unwrap().insert(number, (pages, (from, to)));
        number
    }

    fn done(&self, number: u64) {
        let (pages, read) = self.begun.lock().unwrap().remove(&number).unwrap();
        let mut now = self.now.lock().unwrap();
        if now.0 < number {
            *now = (number, pages, read);
        }
    }
}

// ---- the machine ----

/// The controller on the bus. The doorbells carry the number of the life it is in above their sixteen bits, so that
/// one rung for the life before a reset is told from the others, as a real guest's processors tell each other.
struct Front {
    n: Nvme,
    life: usize,
    tails: [u32; MAX_QUEUES],
    /// How many commands each queue was given in this life.
    given: [u64; MAX_QUEUES],
}

impl Device for Front {
    fn read(&mut self, off: u64, size: usize) -> u64 {
        self.n.bar_read(0, off, size)
    }

    fn write(&mut self, off: u64, size: usize, value: u64) {
        if value >> 16 != self.life as u64 {
            return;
        }
        let (q, value) = ((off - 0x1000) as usize / 8, value as u32 & 0xffff);
        if off.is_multiple_of(8) {
            self.given[q] += u64::from((value + ENTRIES - self.tails[q]) % ENTRIES);
            self.tails[q] = value;
        }
        self.n.bar_write(0, off, size, u64::from(value));
    }
}

/// How a life ended: what was in the completion queues, and how many commands each queue had been given.
struct Ended {
    queues: Vec<Vec<u8>>,
    given: [u64; MAX_QUEUES],
}

/// A write whose memory is to be changed while it is under way.
struct Target {
    id: u32,
    lba: u64,
    n: u64,
    places: Vec<(u64, u64)>,
}

#[derive(Clone, Copy, Debug)]
struct Load {
    processors: usize,
    /// The most commands each has under way.
    deep: usize,
    /// Commands small enough for the processor to carry out.
    small: bool,
    /// All of it goes to these clusters (the first, how many).
    clusters: Option<(u64, u64)>,
    /// Nearly nothing but whole pages inside a cluster, given back and written again: where macOS fills holes.
    parts: bool,
    /// The volume gets full, and commands may fail.
    full: bool,
}

struct World {
    /// In the number of each write, to tell it from what an earlier round left on the drive in the same place.
    salt: u8,
    load: Load,
    ram: Arc<GuestRam>,
    bus: Bus,
    front: Arc<Mutex<Front>>,
    clock: Arc<AtomicU64>,
    /// Held by whoever touches guest memory as a guest does, and alone by who wants to see the drive leave it alone.
    guest: RwLock<()>,
    lives: Mutex<Vec<Ended>>,
    targets: Vec<Mutex<Option<Target>>>,
    stop: AtomicBool,
    failures: AtomicU64,
}

impl World {
    /// The completion queue of processor `q`.
    fn answers(&self, q: usize) -> Vec<u8> {
        let mut bytes = vec![0; ENTRIES as usize * 16];
        self.ram.read(cq_at(q), &mut bytes);
        bytes
    }

    fn now(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst)
    }
}

/// Copy `data` to byte `at` of `places` in guest memory.
fn put(ram: &GuestRam, places: &[(u64, u64)], mut at: u64, mut data: &[u8]) {
    for &(addr, len) in places {
        if at >= len {
            at -= len;
            continue;
        }
        let n = data.len().min((len - at) as usize);
        ram.write(addr + at, &data[..n]);
        (at, data) = (0, &data[n..]);
        if data.is_empty() {
            return;
        }
    }
}

/// Have the controller begin a life, with a pair of queues for each processor.
fn start(front: &mut Front, ram: &GuestRam, processors: usize) {
    ram.write(RAM, &[0; 2 * PAGE as usize]);
    front.tails = [0; MAX_QUEUES];
    front.given = [0; MAX_QUEUES];
    let n = &mut front.n;
    // No interrupts: the processors look for themselves.
    n.bar_write(0, 0x0c, 4, 0xffff_ffff);
    n.bar_write(0, 0x24, 4, 0x003f_003f);
    n.bar_write(0, 0x28, 8, RAM);
    n.bar_write(0, 0x30, 8, RAM + PAGE);
    n.bar_write(0, 0x14, 4, 1);
    let mut tail = 0;
    for q in 1..=processors {
        ram.write(cq_at(q), &[0; PAGE as usize]);
        for (op, cdw11, at) in [(0x05, 1, cq_at(q)), (0x01, 1 | (q as u32) << 16, sq_at(q))] {
            let mut cmd = [0u8; 64];
            cmd[0] = op;
            cmd[24..32].copy_from_slice(&at.to_le_bytes());
            cmd[40..44].copy_from_slice(&(q as u32 | (ENTRIES - 1) << 16).to_le_bytes());
            cmd[44..48].copy_from_slice(&cdw11.to_le_bytes());
            ram.write(RAM + tail * 64, &cmd);
            tail += 1;
            n.bar_write(0, 0x1000, 4, tail);
            let answer = ram.read_u64(RAM + PAGE + (tail - 1) * 16 + 8);
            assert_eq!(answer >> 48, 1, "queue {q}");
        }
    }
}

/// A command under way.
struct Flight {
    cid: u16,
    /// Its place among those of this life.
    number: u64,
    slot: usize,
    ops: Range<usize>,
    places: Vec<(u64, u64)>,
}

/// One processor of the guest, with a pair of queues of its own.
struct Processor<'a> {
    world: &'a World,
    rng: Rng,
    q: usize,
    life: usize,
    tail: u32,
    head: u32,
    phase: bool,
    given: u64,
    cid: u16,
    under_way: Vec<Flight>,
    history: History,
}

impl Processor<'_> {
    fn run(mut self) -> History {
        let mut idle = Instant::now();
        loop {
            let guest = self.world.guest.read().unwrap();
            let before = self.under_way.len();
            self.look();
            if self.under_way.len() < before {
                idle = Instant::now();
            }
            let stopping = self.world.stop.load(Ordering::Relaxed);
            if stopping && self.under_way.is_empty() {
                return self.history;
            }
            let free = self.world.load.deep - self.under_way.len();
            // Sometimes one after the other, sometimes several together.
            if stopping || free == 0 || !self.under_way.is_empty() && self.rng.below(3) > 0 {
                drop(guest);
                assert!(idle.elapsed() < Duration::from_secs(60), "a command on queue {} is never answered", self.q);
                if idle.elapsed() < Duration::from_micros(30) {
                    std::hint::spin_loop();
                } else {
                    std::thread::sleep(Duration::from_micros(20));
                }
                continue;
            }
            let from = self.history.ops.len();
            let mut tails = Vec::new();
            for _ in 0..=self.rng.below(free as u64) {
                self.prepare();
                if self.rng.below(3) == 0 {
                    tails.push(self.tail);
                }
            }
            if tails.last() != Some(&self.tail) {
                tails.push(self.tail);
            }
            let changed = self.offer(from);
            // Not held on to: a command may be carried out in here.
            drop(guest);
            let began = self.world.now();
            for tail in tails {
                self.ring(self.q as u64 * 8, tail);
            }
            let taken = self.world.now();
            for op in &mut self.history.ops[from..] {
                (op.began, op.taken) = (began, taken);
                op.changed = changed == Some(op.id);
            }
            idle = Instant::now();
        }
    }

    fn ring(&self, at: u64, value: u32) {
        assert!(self.world.bus.write(0x1000 + at, 4, u64::from(value) | (self.life as u64) << 16));
    }

    /// Let the memory of one of the writes since `from` be changed while it is under way.
    fn offer(&mut self, from: usize) -> Option<u32> {
        let mut target = self.world.targets[self.q - 1].lock().unwrap();
        if target.is_some() || self.rng.below(3) > 0 {
            return None;
        }
        let ops = &self.history.ops;
        let flight = self.under_way.iter().find(|f| f.ops.start >= from && ops[f.ops.start].kind == Kind::Write)?;
        let op = &ops[flight.ops.start];
        *target = Some(Target { id: op.id, lba: op.lba, n: op.n, places: flight.places.clone() });
        Some(op.id)
    }

    /// A range of blocks to do something with.
    fn range(&mut self) -> (u64, u64) {
        let load = self.world.load;
        let rng = &mut self.rng;
        let (first, clusters) = load.clusters.unwrap_or(LIVE[rng.below(3) as usize]);
        let start = (first + rng.below(clusters)) * PER;
        let shape = if load.small { rng.below(5) } else { rng.below(12) };
        let (at, n) = match shape {
            0 | 1 => (start + rng.below(PER), 1 + rng.below(9)),
            2..=4 => (start + rng.below(PER / 8) * 8, 8 * (1 + rng.below(4))),
            5..=8 => (start, PER * (1 + rng.below(3))),
            9 | 10 => (start + rng.below(PER / 8) * 8, 8 * (1 + rng.below(MOST / 8))),
            _ => (start + rng.below(PER), 1 + rng.below(MOST)),
        };
        (at, n.min((first + clusters) * PER - at))
    }

    fn op(&mut self, kind: Kind, lba: u64, n: u64) -> u32 {
        let id = (self.q as u32) << 24 | u32::from(self.world.salt) << 16 | self.history.ops.len() as u32;
        assert!(self.history.ops.len() < 1 << 16);
        self.history.ops.push(Op::new(id, kind, lba, n));
        id
    }

    /// Put a command of some kind into the queue.
    fn prepare(&mut self) {
        let ram = self.world.ram.clone();
        let slot = (0..SLOTS).find(|s| self.under_way.iter().all(|f| f.slot != *s)).unwrap();
        let room = sq_at(self.q) + 2 * PAGE + slot as u64 * SLOT;
        let from = self.history.ops.len();
        let mut cmd = [0u8; 64];
        let mut places = Vec::new();
        let (mut at, mut n) = self.range();
        let mut choice = self.rng.below(100);
        let parts = self.world.load.parts;
        if parts {
            let skip = self.rng.below(15);
            (at, n) = (at / PER * PER + skip * 8, 8 * (1 + self.rng.below(15 - skip)));
            choice = [0, 0, 0, 0, 50, 50, 50, 75, 85, 85, 85, 85][self.rng.below(12) as usize];
        }
        match choice {
            0..=69 => {
                let write = choice < 45;
                let id = self.op(if write { Kind::Write } else { Kind::Read }, at, n);
                cmd[0] = if write { 0x01 } else { 0x02 };
                places = self.places(room, n * LBA, &mut cmd);
                let data: Vec<u8> = match write {
                    true => (at..at + n).flat_map(|lba| block(id, lba, 0)).collect(),
                    false => vec![0xee; (n * LBA) as usize],
                };
                put(&ram, &places, 0, &data);
            }
            70..=79 => {
                self.op(Kind::Flush, 0, 0);
            }
            80..=89 => {
                self.op(Kind::Zero, at, n);
                cmd[0] = 0x08;
                if parts || self.rng.below(2) == 0 {
                    cmd[51] = (DEAC >> 24) as u8;
                }
            }
            _ => {
                cmd[0] = 0x09;
                let mut ranges = vec![(at, n)];
                (0..self.rng.below(3)).for_each(|_| ranges.push(self.range()));
                for (i, &(at, n)) in ranges.iter().enumerate() {
                    self.op(Kind::Discard, at, n);
                    ram.write(room + i as u64 * 16, &(n << 32).to_le_bytes());
                    ram.write(room + i as u64 * 16 + 8, &at.to_le_bytes());
                }
                cmd[24..32].copy_from_slice(&room.to_le_bytes());
                cmd[40] = ranges.len() as u8 - 1;
                cmd[44] = 1 << 2;
            }
        }
        if matches!(cmd[0], 0x01 | 0x02 | 0x08) {
            cmd[40..48].copy_from_slice(&at.to_le_bytes());
            cmd[48..50].copy_from_slice(&(n as u16 - 1).to_le_bytes());
            if cmd[0] != 0x02 && self.rng.below(12) == 0 {
                self.history.ops[from].fua = true;
                cmd[51] |= (FUA >> 24) as u8;
            }
        }
        self.cid = self.cid.wrapping_add(1);
        cmd[2..4].copy_from_slice(&self.cid.to_le_bytes());
        cmd[4] = 1;
        ram.write(sq_at(self.q) + u64::from(self.tail) * 64, &cmd);
        self.tail = (self.tail + 1) % ENTRIES;
        self.given += 1;
        let ops = from..self.history.ops.len();
        self.under_way.push(Flight { cid: self.cid, number: self.given, slot, ops, places });
    }

    /// Room for `len` bytes, which may begin inside a page, and whose pages are in any order.
    fn places(&mut self, room: u64, len: u64, cmd: &mut [u8; 64]) -> Vec<(u64, u64)> {
        let mut pages: Vec<u64> = (1..=SLOT_PAGES).map(|p| room + p * PAGE).collect();
        if self.rng.below(2) == 0 {
            (1..pages.len()).for_each(|i| pages.swap(i, self.rng.below(i as u64 + 1) as usize));
        }
        let skip = if self.rng.below(3) == 0 { self.rng.below(PAGE / 8) * 8 } else { 0 };
        let mut places = vec![(pages[0] + skip, len.min(PAGE - skip))];
        let mut left = len - places[0].1;
        for page in &pages[1..] {
            if left == 0 {
                break;
            }
            places.push((*page, left.min(PAGE)));
            left -= left.min(PAGE);
        }
        assert_eq!(left, 0);
        for (i, (page, _)) in places[1..].iter().enumerate() {
            self.world.ram.write(room + i as u64 * 8, &page.to_le_bytes());
        }
        cmd[24..32].copy_from_slice(&places[0].0.to_le_bytes());
        let second = if places.len() == 2 { places[1].0 } else { room };
        cmd[32..40].copy_from_slice(&second.to_le_bytes());
        places
    }

    /// Take the answers that are there. If the controller was reset, those are all there will be.
    fn look(&mut self) {
        let world = self.world;
        let lives = world.lives.lock().unwrap();
        if let Some(ended) = lives.get(self.life) {
            let queue = &ended.queues[self.q - 1];
            while self.take(|at| u64::from_le_bytes(queue[at..at + 8].try_into().unwrap())) {}
            for flight in std::mem::take(&mut self.under_way) {
                let given = ended.given[self.q];
                assert!(flight.number > given, "a reset left command {} of {given} without an answer", flight.number);
                self.history.ops[flight.ops].iter_mut().for_each(|op| op.kind = Kind::Nothing);
            }
            *world.targets[self.q - 1].lock().unwrap() = None;
            self.life = lives.len();
            (self.tail, self.head, self.phase, self.given) = (0, 0, true, 0);
            return;
        }
        drop(lives);
        let queue = cq_at(self.q);
        let mut any = false;
        while self.take(|at| world.ram.read_u64(queue + at as u64)) {
            any = true;
        }
        if any && self.rng.below(4) == 0 {
            self.ring(self.q as u64 * 8 + 4, self.head);
        }
    }

    /// Take the next answer, if there is one, from the completion queue that `read` reads.
    fn take(&mut self, read: impl Fn(usize) -> u64) -> bool {
        let last = read(self.head as usize * 16 + 8);
        if (last >> 48 & 1 == 1) != self.phase {
            return false;
        }
        // What the answer is about was written before it.
        fence(Ordering::Acquire);
        self.head = (self.head + 1) % ENTRIES;
        self.phase ^= self.head == 0;
        let (cid, status) = ((last >> 32) as u16, (last >> 49) as u16);
        let i = self.under_way.iter().position(|f| f.cid == cid);
        let flight = self.under_way.swap_remove(i.unwrap_or_else(|| panic!("command {cid} was answered twice")));
        let ended = self.world.now();
        {
            let mut target = self.world.targets[self.q - 1].lock().unwrap();
            if target.as_ref().is_some_and(|t| t.id == self.history.ops[flight.ops.start].id) {
                *target = None;
            }
        }
        if status != 0 {
            assert!(self.world.load.full, "status {status:#x} for {:?}", self.history.ops[flight.ops.start]);
            self.world.failures.fetch_add(1, Ordering::Relaxed);
        }
        for i in flight.ops {
            let op = &mut self.history.ops[i];
            (op.ended, op.ok) = (ended, status == 0);
            if op.kind != Kind::Read || !op.ok {
                continue;
            }
            let mut data = Vec::with_capacity((op.n * LBA) as usize);
            for &(addr, len) in &flight.places {
                let from = data.len();
                data.resize(from + len as usize, 0);
                self.world.ram.read(addr, &mut data[from..]);
            }
            let lba = op.lba;
            self.history.ops[i].seen = self.history.decode(lba, &data, READ);
        }
        true
    }
}

/// Change the memory of writes that are under way.
fn change(world: &World, mut rng: Rng) {
    while !world.stop.load(Ordering::Relaxed) {
        let guest = world.guest.read().unwrap();
        let mut any = false;
        for target in &world.targets {
            if let Some(t) = &*target.lock().unwrap() {
                any = true;
                let lba = t.lba + rng.below(t.n);
                let variant = 1 + rng.below(255) as u8;
                let data = if rng.below(8) == 0 { [0; 512] } else { block(t.id, lba, variant) };
                put(&world.ram, &t.places, (lba - t.lba) * LBA, &data);
            }
        }
        drop(guest);
        if !any {
            std::thread::sleep(Duration::from_micros(50));
        }
    }
}

// ---- what happens to the machine ----

/// Who does it, and what came of it.
struct Fate<'a> {
    world: &'a World,
    disk: &'a Disk,
    lasting: &'a Lasting,
    rng: Rng,
    history: History,
}

impl Fate<'_> {
    fn note(&mut self, what: &'static str, path: &Path, from: u64, to: u64, reads: Vec<(u64, u64)>) {
        match self.disk.look(path, &mut self.history, what) {
            Ok(seen) => self.history.crashes.push(Crash { what, from, to, reads, seen }),
            Err(e) if what == CLONE => {
                println!("{what}: {e}");
                self.history.odd_clones += 1;
            }
            Err(e) => panic!("after {what}: {e}"),
        }
        std::fs::remove_file(path).unwrap();
    }

    /// A name for a copy in `dir`, with the ending that says the disk's kind.
    fn copy_in(&self, dir: &Path, name: &str) -> PathBuf {
        dir.join(name).with_extension(self.disk.path.extension().unwrap())
    }

    /// The process is killed: what it had flushed is there, and what it had written since may be. The file stays, and
    /// the Mac's memory of it, so it is the file that is read. No call to write or punch is cut in two by that.
    ///
    /// And another program copies the disk at that moment, as a clone. macOS can show old places in one of a file that
    /// was not flushed, which nothing here can help: [`History::judge`] counts those, and fails for all else.
    fn kill(&mut self) {
        let clone_of_it = self.copy_in(self.disk.path.parent().unwrap(), "cloned");
        let from = self.world.now();
        let file = DiskFile::from(File::open(&self.disk.path).unwrap());
        let (left, length, cloned) = {
            let _held = file.shared(0, u64::MAX).unwrap();
            let cloned = clone(&self.disk.path, &clone_of_it);
            // Not by way of `file`, whose pages are held already.
            let left = pages(&file, |bytes, at| image::read_zero_filled(&file, bytes, at));
            (left, file.metadata().unwrap().len(), cloned)
        };
        let to = self.world.now();
        let copy = self.copy_in(&self.disk.scratch, "killed");
        let Image::Raw(killed) = raw(&copy, length) else { unreachable!() };
        for (at, page) in left.iter().filter(|(at, _)| **at < length) {
            killed.write_all_at(&page[..(length - at).min(PAGE) as usize], *at).unwrap();
        }
        drop(killed);
        self.note(KILL, &copy, from, to, Vec::new());
        if cloned {
            self.note(CLONE, &clone_of_it, from, to, Vec::new());
        }
    }

    /// The disk is copied as this program does it. Nothing writes to it. The copy puts the file on the drive, but what
    /// the drive has only in memory, as an image's table, is there only if it was flushed before.
    fn copied(&mut self) {
        let copy = self.copy_in(self.disk.path.parent().unwrap(), "copied");
        match image::copy_file(&self.disk.path, &copy) {
            Ok(()) => {
                let at = self.world.now();
                self.note(COPY, &copy, at, at + 1, Vec::new());
            }
            Err(e) => {
                assert!(self.world.load.full, "{e}");
                let _ = std::fs::remove_file(&copy);
            }
        }
    }

    /// The Mac loses its power: what a barrier has put on the drive is there, and any part of what came later.
    fn cut(&mut self) {
        // No barrier is over while this is held, so that nothing is taken for lasting out of its turn.
        let lasting = self.lasting.now.lock().unwrap();
        let from = self.world.now();
        let new = contents(&self.disk.path);
        let length = std::fs::metadata(&self.disk.path).unwrap().len();
        let to = self.world.now();
        let (old, read) = (lasting.1.clone(), lasting.2);
        drop(lasting);
        let copy = self.copy_in(&self.disk.scratch, "cut");
        let Image::Raw(file) = raw(&copy, length) else { unreachable!() };
        let how = self.rng.below(5);
        for at in old.keys().chain(new.keys()).copied().collect::<BTreeSet<u64>>() {
            let lost = match how {
                0 => true,
                // What points at the data without the data, and the other way round.
                1 => at >= self.disk.data,
                2 => at < self.disk.data,
                _ => self.rng.below(2) == 0,
            };
            // Nothing past the end, should the file have become longer in between.
            if let Some(page) = if lost { &old } else { &new }.get(&at).filter(|_| at < length) {
                file.write_all_at(&page[..(length - at).min(PAGE) as usize], at).unwrap();
            }
        }
        drop(file);
        self.note("a loss of power", &copy, from, to, vec![read, (from, to)]);
    }

    /// The guest is held, and the drive brought to rest by `rest`: from then on it touches neither the guest's memory
    /// nor the disk's file. `then` goes on from there.
    fn at_rest(&mut self, rest: impl FnOnce(&mut Self, &mut Front), then: impl FnOnce(&mut Self, &mut Front)) {
        let world = self.world;
        let _guest = world.guest.write().unwrap();
        let mut front = world.front.lock().unwrap();
        rest(self, &mut front);
        // SAFETY: the guest is held, and that nothing else touches it is what is tested.
        let ram = || unsafe { world.ram.bytes() }.to_vec();
        let (memory, disk) = (ram(), contents(&self.disk.path));
        std::thread::sleep(Duration::from_micros(500 + self.rng.below(2000)));
        assert!(memory == ram(), "guest memory changed after the drive was brought to rest");
        assert!(disk == contents(&self.disk.path), "the disk changed after it was brought to rest");
        then(self, &mut front);
    }

    /// The drive is brought to rest while a processor carries out a command itself, and the guest goes on. As long as
    /// no doorbell can be rung, nothing is answered then. (Such a command takes only a moment, which [`Fate::at_rest`]
    /// hardly ever meets.)
    fn rest_beside_a_processor(&mut self) {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_millis(2) {
            let mut front = self.world.front.lock().unwrap();
            if front.n.shared.work.lock().unwrap().here > 0 {
                front.n.freeze();
                let answers = || (1..=self.world.load.processors).map(|q| self.world.answers(q)).collect::<Vec<_>>();
                let answered = answers();
                std::thread::sleep(Duration::from_micros(100));
                assert!(answered == answers(), "a command was answered after the drive was brought to rest");
                return;
            }
            drop(front);
            std::hint::spin_loop();
        }
    }

    fn reset(&mut self) {
        let processors = self.world.load.processors;
        self.at_rest(
            |_, front| front.n.bar_write(0, 0x14, 4, 0),
            |me, front| {
                let queues = (1..=processors).map(|q| me.world.answers(q)).collect();
                me.copied();
                let mut lives = me.world.lives.lock().unwrap();
                lives.push(Ended { queues, given: front.given });
                front.life = lives.len();
                start(front, &me.world.ram, processors);
            },
        );
    }

    fn flushed(&mut self, began: u64) {
        let ended = self.world.now();
        self.history.ops.push(Op::new(0, Kind::Flush, 0, 0).done(began, ended));
    }

    /// The machine is suspended. If it is to `resume`, it carries on with a new controller on the disk opened again.
    /// Whether it could be: not with the disk's volume full.
    fn suspend(&mut self, resume: bool) -> bool {
        let state = RefCell::new(None);
        self.at_rest(
            |me, front| {
                front.n.freeze();
                let began = me.world.now();
                let mut w = Writer::default();
                match front.n.save(&mut w) {
                    Ok(()) => {
                        me.flushed(began);
                        front.n.shared.disk.read().unwrap().accounted().unwrap();
                        // What is on the drive is the same, though reads would not tell if macOS kept some in memory.
                        me.kill();
                        me.copied();
                        *state.borrow_mut() = Some(w.0);
                    }
                    Err(e) => assert!(me.world.load.full, "{e}"),
                }
            },
            |me, front| {
                if let Some(state) = state.borrow().as_ref().filter(|_| resume) {
                    let mut n = me.disk.drive(&me.world.ram);
                    n.restore(&mut Reader::new(state)).unwrap();
                    front.n = n;
                }
            },
        );
        let saved = state.borrow().is_some();
        if saved {
            self.kill();
        }
        saved
    }

    /// The guest says that it shuts down, and then does not.
    fn shut_down(&mut self) {
        let mut front = self.world.front.lock().unwrap();
        let began = self.world.now();
        front.n.bar_write(0, 0x14, 4, 1 | 1 << 14);
        assert_eq!(front.n.bar_read(0, 0x1c, 4), 1 | u64::from(CSTS_SHST_COMPLETE));
        front.n.bar_write(0, 0x14, 4, 1);
        drop(front);
        // It has no way to say that it could not write.
        if !self.world.load.full {
            self.flushed(began);
        }
    }

    /// Fill the volume the disk is on, but for a little.
    fn fill(&mut self, with: &Path) {
        let mut file = File::create(with).unwrap();
        for size in [1 << 20, 4096] {
            while std::io::Write::write_all(&mut file, &vec![1; size]).is_ok() {}
        }
        let _ = file.sync_all();
        let length = file.metadata().unwrap().len();
        let _ = file.set_len(length.saturating_sub(self.rng.below(1 << 20)));
    }

    fn go_on(&mut self, lasts: Duration) {
        let filler = self.disk.path.with_file_name("filler");
        let end = Instant::now() + lasts;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_micros(500 + self.rng.below(5000)));
            if self.world.load.small {
                // As if the disk had been quick: else what is beside this test decides who carries commands out.
                self.world.front.lock().unwrap().n.shared.recent.store(0, Ordering::Relaxed);
                self.rest_beside_a_processor();
            }
            if self.world.load.full && self.rng.below(12) == 0 {
                if !filler.exists() {
                    self.fill(&filler);
                } else {
                    std::fs::remove_file(&filler).unwrap();
                }
            }
            match self.rng.below(16) {
                0..=3 => self.kill(),
                4..=9 => self.cut(),
                10..=12 => self.reset(),
                13 | 14 => drop(self.suspend(true)),
                _ => self.shut_down(),
            }
        }
        let _ = std::fs::remove_file(&filler);
    }
}

/// Kills, copies after a flush, and clones of the disk in use: those that showed old places, and all. Then
/// the torn blocks taken for zeros, in reads, in the disk's file and in copies.
type Copies = [usize; 7];

fn told([kills, copies, old, clones, reads, files, torn_copies]: Copies) -> String {
    let torn = reads + files + torn_copies;
    format!(
        "{kills} kills and {copies} copies after a flush were right; {old} of {clones} clones of a disk in use showed \
         old places; {torn} torn blocks taken for zeros ({reads} in reads, {files} in the file, {torn_copies} in copies)"
    )
}

/// Everything at once for as long as it `lasts`, on a new disk in `dir`. How many commands there were, and how many of
/// them failed, and of the copies of the disk.
fn round(format: Format, load: Load, seed: u64, lasts: Duration, dir: &Path, scratch: &Path) -> (usize, u64, Copies) {
    let mut rng = Rng::new(seed);
    let disk = Disk::make(format, dir, scratch, &mut rng);
    let clock = Arc::new(AtomicU64::new(1));
    let lasting = Arc::new(Lasting::new(&disk.path, clock.clone()));
    let watch = image::watch(&File::open(&disk.path).unwrap(), lasting.clone());
    let size = (2 * PAGE + load.processors as u64 * EACH).next_multiple_of(16 << 10);
    let ram = Arc::new(GuestRam::new(RAM, size as usize));
    let mut front = Front { n: disk.drive(&ram), life: 0, tails: [0; MAX_QUEUES], given: [0; MAX_QUEUES] };
    start(&mut front, &ram, load.processors);
    let front = Arc::new(Mutex::new(front));
    let mut bus = Bus::default();
    bus.add(0, 0x4000, front.clone());
    let world = World {
        salt: seed as u8,
        load,
        ram,
        bus,
        front,
        clock,
        guest: RwLock::new(()),
        lives: Mutex::default(),
        targets: (0..load.processors).map(|_| Mutex::new(None)).collect(),
        stop: AtomicBool::new(false),
        failures: AtomicU64::new(0),
    };
    let mut fate = Fate { world: &world, disk: &disk, lasting: &lasting, rng, history: History::default() };
    let mut all = std::thread::scope(|threads| {
        let processors: Vec<_> = (1..=load.processors)
            .map(|q| {
                let processor = Processor {
                    world: &world,
                    rng: Rng::new(seed ^ (q as u64) << 32),
                    q,
                    life: 0,
                    tail: 0,
                    head: 0,
                    phase: true,
                    given: 0,
                    cid: 0,
                    under_way: Vec::new(),
                    history: History::default(),
                };
                threads.spawn(move || processor.run())
            })
            .collect();
        threads.spawn(|| change(&world, Rng::new(!seed)));
        // The others end too if this one fails.
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fate.go_on(lasts)));
        world.stop.store(true, Ordering::Relaxed);
        let mut all = History::default();
        let mut failed = went.err();
        for processor in processors {
            match processor.join() {
                Ok(history) => all.append(history),
                Err(e) => failed = Some(e),
            }
        }
        if let Some(e) = failed {
            std::panic::resume_unwind(e);
        }
        all
    });
    // Room that was given back may take a moment to be there.
    let saved = (0..100).any(|_| {
        fate.suspend(true) || {
            std::thread::sleep(Duration::from_millis(50));
            false
        }
    });
    assert!(saved, "the disk cannot be written out");
    all.append(fate.history);
    // And what is there in the end, as one more read.
    let seen = disk.look(&disk.path, &mut all, END).unwrap();
    let (from, to) = (world.now(), world.now());
    for (first, n) in LIVE {
        let at = live(first * PER);
        let seen = seen[at..at + (n * PER) as usize].to_vec();
        all.ops.push(Op { seen, ..Op::new(0, Kind::Read, first * PER, n * PER).done(from, to) });
    }
    if let Some((path, before)) = &disk.under {
        assert!(std::fs::read(path).unwrap() == *before, "the image underneath was written to");
    }
    all.shows_old_places = load.full && format != Format::Encrypted;
    let [torn_reads, torn_files, torn_copies] = all.take_torn_for_zeros();
    all.judge(&disk.first).unwrap_or_else(|e| panic!("{e}"));
    let known = all.numbers();
    let made = |what| all.crashes.iter().filter(move |c| c.what == what);
    let copies = [
        made(KILL).count(),
        made(COPY).count(),
        all.odd_clones + made(CLONE).filter(|c| c.seen.iter().any(|id| !known.contains(id))).count(),
        all.odd_clones + made(CLONE).count(),
        torn_reads,
        torn_files,
        torn_copies,
    ];
    drop(watch);
    (all.ops.len(), world.failures.load(Ordering::Relaxed), copies)
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|v| v.parse().unwrap_or_else(|_| panic!("{name} is not a number: {v}")))
}

/// Rounds on each kind of disk and with each kind of load in turn, in folders of their own in `within`. How many
/// commands failed.
fn rounds(within: &Path, full: bool) -> u64 {
    let secs = number("NOTVM_STRESS_SECS");
    let processors = number("NOTVM_STRESS_THREADS").unwrap_or(8).clamp(1, 8) as usize;
    let seed = number("NOTVM_STRESS_SEED").unwrap_or(1);
    let lasts = Duration::from_millis(if secs.is_some() || full { 1000 } else { 150 });
    let end = secs.map(|secs| Instant::now() + Duration::from_secs(secs));
    let scratch = std::env::temp_dir().join(format!("notvm-stress-{}-{full}", std::process::id()));
    let within = if full { within.join("stress") } else { scratch.join("disk") };
    let (mut commands, mut failures, mut all) = (0, 0, Copies::default());
    let mut i = 0;
    while end.map_or(i < 25, |end| Instant::now() < end) {
        let mut rng = Rng::new(seed.wrapping_add(i).wrapping_mul(0x2545_f491_4f6c_dd1d));
        let some = |rng: &mut Rng, n: u64| {
            let (first, all) = LIVE[rng.below(3) as usize];
            Some((first + rng.below(all - n + 1), n))
        };
        let load = number("NOTVM_STRESS_LOAD").unwrap_or(i / 5 % 5);
        let (deep, small, clusters) = match load {
            0 => (4, false, None),
            1 => (2, false, some(&mut rng, 1)),
            2 => (1, true, some(&mut rng, 3)),
            3 => (6, false, some(&mut rng, 3)),
            _ => (2, false, some(&mut rng, 1)),
        };
        let load = Load { processors, deep, small, clusters, parts: load == 4, full };
        let format = FORMATS[number("NOTVM_STRESS_KIND").unwrap_or(i % 5) as usize];
        for dir in [&scratch, &within] {
            let _ = std::fs::remove_dir_all(dir);
        }
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(&within).unwrap();
        let copies = if full { &scratch } else { &within };
        let begun = Instant::now();
        let seed_of_it = rng.next();
        let done = std::panic::catch_unwind(|| round(format, load, seed_of_it, lasts, &within, copies));
        let Ok((ops, failed, of_it)) = done else {
            panic!("round {i} with NOTVM_STRESS_SEED={seed} failed: {format:?}, {load:?}");
        };
        println!(
            "round {i}: {format:?}, {ops} commands, {failed} failed, {:?}, {load:?}; {}",
            begun.elapsed(),
            told(of_it)
        );
        all.iter_mut().zip(of_it).for_each(|(all, n)| *all += n);
        commands += ops;
        failures += failed;
        i += 1;
    }
    for dir in [&scratch, &within] {
        let _ = std::fs::remove_dir_all(dir);
    }
    // Not by println!, which `cargo test` keeps to itself if all went well.
    let line = format!("the drive under stress: {i} rounds, {commands} commands, {failures} failed; {}\n", told(all));
    std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes()).unwrap();
    failures
}

#[test]
fn nothing_is_lost_mixed_or_old_whatever_happens_at_once() {
    assert_eq!(rounds(&std::env::temp_dir(), false), 0);
}

/// Run by hand with `NOTVM_TEST_VOLUME` naming a folder on a small volume of its own (a disk image of about 200 MB, of
/// APFS), which this fills again and again.
#[test]
#[ignore = "needs a small volume of its own"]
fn nothing_flushed_is_lost_on_a_volume_that_gets_full() {
    let volume = PathBuf::from(std::env::var_os("NOTVM_TEST_VOLUME").expect("NOTVM_TEST_VOLUME"));
    assert!(rounds(&volume, true) > 0, "the volume never filled");
}

/// The rules themselves, on a few commands to one block.
#[test]
fn what_cannot_be_is_told_from_what_can() {
    let write = |id, began, ended| Op::new(id, Kind::Write, 0, 1).done(began, ended);
    let read = |id, began, ended| Op { seen: vec![id], ..Op::new(0, Kind::Read, 0, 1).done(began, ended) };
    let flush = |began, ended| Op::new(0, Kind::Flush, 0, 0).done(began, ended);
    let discard = |began, ended| Op::new(9, Kind::Discard, 0, 1).done(began, ended);
    let judge = |ops: &[Op], crash: Option<(u32, u64)>| {
        let crash = crash.map(|(id, at)| {
            let mut seen = vec![0; LIVE_BLOCKS];
            seen[0] = id;
            Crash { what: "a crash", from: at, to: at + 1, reads: Vec::new(), seen }
        });
        let shows_old_places = ops.iter().any(|op| !op.ok);
        let history =
            History { ops: ops.to_vec(), crashes: crash.into_iter().collect(), shows_old_places, ..History::default() };
        history.judge(&[false; LIVE_BLOCKS]).is_ok()
    };
    // The last that was answered, or one under way.
    assert!(judge(&[write(5, 1, 2), write(6, 3, 6), read(5, 4, 5)], None));
    assert!(judge(&[write(5, 1, 2), write(6, 3, 6), read(6, 4, 5)], None));
    assert!(judge(&[write(5, 1, 4), write(6, 2, 3), read(5, 7, 8)], None));
    assert!(!judge(&[write(5, 1, 2), write(6, 3, 4), read(5, 5, 6)], None), "old");
    assert!(!judge(&[write(5, 1, 2), read(0, 5, 6)], None), "lost");
    assert!(!judge(&[write(5, 7, 8), read(5, 5, 6)], None), "not written yet");
    assert!(!judge(&[write(5, 1, 2), read(7, 5, 6)], None), "foreign");
    // Two under way at once, and reads that see one, the other, and the first again.
    let both = [write(5, 1, 20), write(6, 2, 21), read(5, 3, 4), read(6, 5, 6)];
    assert!(judge(&both, None));
    assert!(!judge(&[&both[..], &[read(5, 7, 8)]].concat(), None), "taken back");
    // A discard may do something or nothing.
    for id in [0, 5] {
        assert!(judge(&[write(5, 1, 2), discard(3, 4), read(id, 5, 6)], None));
    }
    // A crash undoes what was not flushed, and nothing else.
    let ops = [write(5, 1, 2), flush(3, 4), write(6, 5, 6), flush(8, 12)];
    assert!(judge(&ops, Some((5, 7))) && judge(&ops, Some((6, 7))) && judge(&ops, Some((6, 13))));
    assert!(!judge(&ops, Some((0, 7))), "flushed, and lost");
    assert!(!judge(&ops, Some((5, 13))), "flushed over, and back");
    // What failed excuses what is seen of its blocks, from its beginning until a later write is there.
    let ops = [write(5, 2, 3), flush(4, 5), Op { ok: false, ..write(6, 6, 7) }, write(8, 9, 10), flush(12, 13)];
    let seen = |id, at| judge(&[&ops[..], &[read(id, at, at + 1)]].concat(), None);
    assert!(!seen(FOREIGN, 5) && seen(FOREIGN, 6) && seen(FOREIGN, 8) && !seen(FOREIGN, 10) && seen(8, 11));
    let beside = |to| judge(&[&ops[..], &[read(FOREIGN, 11, to), write(9, 14, 16)]].concat(), None);
    assert!(beside(15) && !beside(13));
    assert!(!judge(&ops, Some((FOREIGN, 5))) && judge(&ops, Some((FOREIGN, 12))) && !judge(&ops, Some((FOREIGN, 13))));
    assert!(decode(3, &block(5, 3, 0)) == Ok((5, false)) && decode(4, &block(5, 3, 0)).is_err());
    let mixed = [&block(5, 3, 0)[..256], &block(6, 3, 0)[256..]].concat();
    assert!(decode(3, &mixed).is_err());
    // Changed to zeros while it was copied, a part of a word too. That it was changed at all is held against the write.
    let (whole, mut torn) = (block(0x0200_027e, 66292, 0), block(0x0200_027e, 66292, 0));
    torn[..19].fill(0);
    assert_eq!(decode(66292, &torn), Ok((0x0200_027e, true)));
    torn[..22].fill(0);
    assert_eq!(decode(66292, &torn), Ok((0x0200_027e, true)), "a part of its number");
    assert!(decode(66293, &torn).is_err(), "of another block");
    // All of it changed to zeros but for one byte: the number is not whole.
    let mut last = [0; 512];
    last[7] = whole[7];
    assert_eq!(decode(66292, &last), Ok((0x0200_0000, true)));
    // Block 0 as `bytes` has it is read, and block 1 too if there is one, after a write to it whose memory was changed.
    let torn_read = |changed, bytes: &[u8], other: Option<Op>| {
        let mut history = History { ops: vec![Op { changed, ..write(0x0200_027e, 1, 2) }], ..History::default() };
        history.ops.extend(other);
        let seen = history.decode(0, bytes, READ);
        history.ops.push(Op { seen, ..Op::new(0, Kind::Read, 0, bytes.len() as u64 / LBA).done(3, 4) });
        let n = history.take_torn_for_zeros();
        history.judge(&[false; LIVE_BLOCKS]).map(|()| n)
    };
    let one = |id: u32, word: usize| {
        let mut bytes = [0; 512];
        bytes[word * 8 + 7] = id.to_le_bytes()[3];
        bytes
    };
    assert_eq!(torn_read(true, &one(0x0200_027e, 0), None), Ok([1, 0, 0]));
    assert_eq!(torn_read(true, &one(0x0200_027e, 63), None), Ok([1, 0, 0]));
    assert!(torn_read(false, &one(0x0200_027e, 0), None).is_err(), "its memory was not changed");
    assert!(torn_read(true, &one(0x0400_0000, 0), None).is_err(), "of another write");
    assert!(torn_read(true, &block(0x0200_0000, 0, 0), None).is_err(), "a whole block of such a number");
    let mut two = one(0x0200_027e, 0);
    two[15] = 2;
    assert!(torn_read(true, &two, None).is_err(), "two words left");
    // The same number is the whole one of a write to the block beside it, which was not changed.
    let beside = || Some(Op { lba: 1, ..write(0x0200_0000, 1, 2) });
    let both = |second: [u8; 512]| [one(0x0200_027e, 0), second].concat();
    assert_eq!(torn_read(true, &both(block(0x0200_0000, 1, 0)), beside()), Ok([1, 0, 0]));
    assert!(torn_read(true, &both(one(0x0200_0000, 0)), beside()).is_err(), "the block beside it");
    torn[..24].copy_from_slice(&whole[..24]);
    torn[25] ^= 1;
    assert!(decode(66292, &torn).is_err(), "what neither of the two was");
}
