//! Segment limits, paging and a small TLB, from volume 3 of Intel's manual (chapters 4 and 5).
//!
//! [`Mmu`] is the [`Memory`] the processor sees, on top of a [`Physical`] one. 32-bit, PAE and 4-level
//! paging are walked; 5-level paging, protection keys and shadow stacks are not offered. There is one
//! processor, so accessed and dirty bits are set with an ordinary read and write.

use crate::rows::{Row, Rows};
use crate::state::{Access, Cpu, Fault, Memory, Mode, Segment, SS};
use crate::sys::attr;

/// The width of a physical address. CPUID leaf 0x8000_0008 must say the same, and leaf 0x8000_0001
/// that there are 1 GiB pages. The 4 MiB pages of 32-bit paging assume it is 40.
pub const PHYSICAL_BITS: u32 = 40;

const CR0_WP: u64 = 1 << 16;
const CR0_NW: u64 = 1 << 29;
const CR0_CD: u64 = 1 << 30;
const CR0_PG: u64 = 1 << 31;
const CR4_PSE: u64 = 1 << 4;
const CR4_PAE: u64 = 1 << 5;
const CR4_PGE: u64 = 1 << 7;
const CR4_PCIDE: u64 = 1 << 17;
const CR4_SMEP: u64 = 1 << 20;
const CR4_SMAP: u64 = 1 << 21;
const EFER_LMA: u64 = 1 << 10;
const EFER_NXE: u64 = 1 << 11;

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const ACCESSED: u64 = 1 << 5;
const DIRTY: u64 = 1 << 6;
/// The page size bit of a directory entry.
const LARGE: u64 = 1 << 7;
const GLOBAL: u64 = 1 << 8;
const NO_EXECUTE: u64 = 1 << 63;
/// Where an entry or CR3 holds the address of a 4 KiB frame.
const FRAME: u64 = (1 << PHYSICAL_BITS) - (1 << 12);

/// The page fault error code.
const CODE_PRESENT: u32 = 1 << 0;
const CODE_WRITE: u32 = 1 << 1;
const CODE_USER: u32 = 1 << 2;
const CODE_RESERVED: u32 = 1 << 3;
const CODE_FETCH: u32 = 1 << 4;

pub(crate) const TLB_ENTRIES: usize = 1024;

/// Physical memory. An access is 1, 2, 4 or 8 bytes inside one 4 KiB page, or a single byte, and the
/// value is little-endian. It cannot fail: where nothing is, a PC reads all ones and drops writes.
pub trait Physical {
    fn read(&mut self, at: u64, size: u8) -> u64;
    fn write(&mut self, at: u64, size: u8, value: u64);

    /// The 4 KiB of plain RAM that hold `at`, to read without asking again; `None` where a chip is or
    /// nothing. Writes always go through [`Physical::write`].
    fn ram(&self, _at: u64) -> Option<&[u8; 4096]> {
        None
    }

    /// Where the 4 KiB of plain RAM that hold `at` begin in this process, for translated code to read and, if
    /// `write`, to write without asking again: they stay there as long as this memory lives. `None` where a
    /// chip is or nothing, for a write to a watched page, and from a memory that does not offer it.
    fn host(&mut self, _at: u64, _write: bool) -> Option<*mut u8> {
        None
    }

    /// Decoded or translated code from the page that holds `at` is about to be kept: from now on tell of
    /// writes to that page. False if this memory cannot, and then nothing from it may be kept.
    fn watch(&mut self, _at: u64) -> bool {
        false
    }

    /// The address of a watched page written since it was last asked, whoever wrote it. The page is no
    /// longer watched. To be asked until it says `None`, before the next instruction runs.
    fn written(&mut self) -> Option<u64> {
        None
    }
}

/// Which cached translations to forget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalidate {
    /// INVLPG: the page holding `linear`, for this PCID, and its global translation.
    Page { linear: u64, pcid: u16 },
    /// INVPCID type 0: the page holding `linear` for one PCID, but not a global one.
    Address { linear: u64, pcid: u16 },
    /// INVPCID type 1 and a write to CR3: everything of one PCID but global pages.
    Context { pcid: u16 },
    /// INVPCID type 2.
    All,
    /// INVPCID type 3: everything but global pages.
    AllButGlobal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Paging {
    Bits32,
    Pae,
    Long,
}

fn paging(cpu: &Cpu) -> Option<Paging> {
    if cpu.cr0 & CR0_PG == 0 {
        None
    } else if cpu.efer & EFER_LMA != 0 {
        Some(Paging::Long)
    } else if cpu.cr4 & CR4_PAE != 0 {
        Some(Paging::Pae)
    } else {
        Some(Paging::Bits32)
    }
}

/// The current privilege level.
fn privilege(cpu: &Cpu) -> u16 {
    cpu.cpl().into()
}

fn pcid(cpu: &Cpu) -> u16 {
    if cpu.cr4 & CR4_PCIDE != 0 {
        (cpu.cr3 & 0xfff) as u16
    } else {
        0
    }
}

/// Compatibility mode's own addresses are 32 bits wide; the processor's there are not.
fn address_mask(cpu: &Cpu, request: Request) -> u64 {
    match cpu.efer & EFER_LMA != 0 && (request.implicit || cpu.mode() == Mode::Long64) {
        true => u64::MAX,
        false => u32::MAX.into(),
    }
}

/// Bits 63 to 47 are all the same.
fn canonical(linear: u64) -> bool {
    ((linear as i64) << 16 >> 16) as u64 == linear
}

/// Whether `size` bytes at `offset` may be reached through segment register `seg`: inside its limit
/// and not null, or in 64-bit code at a canonical address. #SS(0) for the stack segment, else #GP(0).
///
/// The segment's type is not checked.
pub fn check_segment(cpu: &Cpu, mode: Mode, seg: u8, offset: u64, size: u8) -> Result<(), Fault> {
    let n = usize::from(seg);
    let s = &cpu.seg[n];
    let more = u64::from(size) - 1;
    let ok = match mode {
        Mode::Long64 => {
            // Only FS and GS have a base.
            let first = if n >= 4 { s.base.wrapping_add(offset) } else { offset };
            canonical(first) && canonical(first.wrapping_add(more))
        }
        // What a null selector left behind holds nothing.
        Mode::Prot16 | Mode::Prot32 if s.attr & attr::UNUSABLE != 0 => false,
        _ => within_limit(s, offset, size),
    };
    match ok {
        true => Ok(()),
        false if n == SS => Err(Fault::Ss(0)),
        false => Err(Fault::Gp(0)),
    }
}

/// Whether `size` bytes at `offset` lie inside a segment's limit, outside 64-bit code.
pub(crate) fn within_limit(s: &Segment, offset: u64, size: u8) -> bool {
    let last = offset.saturating_add(u64::from(size) - 1);
    if s.expand_down {
        let top = if s.big { u32::MAX.into() } else { 0xffff };
        offset > u64::from(s.limit) && last <= top
    } else {
        // A flat segment wraps at 4 GiB.
        s.limit == u32::MAX || last <= u64::from(s.limit)
    }
}

/// MOV to CR3. #GP(0) above privilege level 0, for a reserved bit, or for bad PAE pointers.
pub fn write_cr3(cpu: &mut Cpu, mem: &mut dyn Memory, value: u64) -> Result<(), Fault> {
    if privilege(cpu) != 0 {
        return Err(Fault::Gp(0));
    }
    let mut new = value;
    let mut keep = false;
    if cpu.efer & EFER_LMA != 0 {
        if cpu.cr4 & CR4_PCIDE != 0 {
            // Bit 63 asks to keep the translations; it is not stored.
            keep = new >> 63 != 0;
            new &= !(1 << 63);
        }
        if new >> PHYSICAL_BITS != 0 {
            return Err(Fault::Gp(0));
        }
    } else {
        new &= u64::from(u32::MAX);
    }
    let old = cpu.cr3;
    cpu.cr3 = new;
    if let Err(fault) = mem.reload(cpu) {
        cpu.cr3 = old;
        return Err(fault);
    }
    if !keep {
        mem.invalidate(Invalidate::Context { pcid: pcid(cpu) });
    }
    Ok(())
}

/// What paging does after a write to CR0, CR4 or EFER, which `cpu` already holds. On a fault the
/// three are put back to `old`, given in that order.
///
/// Only PCID's rules and the PAE pointers are checked here; the rest is the writing instruction's.
pub fn control_written(cpu: &mut Cpu, mem: &mut dyn Memory, old: (u64, u64, u64)) -> Result<(), Fault> {
    let (cr0, cr4, efer) = old;
    let result = control_changed(cpu, mem, cr0, cr4, efer);
    if result.is_err() {
        (cpu.cr0, cpu.cr4, cpu.efer) = old;
    }
    result
}

fn control_changed(cpu: &Cpu, mem: &mut dyn Memory, cr0: u64, cr4: u64, efer: u64) -> Result<(), Fault> {
    let pcide = cpu.cr4 & CR4_PCIDE != 0;
    let enabled = pcide && cr4 & CR4_PCIDE == 0;
    if enabled && (cpu.efer & EFER_LMA == 0 || cpu.cr3 & 0xfff != 0) || pcide && cpu.cr0 & CR0_PG == 0 {
        return Err(Fault::Gp(0));
    }
    let changed0 = cpu.cr0 ^ cr0;
    let changed4 = cpu.cr4 ^ cr4;
    if changed0 & (CR0_PG | CR0_CD | CR0_NW) != 0 || changed4 & (CR4_PAE | CR4_PGE | CR4_PSE | CR4_SMEP) != 0 {
        mem.reload(cpu)?;
    }
    // Forgetting more than asked is always allowed.
    if changed0 & (CR0_PG | CR0_WP) != 0 || changed4 != 0 || cpu.efer != efer {
        mem.invalidate(Invalidate::All);
    }
    Ok(())
}

/// INVLPG of the page holding `linear`. A non-canonical address does nothing.
pub fn invlpg(cpu: &Cpu, mem: &mut dyn Memory, linear: u64) -> Result<(), Fault> {
    if privilege(cpu) != 0 {
        return Err(Fault::Gp(0));
    }
    mem.invalidate(Invalidate::Page { linear, pcid: pcid(cpu) });
    Ok(())
}

/// INVPCID, with the type from the register and the 16 bytes of the descriptor from memory.
pub fn invpcid(cpu: &Cpu, mem: &mut dyn Memory, kind: u64, descriptor: [u64; 2]) -> Result<(), Fault> {
    let [first, linear] = descriptor;
    if privilege(cpu) != 0 || kind > 3 || first >> 12 != 0 {
        return Err(Fault::Gp(0));
    }
    let id = first as u16;
    if kind <= 1 && id != 0 && cpu.cr4 & CR4_PCIDE == 0 || kind == 0 && !canonical(linear) {
        return Err(Fault::Gp(0));
    }
    mem.invalidate(match kind {
        0 => Invalidate::Address { linear, pcid: id },
        1 => Invalidate::Context { pcid: id },
        2 => Invalidate::All,
        _ => Invalidate::AllButGlobal,
    });
    Ok(())
}

/// What an access asks of a page.
#[derive(Clone, Copy)]
struct Request {
    /// It must be allowed to write.
    write: bool,
    /// It does write, so the page becomes dirty.
    store: bool,
    fetch: bool,
    /// A user-mode access.
    user: bool,
    /// An access to a system structure, which is the processor's own.
    implicit: bool,
}

impl Request {
    fn new(cpu: &Cpu, why: Access) -> Request {
        let implicit = matches!(why, Access::SystemRead | Access::SystemWrite);
        let store = matches!(why, Access::Write | Access::SystemWrite);
        Request {
            write: store || why == Access::ReadForWrite,
            store,
            fetch: why == Access::Fetch,
            user: !implicit && privilege(cpu) == 3,
            implicit,
        }
    }

    fn fault(&self, cpu: &Cpu, linear: u64, mut code: u32) -> Fault {
        if self.write {
            code |= CODE_WRITE;
        }
        if self.user {
            code |= CODE_USER;
        }
        // Told apart only where something can forbid execution.
        let no_execute = cpu.cr4 & CR4_PAE != 0 && cpu.efer & EFER_NXE != 0;
        if self.fetch && (cpu.cr4 & CR4_SMEP != 0 || no_execute) {
            code |= CODE_FETCH;
        }
        Fault::Pf { addr: linear, code }
    }
}

/// What all levels of a walk allow together.
#[derive(Clone, Copy)]
struct Rights {
    user: bool,
    write: bool,
    no_execute: bool,
}

/// Section 4.6, "Access Rights".
fn permits(cpu: &Cpu, page: Rights, request: Request) -> bool {
    if request.user {
        return page.user && (!request.write || page.write) && !(request.fetch && page.no_execute);
    }
    if request.fetch {
        return !(page.no_execute || page.user && cpu.cr4 & CR4_SMEP != 0);
    }
    let overridden = !request.implicit && cpu.flags & crate::flags::AC != 0;
    if page.user && cpu.cr4 & CR4_SMAP != 0 && !overridden {
        return false;
    }
    !request.write || page.write || cpu.cr0 & CR0_WP == 0
}

/// One cached translation of a 4 KiB piece of a page.
#[derive(Clone, Copy)]
struct Entry {
    /// The linear address over 4096.
    page: u64,
    frame: u64,
    /// The size of the page it is a piece of, as a power of two.
    shift: u32,
    pcid: u16,
    rights: Rights,
    global: bool,
    dirty: bool,
}

/// A walk that succeeded and has not yet marked anything.
struct Walk {
    entry: Entry,
    /// Where the entries it used are, from the top; the last one maps the page.
    used: [u64; 4],
    levels: usize,
    size: u8,
}

/// Where a linear address goes, and the walk that still has to be recorded.
struct Found {
    at: u64,
    walk: Option<Walk>,
}

/// The reserved bits of a present entry at the level that takes linear bits from `shift` up.
fn reserved(cpu: &Cpu, format: Paging, shift: u32, leaf: bool) -> u64 {
    if format == Paging::Bits32 {
        // Bit 21 of a 4 MiB entry; bits 20 to 13 are physical bits 39 to 32.
        return if leaf && shift == 22 { 1 << 21 } else { 0 };
    }
    let top = if format == Paging::Long { 52 } else { 63 };
    let mut bits = (1u64 << top) - (1 << PHYSICAL_BITS);
    if cpu.efer & EFER_NXE == 0 {
        bits |= NO_EXECUTE;
    }
    if shift == 39 {
        bits |= LARGE;
    }
    if leaf && shift > 12 {
        // Between PAT, bit 12, and the page's address.
        bits |= (1 << shift) - (1 << 13);
    }
    bits
}

/// Physical memory behind paging.
pub struct Mmu<P> {
    pub physical: P,
    tlb: [Option<Entry>; TLB_ENTRIES],
    /// PAE's four page directory pointers, loaded with CR3.
    pointers: [u64; 4],
    changes: u64,
    rows: Rows,
}

impl<P: Physical> Mmu<P> {
    /// With nothing cached. For a processor that already has PAE paging on, call
    /// [`Memory::reload`] too.
    pub fn new(physical: P) -> Mmu<P> {
        Mmu { physical, tlb: [None; TLB_ENTRIES], pointers: [0; 4], changes: 0, rows: Rows::new() }
    }

    /// A number that goes up when a translation is cached or forgotten. While it stays, an access that
    /// found its page cached before finds the same again, at the same privilege and control registers.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The rows for the processor as it is now, for translated code to look addresses up in. To be asked for
    /// again whenever the privilege, the control registers or AC may have changed.
    ///
    /// The rows hold addresses in the physical memory: they may be followed only while that memory lives, and
    /// written through only if it was told of nothing to watch since other than by [`Mmu::watch`].
    pub fn rows(&mut self, cpu: &Cpu) -> *const Row {
        self.selected(cpu).as_ptr()
    }

    /// The set of rows for the processor as it is now.
    fn selected(&mut self, cpu: &Cpu) -> &mut [Row] {
        // Everything besides the TLB's entries that `peek` answers by.
        let user = privilege(cpu) == 3;
        let smap = !user && cpu.cr4 & CR4_SMAP != 0;
        let aside = smap && cpu.flags & crate::flags::AC != 0;
        let set = match (user, aside) {
            (true, _) => 0,
            (false, false) => 1,
            (false, true) => 2,
        };
        // Bits 0 to 11 are the PCID; CR0.PG, CR0.WP, CR4.SMEP and CR4.SMAP keep their own places.
        let long = cpu.efer & EFER_LMA != 0 && cpu.mode() == Mode::Long64;
        let under = u64::from(pcid(cpu))
            | cpu.cr0 & (CR0_PG | if user { 0 } else { CR0_WP })
            | cpu.cr4 & if user { 0 } else { CR4_SMEP | CR4_SMAP }
            | u64::from(long) << 32;
        self.rows.select(set, under)
    }

    /// [`Physical::watch`], and no row writes to the page from now on. Code is kept from a page only after
    /// this.
    pub fn watch(&mut self, at: u64) -> bool {
        // A page that may not be written without asking has no row that writes to it.
        let free = self.physical.host(at, true).is_some();
        let watched = self.physical.watch(at);
        if watched && free {
            if let Some(host) = self.physical.host(at, false) {
                self.rows.protect(host as u64);
            }
        }
        watched
    }

    /// Do for an access what makes the next one like it find its row: walk and mark the tables as the access
    /// itself would. False if there can be no row for it: it would fault, it crosses into another page, it
    /// reaches a chip or writes where code is kept from. The interpreter then does the instruction.
    ///
    /// A false answer has changed nothing but rows, so that the interpreter finds what it would have found.
    /// It is also the answer to a read for a write of a page that is not dirty yet: the instruction may not
    /// write, and then the page must stay clean.
    pub fn fill(&mut self, cpu: &Cpu, linear: u64, size: u8, why: Access) -> bool {
        self.selected(cpu);
        let request = Request::new(cpu, why);
        let linear = linear & address_mask(cpu, request);
        if request.implicit || (linear & 0xfff) + u64::from(size) > 0x1000 {
            return false;
        }
        let (at, walk) = match paging(cpu) {
            None => (linear, None),
            Some(format) => {
                if format == Paging::Long && !canonical(linear) {
                    return false;
                }
                match self.cached(cpu, linear, request) {
                    Some(at) => (at, None),
                    None => match self.walk(cpu, format, linear, request, true) {
                        Ok(walk) => (walk.entry.frame | linear & 0xfff, Some(walk)),
                        Err(_) => return false,
                    },
                }
            }
        };
        if self.physical.host(at, request.write).is_none() {
            return false;
        }
        if let Some(walk) = walk {
            if request.write && !walk.entry.dirty {
                return false;
            }
            // Marking a table that code is kept from would change what is to run.
            for (level, &entry) in walk.used[..walk.levels].iter().enumerate() {
                let dirty = if request.store && level + 1 == walk.levels { DIRTY } else { 0 };
                let value = self.physical.read(entry, walk.size);
                if value | ACCESSED | dirty != value && self.physical.host(entry, true).is_none() {
                    return false;
                }
            }
            self.record(walk, request.store);
        }
        let page = linear & !0xfff;
        let frame = at & !0xfff;
        let Some(host) = self.physical.host(frame, false) else {
            return false;
        };
        let readable = self.peek(cpu, page, Access::Read).is_some();
        let writable = self.peek(cpu, page, Access::Write).is_some() && self.physical.host(frame, true).is_some();
        let fetchable = self.peek(cpu, page, Access::Fetch).is_some();
        let only = |may: bool| if may { page } else { Row::NO };
        let row = Row {
            read: only(readable),
            write: only(writable),
            fetch: only(fetchable),
            offset: (host as u64).wrapping_sub(page),
        };
        self.selected(cpu)[(page >> 12) as usize % TLB_ENTRIES] = row;
        match why {
            Access::Fetch => fetchable,
            Access::Read => readable,
            _ => writable,
        }
    }

    /// Where the byte at `linear` is, if it can be said without looking at the tables: the access then
    /// reads and writes nothing but the byte, and changes nothing that is cached. `None` also where the
    /// access would fault.
    #[inline]
    pub fn peek(&self, cpu: &Cpu, linear: u64, why: Access) -> Option<u64> {
        let request = Request::new(cpu, why);
        let linear = linear & address_mask(cpu, request);
        let Some(format) = paging(cpu) else {
            return Some(linear);
        };
        if format == Paging::Long && !canonical(linear) {
            return None;
        }
        self.cached(cpu, linear, request)
    }

    /// Where the instruction byte at `linear` is, as fetching it finds it: the tables are walked and
    /// marked if need be. `None` if the fetch would fault or a table is not plain RAM: then nothing was
    /// done, and whoever runs the instruction finds out for itself. A chip so sees its reads once.
    pub fn fetch_address(&mut self, cpu: &Cpu, linear: u64) -> Option<u64> {
        if let Some(at) = self.peek(cpu, linear, Access::Fetch) {
            return Some(at);
        }
        let request = Request::new(cpu, Access::Fetch);
        let linear = linear & address_mask(cpu, request);
        let format = paging(cpu)?;
        if format == Paging::Long && !canonical(linear) {
            return None;
        }
        let walk = self.walk(cpu, format, linear, request, true).ok()?;
        let at = walk.entry.frame | linear & 0xfff;
        self.record(walk, false);
        Some(at)
    }

    #[inline]
    fn cached(&self, cpu: &Cpu, linear: u64, request: Request) -> Option<u64> {
        let page = linear >> 12;
        let e = self.tlb[page as usize % TLB_ENTRIES].as_ref()?;
        // What it does not allow is looked up again, as the tables may allow it by now.
        (e.page == page
            && (e.global || e.pcid == pcid(cpu))
            && permits(cpu, e.rights, request)
            && (!request.write || e.dirty))
            .then_some(e.frame | linear & 0xfff)
    }

    /// With `quiet`, a table that is not plain RAM ends the walk without being read, as a fault does.
    fn walk(&mut self, cpu: &Cpu, format: Paging, linear: u64, request: Request, quiet: bool) -> Result<Walk, Fault> {
        let (levels, size, index): (&[u32], u8, u64) = match format {
            Paging::Bits32 => (&[22, 12], 4, 0x3ff),
            Paging::Pae => (&[21, 12], 8, 0x1ff),
            Paging::Long => (&[39, 30, 21, 12], 8, 0x1ff),
        };
        let mut table = match format {
            Paging::Pae => {
                let pointer = self.pointers[(linear >> 30 & 3) as usize];
                if pointer & PRESENT == 0 {
                    return Err(request.fault(cpu, linear, 0));
                }
                pointer & FRAME
            }
            Paging::Bits32 => cpu.cr3 & 0xffff_f000,
            Paging::Long => cpu.cr3 & FRAME,
        };
        let mut rights = Rights { user: true, write: true, no_execute: false };
        let mut used = [0; 4];
        let mut level = 0;
        loop {
            let shift = levels[level];
            let at = table + (linear >> shift & index) * u64::from(size);
            if quiet && self.physical.ram(at).is_none() && self.physical.host(at, false).is_none() {
                return Err(request.fault(cpu, linear, 0));
            }
            let value = self.physical.read(at, size);
            used[level] = at;
            level += 1;
            if value & PRESENT == 0 {
                return Err(request.fault(cpu, linear, 0));
            }
            let large = match shift {
                22 => cpu.cr4 & CR4_PSE != 0,
                21 | 30 => true,
                _ => false,
            };
            let leaf = shift == 12 || large && value & LARGE != 0;
            if value & reserved(cpu, format, shift, leaf) != 0 {
                return Err(request.fault(cpu, linear, CODE_PRESENT | CODE_RESERVED));
            }
            rights.user &= value & USER != 0;
            rights.write &= value & WRITABLE != 0;
            rights.no_execute |= value & NO_EXECUTE != 0;
            if !leaf {
                table = value & FRAME;
                continue;
            }
            if !permits(cpu, rights, request) {
                return Err(request.fault(cpu, linear, CODE_PRESENT));
            }
            let mut start = value & FRAME & !((1 << shift) - 1);
            if shift == 22 {
                start |= (value >> 13 & 0xff) << 32;
            }
            let entry = Entry {
                page: linear >> 12,
                frame: start | linear & ((1 << shift) - 1) & !0xfff,
                shift,
                pcid: pcid(cpu),
                rights,
                global: value & GLOBAL != 0 && cpu.cr4 & CR4_PGE != 0,
                dirty: value & DIRTY != 0 || request.store,
            };
            return Ok(Walk { entry, used, levels: level, size });
        }
    }

    /// Where one byte is, faulting if the access may not reach it. Nothing is marked yet.
    fn find(&mut self, cpu: &Cpu, linear: u64, request: Request) -> Result<Found, Fault> {
        let Some(format) = paging(cpu) else {
            return Ok(Found { at: linear, walk: None });
        };
        if format == Paging::Long && !canonical(linear) {
            return Err(Fault::Gp(0));
        }
        if let Some(at) = self.cached(cpu, linear, request) {
            return Ok(Found { at, walk: None });
        }
        let id = pcid(cpu);
        match self.walk(cpu, format, linear, request, false) {
            Ok(walk) => Ok(Found { at: walk.entry.frame | linear & 0xfff, walk: Some(walk) }),
            Err(fault) => {
                // A page fault forgets the address.
                self.forget(Invalidate::Page { linear, pcid: id });
                Err(fault)
            }
        }
    }

    /// Set the accessed and dirty bits of a walk and keep it.
    fn record(&mut self, walk: Walk, store: bool) {
        for (level, &at) in walk.used[..walk.levels].iter().enumerate() {
            let dirty = if store && level + 1 == walk.levels { DIRTY } else { 0 };
            let value = self.physical.read(at, walk.size);
            let marked = value | ACCESSED | dirty;
            if marked != value {
                self.physical.write(at, walk.size, marked);
            }
        }
        let slot = walk.entry.page as usize % TLB_ENTRIES;
        self.tlb[slot] = Some(walk.entry);
        self.rows.clear(slot);
        self.changes += 1;
    }

    /// The physical address of each part of an access, with its length; the second is empty unless
    /// the access crosses into another page. Both pages are checked before either is touched.
    fn translate(&mut self, cpu: &Cpu, linear: u64, size: u8, why: Access) -> Result<[(u64, u8); 2], Fault> {
        let request = Request::new(cpu, why);
        let mask = address_mask(cpu, request);
        let linear = linear & mask;
        let first = (0x1000 - (linear & 0xfff)).min(size.into()) as u8;
        let low = self.find(cpu, linear, request)?;
        let mut high = Found { at: 0, walk: None };
        if first < size {
            high = self.find(cpu, linear.wrapping_add(first.into()) & mask, request)?;
        }
        let parts = [(low.at, first), (high.at, size - first)];
        for walk in [low.walk, high.walk].into_iter().flatten() {
            self.record(walk, request.store);
        }
        Ok(parts)
    }

    fn forget(&mut self, what: Invalidate) {
        // Also the rows of a memory without paging, which have no entries.
        if what == Invalidate::All {
            self.rows.clear_all();
        }
        for (at, slot) in self.tlb.iter_mut().enumerate() {
            let Some(e) = *slot else { continue };
            // A large page is cached in pieces, and all of them go.
            let holds = |linear: u64| (linear >> 12) >> (e.shift - 12) == e.page >> (e.shift - 12);
            let gone = match what {
                Invalidate::Page { linear, pcid } => holds(linear) && (e.global || e.pcid == pcid),
                Invalidate::Address { linear, pcid } => holds(linear) && !e.global && e.pcid == pcid,
                Invalidate::Context { pcid } => !e.global && e.pcid == pcid,
                Invalidate::All => true,
                Invalidate::AllButGlobal => !e.global,
            };
            if gone {
                *slot = None;
                self.rows.clear(at);
                self.changes += 1;
            }
        }
    }
}

impl<P: Physical> Memory for Mmu<P> {
    fn read(&mut self, cpu: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        if at & 0xfff <= 0x1000 - u64::from(size) {
            if let Some(found) = self.peek(cpu, at, why) {
                return Ok(self.physical.read(found, size));
            }
        }
        let [low, high] = self.translate(cpu, at, size, why)?;
        if high.1 == 0 {
            return Ok(self.physical.read(low.0, size));
        }
        let mut value = 0;
        for i in 0..size {
            let from = if i < low.1 { low.0 + u64::from(i) } else { high.0 + u64::from(i - low.1) };
            value |= self.physical.read(from, 1) << (8 * i);
        }
        Ok(value)
    }

    fn write(&mut self, cpu: &mut Cpu, at: u64, size: u8, value: u64, why: Access) -> Result<(), Fault> {
        if at & 0xfff <= 0x1000 - u64::from(size) {
            if let Some(found) = self.peek(cpu, at, why) {
                self.physical.write(found, size, value);
                return Ok(());
            }
        }
        let [low, high] = self.translate(cpu, at, size, why)?;
        if high.1 == 0 {
            self.physical.write(low.0, size, value);
            return Ok(());
        }
        for i in 0..size {
            let to = if i < low.1 { low.0 + u64::from(i) } else { high.0 + u64::from(i - low.1) };
            self.physical.write(to, 1, value >> (8 * i) & 0xff);
        }
        Ok(())
    }

    fn invalidate(&mut self, what: Invalidate) {
        self.forget(what);
    }

    fn reload(&mut self, cpu: &Cpu) -> Result<(), Fault> {
        if paging(cpu) != Some(Paging::Pae) {
            return Ok(());
        }
        let table = cpu.cr3 & 0xffff_ffe0;
        let mut pointers = [0; 4];
        for (i, pointer) in pointers.iter_mut().enumerate() {
            *pointer = self.physical.read(table + 8 * i as u64, 8);
            // Bits 2 and 1, 8 to 5, and all from the physical width up.
            let reserved = 0x1e6 | !((1 << PHYSICAL_BITS) - 1);
            if *pointer & PRESENT != 0 && *pointer & reserved != 0 {
                return Err(Fault::Gp(0));
            }
        }
        self.pointers = pointers;
        Ok(())
    }
}
