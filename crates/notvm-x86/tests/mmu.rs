//! Paging and segment limits, from the rules in Intel's manual (volume 3, chapters 4 and 5).

use std::collections::HashMap;

use notvm_x86::flags::AC;
use notvm_x86::mmu::{check_segment, control_written, invlpg, invpcid, write_cr3, PHYSICAL_BITS};
use notvm_x86::rows::{Row, ROWS};
use notvm_x86::state::{CS, DS, RAX, RBX, RCX, RDI, RSP, SS};
use notvm_x86::Invalidate;
use notvm_x86::{step, Access, Cpu, Fault, Memory, Mmu, Mode, Physical, Ports, Segment, Stop};

const PG: u64 = 1 << 31;
const WP: u64 = 1 << 16;
const PSE: u64 = 1 << 4;
const PAE: u64 = 1 << 5;
const PGE: u64 = 1 << 7;
const PCIDE: u64 = 1 << 17;
const SMEP: u64 = 1 << 20;
const SMAP: u64 = 1 << 21;
const LMA: u64 = 1 << 10;
const NXE: u64 = 1 << 11;

const P: u64 = 1;
const W: u64 = 2;
const U: u64 = 4;
const A: u64 = 1 << 5;
const D: u64 = 1 << 6;
const PS: u64 = 1 << 7;
const G: u64 = 1 << 8;
const XD: u64 = 1 << 63;

/// Sparse physical memory, zero where nothing was written.
#[derive(Default)]
struct Ram(HashMap<u64, u8>);

impl Physical for Ram {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        assert!(size == 1 || at >> 12 == (at + u64::from(size) - 1) >> 12, "{at:#x} {size}");
        (0..size).fold(0, |v, i| v | u64::from(*self.0.get(&(at + u64::from(i))).unwrap_or(&0)) << (8 * i))
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        assert!(size == 1 || at >> 12 == (at + u64::from(size) - 1) >> 12, "{at:#x} {size}");
        for i in 0..size {
            self.0.insert(at + u64::from(i), (value >> (8 * i)) as u8);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Bits32,
    Pae,
    Long,
}

const FORMATS: [Format; 3] = [Format::Bits32, Format::Pae, Format::Long];

impl Format {
    /// The shifts of the levels in memory; PAE's pointers are not one.
    fn shifts(self) -> &'static [u32] {
        match self {
            Format::Bits32 => &[22, 12],
            Format::Pae => &[21, 12],
            Format::Long => &[39, 30, 21, 12],
        }
    }

    fn size(self) -> u8 {
        if self == Format::Bits32 {
            4
        } else {
            8
        }
    }

    fn cpu(self) -> Cpu {
        let mut cpu = if self == Format::Long { Cpu::long64() } else { Cpu::prot32() };
        cpu.cr0 |= PG;
        cpu.cr3 = 0x1000;
        match self {
            Format::Bits32 => cpu.cr4 = PSE,
            Format::Pae | Format::Long => cpu.cr4 = PAE,
        }
        if self != Format::Bits32 {
            cpu.efer |= NXE;
        }
        cpu
    }
}

/// A processor with page tables that are built as they are asked for.
struct Machine {
    format: Format,
    cpu: Cpu,
    mmu: Mmu<Ram>,
    next_table: u64,
}

impl Machine {
    fn new(format: Format) -> Machine {
        let mut m = Machine { format, cpu: format.cpu(), mmu: Mmu::new(Ram::default()), next_table: 0x2000 };
        m.mmu.reload(&m.cpu).unwrap();
        m
    }

    fn peek(&mut self, at: u64) -> u64 {
        self.mmu.physical.read(at, self.format.size())
    }

    fn poke(&mut self, at: u64, value: u64) {
        self.mmu.physical.write(at, self.format.size(), value);
    }

    /// Where the entries for `linear` are, down to the level `leaf`, making the tables between.
    fn entries(&mut self, linear: u64, leaf: u32) -> Vec<u64> {
        let mut table = self.cpu.cr3 & !0xfff;
        if self.format == Format::Pae {
            let at = table + 8 * (linear >> 30 & 3);
            if self.peek(at) & P == 0 {
                let new = self.table();
                self.poke(at, new | P);
                self.mmu.reload(&self.cpu).unwrap();
            }
            table = self.peek(at) & !0xfff;
        }
        let mut entries = Vec::new();
        for &shift in self.format.shifts() {
            let index = if self.format == Format::Bits32 { 0x3ff } else { 0x1ff };
            let at = table + (linear >> shift & index) * u64::from(self.format.size());
            entries.push(at);
            if shift == leaf {
                break;
            }
            if self.peek(at) & P == 0 {
                let new = self.table();
                self.poke(at, new | P | W | U);
            }
            table = self.peek(at) & 0x000f_ffff_ffff_f000;
        }
        entries
    }

    fn table(&mut self) -> u64 {
        self.next_table += 0x1000;
        self.next_table - 0x1000
    }

    /// Map the 4 KiB page at `linear`; the upper levels allow everything.
    fn map(&mut self, linear: u64, physical: u64, bits: u64) -> u64 {
        let at = *self.entries(linear, 12).last().unwrap();
        self.poke(at, physical | bits);
        at
    }

    fn map_large(&mut self, linear: u64, shift: u32, entry: u64) -> u64 {
        let at = *self.entries(linear, shift).last().unwrap();
        self.poke(at, entry);
        at
    }

    fn level(&mut self, level: u64) {
        self.cpu.seg[CS].selector = level as u16;
    }

    fn read(&mut self, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        self.mmu.read(&mut self.cpu, at, size, why)
    }

    fn write(&mut self, at: u64, size: u8, value: u64) -> Result<(), Fault> {
        self.mmu.write(&mut self.cpu, at, size, value, Access::Write)
    }

    fn access(&mut self, at: u64, why: Access) -> Result<(), Fault> {
        match why {
            Access::Write | Access::SystemWrite => self.mmu.write(&mut self.cpu, at, 1, 0, why),
            _ => self.read(at, 1, why).map(drop),
        }
    }
}

const LINEAR: u64 = 0x4060_3000;
const FRAME: u64 = 0x0010_0000;

/// Section 4.6 as a table. A column is the kind of address: U or S for user-mode or supervisor-mode,
/// W or R for writable at every level or not. A cell lists what must all hold for the access to be
/// allowed:
///   no    never
///   wp    CR0.WP = 0
///   smap  CR4.SMAP = 0, or EFLAGS.AC = 1 and the access is explicit
///   smep  CR4.SMEP = 0
///   xd    XD is not set at any level (with IA32_EFER.NXE = 1)
const TABLE: [(&str, [&str; 4]); 6] = [
    //                   UW           UR              SW      SR
    ("user read", ["", "", "no", "no"]),
    ("user write", ["", "no", "no", "no"]),
    ("user fetch", ["xd", "xd", "no", "no"]),
    ("supervisor read", ["smap", "smap", "", ""]),
    ("supervisor write", ["smap", "smap wp", "", "wp"]),
    ("supervisor fetch", ["xd smep", "xd smep", "xd", "xd"]),
];

const KINDS: [(Access, bool); 11] = [
    (Access::Read, false),
    (Access::Read, true),
    (Access::ReadForWrite, false),
    (Access::ReadForWrite, true),
    (Access::Write, false),
    (Access::Write, true),
    (Access::Fetch, false),
    (Access::Fetch, true),
    (Access::SystemRead, true),
    (Access::SystemWrite, false),
    (Access::SystemWrite, true),
];

#[test]
fn every_permission_against_ring_and_access() {
    let mut cases = 0;
    for format in FORMATS {
        let levels = format.shifts().len();
        for (column, at_level) in (0..4).flat_map(|c| (0..levels).map(move |l| (c, l))) {
            for (why, at_three) in KINDS {
                // WP, SMEP, SMAP, AC, NXE, XD
                for bits in 0..64u32 {
                    let on = |n: u32| bits >> n & 1 != 0;
                    let (wp, smep, smap, ac, nxe, xd) = (on(0), on(1), on(2), on(3), on(4), on(5));
                    // XD with NXE off is a reserved bit, and 32-bit entries have neither.
                    if xd && !nxe || nxe && format == Format::Bits32 {
                        continue;
                    }
                    let (user_page, writable) = (column < 2, column % 2 == 0);
                    let mut m = Machine::new(format);
                    m.map(LINEAR, FRAME, P | W | U);
                    let entries = m.entries(LINEAR, 12);
                    let mut v = m.peek(entries[at_level]);
                    if !user_page {
                        v &= !U;
                    }
                    if !writable {
                        v &= !W;
                    }
                    if xd {
                        v |= XD;
                    }
                    m.poke(entries[at_level], v);
                    m.cpu.cr0 |= if wp { WP } else { 0 };
                    m.cpu.cr4 |= if smep { SMEP } else { 0 } | if smap { SMAP } else { 0 };
                    m.cpu.flags |= if ac { AC } else { 0 };
                    m.cpu.efer = m.cpu.efer & !NXE | if nxe { NXE } else { 0 };
                    m.level(if at_three { 3 } else { 0 });

                    let implicit = matches!(why, Access::SystemRead | Access::SystemWrite);
                    let user = at_three && !implicit;
                    let write = matches!(why, Access::Write | Access::ReadForWrite | Access::SystemWrite);
                    let fetch = why == Access::Fetch;
                    let row = format!(
                        "{} {}",
                        if user { "user" } else { "supervisor" },
                        if fetch {
                            "fetch"
                        } else if write {
                            "write"
                        } else {
                            "read"
                        }
                    );
                    let cell = TABLE.iter().find(|(name, _)| *name == row).unwrap().1[column];
                    let allowed = cell.split_whitespace().all(|c| match c {
                        "no" => false,
                        "wp" => !wp,
                        "smap" => !smap || ac && !implicit,
                        "smep" => !smep,
                        "xd" => !xd,
                        other => panic!("{other}"),
                    });
                    let mut code = 1;
                    code |= if write { 2 } else { 0 };
                    code |= if user { 4 } else { 0 };
                    code |= if fetch && (smep || format != Format::Bits32 && nxe) { 16 } else { 0 };
                    let expected = if allowed { Ok(()) } else { Err(Fault::Pf { addr: LINEAR, code }) };

                    let before: Vec<u64> = entries.iter().map(|&e| m.peek(e)).collect();
                    let got = m.access(LINEAR, why);
                    let context = format!("{format:?} column {column} level {at_level} {why:?} {at_three} {bits:06b}");
                    assert_eq!(got, expected, "{context}");
                    let stores = matches!(why, Access::Write | Access::SystemWrite);
                    for (i, (&e, &old)) in entries.iter().zip(&before).enumerate() {
                        let mut marked = old;
                        if allowed {
                            marked |= A;
                            if stores && i + 1 == levels {
                                marked |= D;
                            }
                        }
                        assert_eq!(m.peek(e), marked, "{context}");
                    }
                    cases += 1;
                }
            }
        }
    }
    assert!(cases > 10_000, "{cases}");
}

#[test]
fn a_page_that_is_not_present_at_any_level() {
    for format in FORMATS {
        for level in 0..format.shifts().len() {
            for (why, at_three) in KINDS {
                let mut m = Machine::new(format);
                m.map(LINEAR, FRAME, P | W | U);
                let at = m.entries(LINEAR, 12)[level];
                let v = m.peek(at);
                // Whatever else it holds is not looked at.
                m.poke(at, v & !P | 1 << 50);
                m.level(if at_three { 3 } else { 0 });
                let implicit = matches!(why, Access::SystemRead | Access::SystemWrite);
                let mut code = 0;
                if matches!(why, Access::Write | Access::ReadForWrite | Access::SystemWrite) {
                    code |= 2;
                }
                if at_three && !implicit {
                    code |= 4;
                }
                if why == Access::Fetch && format != Format::Bits32 {
                    code |= 16;
                }
                assert_eq!(m.access(LINEAR, why), Err(Fault::Pf { addr: LINEAR, code }), "{format:?} {level} {why:?}");
            }
        }
    }
}

#[test]
fn reserved_bits_fault() {
    let m40 = u64::from(PHYSICAL_BITS);
    // The format, the level of the entry, and a bit that is reserved there.
    let cases: &[(Format, usize, u64)] = &[
        (Format::Long, 0, PS),
        (Format::Long, 0, 1 << m40),
        (Format::Long, 1, 1 << 51),
        (Format::Long, 3, 1 << m40),
        (Format::Pae, 0, 1 << m40),
        (Format::Pae, 0, 1 << 52),
        (Format::Pae, 1, 1 << 62),
    ];
    for &(format, level, bit) in cases {
        let mut m = Machine::new(format);
        m.map(LINEAR, FRAME, P | W | U);
        let at = m.entries(LINEAR, 12)[level];
        let v = m.peek(at);
        m.poke(at, v | bit);
        assert_eq!(
            m.access(LINEAR, Access::Read),
            Err(Fault::Pf { addr: LINEAR, code: 9 }),
            "{format:?} {level} {bit}"
        );
    }
    // The low bits of a large page's address, but not bit 12, which is PAT.
    for (format, shift) in [(Format::Long, 21), (Format::Long, 30), (Format::Pae, 21), (Format::Bits32, 22)] {
        let low: u64 = if format == Format::Bits32 { 1 << 21 } else { 1 << (shift - 1) };
        for (bit, expected) in [(1 << 12, Ok(())), (low, Err(Fault::Pf { addr: LINEAR, code: 9 }))] {
            let mut m = Machine::new(format);
            m.map_large(LINEAR, shift, P | PS | bit);
            assert_eq!(m.access(LINEAR, Access::Read), expected, "{format:?} {shift} {bit:#x}");
        }
    }
    // XD is reserved with NXE off.
    for format in [Format::Pae, Format::Long] {
        let mut m = Machine::new(format);
        m.map(LINEAR, FRAME, P | XD);
        m.cpu.efer &= !NXE;
        assert_eq!(m.access(LINEAR, Access::Read), Err(Fault::Pf { addr: LINEAR, code: 9 }));
    }
    // Bits 62 to 52 are ignored in 4-level paging.
    let mut m = Machine::new(Format::Long);
    m.map(LINEAR, FRAME, P | 0x7ff << 52);
    assert_eq!(m.access(LINEAR, Access::Read), Ok(()));
}

#[test]
fn large_pages_reach_their_frames() {
    let inside = 0x1_2345;
    for (format, shift, base) in [
        (Format::Long, 21, 0x12_3460_0000u64),
        (Format::Long, 30, 0x45_c000_0000),
        (Format::Pae, 21, 0x3_0020_0000),
        (Format::Bits32, 22, 0x0080_0000),
        // PSE-36: bits 20 to 13 of the entry are bits 39 to 32.
        (Format::Bits32, 22, 0xab_00c0_0000),
    ] {
        let mut m = Machine::new(format);
        let linear = 0x8000_0000u64;
        let entry = if format == Format::Bits32 { base & 0xffc0_0000 | (base >> 32) << 13 } else { base };
        let at = m.map_large(linear, shift, entry | P | PS | W);
        m.mmu.physical.write(base + inside, 4, 0xfeed_f00d);
        assert_eq!(m.read(linear + inside, 4, Access::Read), Ok(0xfeed_f00d), "{format:?} {base:#x}");
        assert_eq!(m.peek(at) & (A | D), A);
        m.write(linear + inside, 4, 1).unwrap();
        assert_eq!(m.peek(at) & (A | D), A | D);
    }
    // Without CR4.PSE the bit is ignored and the entry names a table.
    let mut m = Machine::new(Format::Bits32);
    m.map(LINEAR, FRAME, P);
    let at = m.entries(LINEAR, 12)[0];
    let v = m.peek(at);
    m.poke(at, v | PS);
    m.cpu.cr4 = 0;
    m.mmu.physical.write(FRAME, 1, 7);
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(7));
}

#[test]
fn an_access_over_two_pages() {
    for format in FORMATS {
        let mut m = Machine::new(format);
        let first = m.map(LINEAR, 0x20_0000, P | W);
        let second = m.map(LINEAR + 0x1000, 0x30_0000, P | W);
        let at = LINEAR + 0xffd;
        m.write(at, 8, 0x8877_6655_4433_2211).unwrap();
        assert_eq!(m.mmu.physical.read(0x20_0ffd, 1), 0x11);
        assert_eq!(m.mmu.physical.read(0x30_0000, 4), 0x7766_5544);
        assert_eq!(m.read(at, 8, Access::Read), Ok(0x8877_6655_4433_2211));
        assert_eq!(m.peek(first) & (A | D), A | D);
        assert_eq!(m.peek(second) & (A | D), A | D);

        // Either page refusing leaves both, and their entries, as they were.
        for (bad_first, bits, code, addr) in
            [(false, P, 3, LINEAR + 0x1000), (false, 0, 2, LINEAR + 0x1000), (true, P, 3, at), (true, 0, 2, at)]
        {
            let mut m = Machine::new(format);
            m.cpu.cr0 |= WP;
            let good = P | W;
            let first = m.map(LINEAR, 0x20_0000, if bad_first { bits } else { good });
            let second = m.map(LINEAR + 0x1000, 0x30_0000, if bad_first { good } else { bits });
            let before = (m.peek(first), m.peek(second), m.mmu.physical.0.clone());
            assert_eq!(m.write(at, 8, !0), Err(Fault::Pf { addr, code }), "{format:?} {bad_first} {bits}");
            assert_eq!((m.peek(first), m.peek(second), m.mmu.physical.0.clone()), before);
            let probe = m.read(at, 8, Access::ReadForWrite);
            assert_eq!(probe, Err(Fault::Pf { addr, code }));
        }
    }
}

#[test]
fn compatibility_mode_wraps_at_4_gib() {
    let mut m = Machine::new(Format::Long);
    m.map(0xffff_f000, 0x20_0000, P | W);
    m.map(0, 0x30_0000, P | W);
    m.cpu.seg[CS] = Cpu::prot32().seg[CS];
    m.write(0xffff_fffe, 4, 0x4433_2211).unwrap();
    assert_eq!(m.mmu.physical.read(0x20_0ffe, 2), 0x2211);
    assert_eq!(m.mmu.physical.read(0x30_0000, 2), 0x4433);
}

#[test]
fn accessed_and_dirty() {
    let mut m = Machine::new(Format::Long);
    let at = m.map(LINEAR, FRAME, P | W);
    m.read(LINEAR, 4, Access::ReadForWrite).unwrap();
    assert_eq!(m.peek(at) & (A | D), A);
    // The cached translation is clean, so the write walks again.
    m.write(LINEAR, 4, 1).unwrap();
    assert_eq!(m.peek(at) & (A | D), A | D);
}

#[test]
fn the_tlb_keeps_what_it_has_until_told() {
    let mut m = Machine::new(Format::Long);
    m.mmu.physical.write(0x20_0000, 1, 1);
    m.mmu.physical.write(0x30_0000, 1, 2);
    let at = m.map(LINEAR, 0x20_0000, P);
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(1));
    m.poke(at, 0x30_0000 | P);
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(1));
    invlpg(&m.cpu, &mut m.mmu, LINEAR).unwrap();
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(2));
    // What it refuses is looked up again, so more rights need no INVLPG.
    m.cpu.cr0 |= WP;
    m.poke(at, 0x30_0000 | P | W);
    assert_eq!(m.write(LINEAR, 1, 3), Ok(()));
    // A page fault forgets the address.
    m.level(3);
    assert!(m.read(LINEAR, 1, Access::Read).is_err());
    m.level(0);
    m.poke(at, 0x20_0000 | P);
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(1));
}

#[test]
fn invlpg_drops_every_piece_of_a_large_page() {
    let mut m = Machine::new(Format::Long);
    let linear = 0x4000_0000;
    let at = m.map_large(linear, 21, 0x20_0000 | P | PS);
    assert_eq!(m.read(linear, 1, Access::Read), Ok(0));
    assert_eq!(m.read(linear + 0x5000, 1, Access::Read), Ok(0));
    m.poke(at, 0x40_0000 | P | PS);
    m.mmu.physical.write(0x40_5000, 1, 9);
    invlpg(&m.cpu, &mut m.mmu, linear + 0x1f_0000).unwrap();
    assert_eq!(m.read(linear + 0x5000, 1, Access::Read), Ok(9));
}

/// A page whose frame tells whether the TLB still has the first translation.
fn moved(m: &mut Machine, bits: u64) {
    m.mmu.physical.write(0x20_0000, 1, 1);
    m.mmu.physical.write(0x30_0000, 1, 2);
    let at = m.map(LINEAR, 0x20_0000, P | bits);
    assert_eq!(m.read(LINEAR, 1, Access::Read), Ok(1));
    m.poke(at, 0x30_0000 | P | bits);
}

fn cached(m: &mut Machine) -> bool {
    m.read(LINEAR, 1, Access::Read) == Ok(1)
}

#[test]
fn cr3_keeps_global_pages() {
    for format in FORMATS {
        for (pge, bits, stays) in [(false, G, false), (true, 0, false), (true, G, true)] {
            let mut m = Machine::new(format);
            m.cpu.cr4 |= if pge { PGE } else { 0 };
            moved(&mut m, bits);
            let cr3 = m.cpu.cr3;
            write_cr3(&mut m.cpu, &mut m.mmu, cr3).unwrap();
            assert_eq!(cached(&mut m), stays, "{format:?} {pge} {bits}");
        }
    }
    // Turning PGE off takes the global ones too.
    let mut m = Machine::new(Format::Long);
    m.cpu.cr4 |= PGE;
    moved(&mut m, G);
    let old = (m.cpu.cr0, m.cpu.cr4, m.cpu.efer);
    m.cpu.cr4 &= !PGE;
    control_written(&mut m.cpu, &mut m.mmu, old).unwrap();
    assert!(!cached(&mut m));
}

#[test]
fn pcids() {
    let pcid = || {
        let mut m = Machine::new(Format::Long);
        m.cpu.cr4 |= PCIDE | PGE;
        m.cpu.cr3 = 0x1000 | 5;
        moved(&mut m, 0);
        m
    };
    let mut m = pcid();
    // Another PCID does not see it, though the tables are the same.
    write_cr3(&mut m.cpu, &mut m.mmu, 0x1000 | 6 | 1 << 63).unwrap();
    assert_eq!(m.cpu.cr3, 0x1006);
    assert!(!cached(&mut m));
    // Back, keeping.
    let mut m = pcid();
    write_cr3(&mut m.cpu, &mut m.mmu, 0x1000 | 6 | 1 << 63).unwrap();
    write_cr3(&mut m.cpu, &mut m.mmu, 0x1000 | 5 | 1 << 63).unwrap();
    assert!(cached(&mut m));
    write_cr3(&mut m.cpu, &mut m.mmu, 0x1000 | 5).unwrap();
    assert!(!cached(&mut m));

    // INVPCID: the type, the PCID, and whether it goes.
    for (kind, id, gone) in
        [(0, 5, true), (0, 6, false), (1, 5, true), (1, 6, false), (2, 0, true), (3, 0, true), (2, 9, true)]
    {
        let mut m = pcid();
        invpcid(&m.cpu, &mut m.mmu, kind, [id, LINEAR]).unwrap();
        assert_eq!(!cached(&mut m), gone, "{kind} {id}");
    }
    // Global pages go only with type 2.
    for (kind, gone) in [(0, false), (1, false), (2, true), (3, false)] {
        let mut m = Machine::new(Format::Long);
        m.cpu.cr4 |= PCIDE | PGE;
        m.cpu.cr3 = 0x1005;
        moved(&mut m, G);
        invpcid(&m.cpu, &mut m.mmu, kind, [5, LINEAR]).unwrap();
        assert_eq!(!cached(&mut m), gone, "{kind}");
    }
}

#[test]
fn what_paging_instructions_refuse() {
    let mut m = Machine::new(Format::Long);
    let gp = Err(Fault::Gp(0));
    assert_eq!(write_cr3(&mut m.cpu, &mut m.mmu, 1 << PHYSICAL_BITS), gp);
    // Bit 63 is reserved without PCIDs.
    assert_eq!(write_cr3(&mut m.cpu, &mut m.mmu, 1 << 63), gp);
    assert_eq!(m.cpu.cr3, 0x1000);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 4, [0, 0]), gp);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 2, [0x1000, 0]), gp);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 1, [1, 0]), gp);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 0, [0, 1 << 47]), gp);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 1, [0, 1 << 47]), Ok(()));
    assert_eq!(invlpg(&m.cpu, &mut m.mmu, 1 << 47), Ok(()));
    m.level(3);
    assert_eq!(write_cr3(&mut m.cpu, &mut m.mmu, 0), gp);
    assert_eq!(invlpg(&m.cpu, &mut m.mmu, 0), gp);
    assert_eq!(invpcid(&m.cpu, &mut m.mmu, 2, [0, 0]), gp);
    m.level(0);

    // PCIDs need long mode, a zero PCID to begin with, and paging for as long as they are on.
    for (cr3, cr4, efer, expected) in
        [(0x1000, PAE | PCIDE, LMA, Ok(())), (0x1001, PAE | PCIDE, LMA, gp), (0x1000, PAE | PCIDE, 0, gp)]
    {
        let mut m = Machine::new(Format::Long);
        let old = (m.cpu.cr0, m.cpu.cr4, efer);
        (m.cpu.cr3, m.cpu.cr4, m.cpu.efer) = (cr3, cr4, efer);
        assert_eq!(control_written(&mut m.cpu, &mut m.mmu, old), expected);
        assert_eq!(m.cpu.cr4 == cr4, expected.is_ok());
    }
    let mut m = Machine::new(Format::Long);
    m.cpu.cr4 |= PCIDE;
    let old = (m.cpu.cr0, m.cpu.cr4, m.cpu.efer);
    m.cpu.cr0 &= !PG;
    assert_eq!(control_written(&mut m.cpu, &mut m.mmu, old), gp);
    assert_eq!(m.cpu.cr0, old.0);
}

#[test]
fn pae_pointers_are_loaded_with_cr3() {
    let mut m = Machine::new(Format::Pae);
    m.map(LINEAR, FRAME, P);
    let pointer = 0x1000 + 8 * (LINEAR >> 30);
    let good = m.peek(pointer);
    // Cached: the table in memory is not read again.
    m.poke(pointer, 0);
    assert_eq!(m.access(LINEAR + 0x1000, Access::Read), Err(Fault::Pf { addr: LINEAR + 0x1000, code: 0 }));
    assert_eq!(m.access(LINEAR, Access::Read), Ok(()));
    write_cr3(&mut m.cpu, &mut m.mmu, 0x1000).unwrap();
    assert_eq!(m.access(LINEAR, Access::Read), Err(Fault::Pf { addr: LINEAR, code: 0 }));
    // A present pointer with a reserved bit is refused and nothing changes.
    for bit in [W, U, A, 1 << 8, 1 << PHYSICAL_BITS, XD] {
        m.poke(pointer, good);
        write_cr3(&mut m.cpu, &mut m.mmu, 0x1000).unwrap();
        m.poke(0x5000 + 8, good | bit);
        assert_eq!(write_cr3(&mut m.cpu, &mut m.mmu, 0x5000), Err(Fault::Gp(0)), "{bit:#x}");
        assert_eq!(m.cpu.cr3, 0x1000);
        assert_eq!(m.access(LINEAR, Access::Read), Ok(()));
    }
    // CR3 is 32 bytes aligned here.
    m.poke(0x5020 + 8 * (LINEAR >> 30), good);
    write_cr3(&mut m.cpu, &mut m.mmu, 0x5020).unwrap();
    assert_eq!(m.access(LINEAR, Access::Read), Ok(()));
}

#[test]
fn without_paging_linear_is_physical() {
    let mut m = Machine::new(Format::Bits32);
    m.cpu.cr0 &= !PG;
    m.write(0xffff_fffe, 4, 0x4433_2211).unwrap();
    assert_eq!(m.mmu.physical.read(0xffff_fffe, 1), 0x11);
    // 32-bit linear addresses wrap.
    assert_eq!(m.mmu.physical.read(0, 2), 0x4433);
    assert_eq!(m.read(0x1_0000_0000, 2, Access::Read), Ok(0x4433));
}

#[test]
fn a_non_canonical_address() {
    let mut m = Machine::new(Format::Long);
    let top = 0x0000_7fff_ffff_fffc;
    m.map(top & !0xfff, FRAME, P | W);
    assert_eq!(m.read(top, 4, Access::Read), Ok(0));
    assert_eq!(m.read(top, 8, Access::Read), Err(Fault::Gp(0)));
    assert_eq!(m.write(1 << 63, 1, 0), Err(Fault::Gp(0)));
    assert_eq!(m.access(0xffff_8000_0000_0000, Access::Read), Err(Fault::Pf { addr: 0xffff_8000_0000_0000, code: 0 }));
}

#[test]
fn segment_limits() {
    let segment = |limit, big, expand_down| Segment { limit, big, expand_down, ..Segment::default() };
    // Limit, D/B, expand-down, offset, size, allowed.
    let cases = [
        (0xff, false, false, 0xff, 1, true),
        (0xff, false, false, 0xfc, 4, true),
        (0xff, false, false, 0xfd, 4, false),
        (0xff, false, false, 0x100, 1, false),
        (0, false, false, 0, 1, true),
        (u32::MAX, true, false, 0xffff_fffe, 4, true),
        (0xffff_fffe, true, false, 0xffff_fffe, 2, false),
        (0xff, false, true, 0xff, 1, false),
        (0xff, false, true, 0x100, 1, true),
        (0xff, false, true, 0xfffc, 4, true),
        (0xff, false, true, 0xfffd, 4, false),
        (0xff, false, true, 0x1_0000, 1, false),
        (0xff, true, true, 0x1_0000, 1, true),
        (0xff, true, true, 0xffff_fffc, 4, true),
        (0xff, true, true, 0xffff_fffd, 4, false),
        (u32::MAX, true, true, 0, 1, false),
    ];
    let mut cpu = Cpu::prot32();
    for (limit, big, down, offset, size, allowed) in cases {
        for (n, fault) in [(DS, Fault::Gp(0)), (SS, Fault::Ss(0))] {
            cpu.seg[n] = segment(limit, big, down);
            let expected = if allowed { Ok(()) } else { Err(fault) };
            let got = check_segment(&cpu, Mode::Prot32, n as u8, offset, size);
            assert_eq!(got, expected, "{limit:#x} {big} {down} {offset:#x} {size}");
        }
    }
    // 64-bit code has no limits, only canonical addresses, and FS's base counts towards that.
    let mut cpu = Cpu::long64();
    cpu.seg[DS].limit = 0;
    assert_eq!(check_segment(&cpu, Mode::Long64, DS as u8, 0x1234, 8), Ok(()));
    assert_eq!(check_segment(&cpu, Mode::Long64, DS as u8, 1 << 47, 1), Err(Fault::Gp(0)));
    assert_eq!(check_segment(&cpu, Mode::Long64, SS as u8, (1 << 47) - 1, 2), Err(Fault::Ss(0)));
    cpu.seg[4].base = 0xffff_8000_0000_0000;
    assert_eq!(check_segment(&cpu, Mode::Long64, 4, 0, 8), Ok(()));
    assert_eq!(check_segment(&cpu, Mode::Long64, 4, u64::MAX, 1), Err(Fault::Gp(0)));
}

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

/// A machine about to run `code` at 0x1000, with that page and a stack at 0x7000 mapped.
fn running(format: Format, code: &[u8]) -> Machine {
    let mut m = Machine::new(format);
    m.map(0x1000, 0x10_1000, P);
    m.map(0x7000, 0x10_7000, P | W);
    for (i, &b) in code.iter().enumerate() {
        m.mmu.physical.write(0x10_1000 + i as u64, 1, b.into());
    }
    m.cpu.rip = 0x1000;
    m.cpu.gpr[RSP] = 0x8000;
    m
}

fn run(m: &mut Machine) -> Result<(), Stop> {
    step(&mut m.cpu, &mut m.mmu, &mut NoPorts)
}

#[test]
fn instructions_through_paging() {
    for format in FORMATS {
        // push eax with the stack's page gone.
        let mut m = running(format, &[0x50]);
        m.cpu.gpr[RSP] = 0x7000;
        let before = m.cpu.clone();
        let size = if format == Format::Long { 8 } else { 4 };
        assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Pf { addr: 0x7000 - size, code: 2 })));
        assert_eq!(m.cpu, before);

        // rep stosb runs to the end of its page and keeps its progress.
        let mut m = running(format, &[0xf3, 0xaa]);
        m.cpu.gpr[RDI] = 0x7ffe;
        m.cpu.gpr[RCX] = 5;
        assert_eq!(run(&mut m), Ok(()));
        assert_eq!(run(&mut m), Ok(()));
        assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Pf { addr: 0x8000, code: 2 })));
        assert_eq!((m.cpu.gpr[RCX], m.cpu.gpr[RDI], m.cpu.rip), (3, 0x8000, 0x1000));
    }
    // An instruction that runs into an unmapped page faults there, as a fetch.
    let mut m = running(Format::Long, &[]);
    m.mmu.physical.write(0x10_1fff, 1, 0xb8);
    m.cpu.rip = 0x1fff;
    assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Pf { addr: 0x2000, code: 16 })));
}

#[test]
fn a_check_before_writing_reads_the_tables_again() {
    // cmpxchg8b [rdi] over two pages, the second made read-only while its translation is cached.
    let mut m = running(Format::Long, &[0x0f, 0xc7, 0x0f]);
    m.cpu.cr0 |= WP;
    m.map(0x3_0000, 0x20_0000, P | W);
    let second = m.map(0x3_1000, 0x30_0000, P | W);
    m.read(0x3_1000, 1, Access::Read).unwrap();
    m.poke(second, 0x30_0000 | P);
    m.cpu.gpr[RDI] = 0x3_0ffc;
    m.cpu.gpr[RBX] = 0x77;
    assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Pf { addr: 0x3_1000, code: 3 })));
    assert_eq!(m.mmu.physical.read(0x20_0ffc, 4), 0);
}

#[test]
fn a_call_or_return_out_of_reach_changes_nothing() {
    for (format, bad) in [(Format::Bits32, 0x5_0000), (Format::Long, 1 << 47)] {
        // call rax, then ret.
        for code in [&[0xff, 0xd0][..], &[0xc3]] {
            let mut m = running(format, code);
            if format == Format::Bits32 {
                m.cpu.seg[CS].limit = 0x1_ffff;
            }
            m.cpu.gpr[RAX] = bad;
            m.cpu.gpr[RSP] = 0x7ff8;
            m.mmu.physical.write(0x10_7ff8, 8, bad);
            let before = (m.cpu.clone(), m.mmu.physical.read(0x10_7ff0, 8));
            assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Gp(0))), "{format:?} {code:x?}");
            assert_eq!((m.cpu.clone(), m.mmu.physical.read(0x10_7ff0, 8)), before);
        }
    }
}

#[test]
fn instructions_and_segment_limits() {
    let mut m = running(Format::Bits32, &[0x90, 0x90]);
    m.cpu.seg[CS].limit = 0x1000;
    assert_eq!(run(&mut m), Ok(()));
    assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Gp(0))));

    // mov eax, [0x7ffc] reaching one byte past DS.
    let mut m = running(Format::Bits32, &[0xa1, 0xfc, 0x7f, 0, 0]);
    m.cpu.seg[DS].limit = 0x7ffe;
    assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Gp(0))));

    // An expand-down stack: push eax onto its last room, then under it.
    let mut m = running(Format::Bits32, &[0x50, 0x50]);
    m.cpu.seg[SS] = Segment { limit: 0x7ffb, big: true, expand_down: true, ..Segment::default() };
    assert_eq!(run(&mut m), Ok(()));
    let before = m.cpu.clone();
    assert_eq!(run(&mut m), Err(Stop::Fault(Fault::Ss(0))));
    assert_eq!(m.cpu, before);
}

/// Flat RAM that offers its pages to translated code, with a chip in one of them.
struct Flat {
    bytes: Vec<u8>,
    watched: Vec<bool>,
}

/// The pages of [`Flat`], and the one among them where a chip is.
const PAGES: u64 = 64;
const CHIP_PAGE: u64 = 9;

impl Flat {
    fn new() -> Flat {
        Flat { bytes: vec![0; (PAGES << 12) as usize], watched: vec![false; PAGES as usize] }
    }

    fn holds(&self, at: u64) -> bool {
        at >> 12 < PAGES && at >> 12 != CHIP_PAGE
    }
}

impl Physical for Flat {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        if !self.holds(at) {
            return !0 >> (64 - 8 * u32::from(size));
        }
        (0..u64::from(size)).fold(0, |v, i| v | u64::from(self.bytes[(at + i) as usize]) << (8 * i))
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        if !self.holds(at) {
            return;
        }
        for i in 0..u64::from(size) {
            self.bytes[(at + i) as usize] = (value >> (8 * i)) as u8;
        }
        self.watched[(at >> 12) as usize] = false;
    }

    fn host(&mut self, at: u64, write: bool) -> Option<*mut u8> {
        let free = self.holds(at) && !(write && self.watched[(at >> 12) as usize]);
        free.then(|| self.bytes.as_mut_ptr().wrapping_add((at & !0xfff) as usize))
    }

    fn watch(&mut self, at: u64) -> bool {
        let holds = self.holds(at);
        if holds {
            self.watched[(at >> 12) as usize] = true;
        }
        holds
    }
}

struct Xorshift(u64);

impl Xorshift {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Four levels of tables from page 1 up; the last maps linear pages from 0 and, as their rows are the same,
/// from 4 MiB.
const ROOT: u64 = 0x1000;
const LEAVES: u64 = 0x4000;
const ELSEWHERE: u64 = 0x5000;

fn some_entry(random: &mut Xorshift) -> u64 {
    // Mostly present and open, so that rows come to be.
    let mut entry = P | (12 + random.below(PAGES - 12)) << 12;
    if random.below(10) == 0 {
        entry = P | random.below(PAGES + 4) << 12;
    }
    for (bit, one_in) in [(W, 4), (U, 4), (A, 2), (D, 2), (G, 6), (XD, 6)] {
        if (random.below(one_in) == 0) != (bit == W || bit == U) {
            entry |= bit;
        }
    }
    if random.below(16) == 0 {
        entry &= !P;
    }
    entry
}

fn some_linear(random: &mut Xorshift) -> u64 {
    let near = [0, 0x40_0000, ROWS as u64 * 4096 * 3][random.below(3) as usize];
    near + (random.below(8) << 12) + random.below(4096)
}

fn paged(random: &mut Xorshift) -> (Cpu, Flat) {
    let mut ram = Flat::new();
    ram.write(ROOT, 8, 0x2000 | P | W | U);
    ram.write(0x2000, 8, 0x3000 | P | W | U);
    // 0, 4 MiB and 12 MiB.
    for (slot, table) in [(0, LEAVES), (2, ELSEWHERE), (6, LEAVES)] {
        ram.write(0x3000 + 8 * slot, 8, table | P | W | U);
    }
    for i in 0..8 {
        ram.write(LEAVES + 8 * i, 8, some_entry(random));
        ram.write(ELSEWHERE + 8 * i, 8, some_entry(random));
    }
    let mut cpu = Cpu::long64();
    cpu.cr0 |= PG;
    cpu.cr3 = ROOT;
    cpu.cr4 = PAE;
    cpu.efer |= NXE;
    (cpu, ram)
}

/// Every row says no more than `peek` does of the processor as it is. Says how many rows answered.
fn rows_agree(cpu: &Cpu, mmu: &mut Mmu<Flat>, when: &str) -> u64 {
    let rows = mmu.rows(cpu);
    // SAFETY: `ROWS` of them, and nothing changes them while they are looked at.
    let rows: Vec<Row> = unsafe { std::slice::from_raw_parts(rows, ROWS) }.to_vec();
    let mut answered = 0;
    for (i, row) in rows.iter().enumerate() {
        for (page, why) in [(row.read, Access::Read), (row.write, Access::Write), (row.fetch, Access::Fetch)] {
            if page == Row::NO {
                continue;
            }
            answered += 1;
            assert_eq!((page & 0xfff, (page >> 12) as usize % ROWS), (0, i), "{why:?} {page:x}, {when}");
            let at = mmu.peek(cpu, page, why).unwrap_or_else(|| panic!("{why:?} {page:x} has no entry, {when}"));
            let host = mmu.physical.host(at, why == Access::Write);
            assert_eq!(host.map(|h| h as u64), Some(page.wrapping_add(row.offset)), "{why:?} {page:x}, {when}");
        }
    }
    answered
}

#[test]
fn rows_answer_only_as_the_tlb_would() {
    let mut answered = 0;
    let mut filled = 0;
    for seed in 1..=60u64 {
        let mut random = Xorshift(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        // Two memories that start alike: one is asked for rows before each access.
        let (mut cpu, ram) = paged(&mut Xorshift(random.0));
        let (_, twin) = paged(&mut random);
        let (mut mmu, mut plain) = (Mmu::new(ram), Mmu::new(twin));
        for step in 0..600 {
            let when = format!("seed {seed}, step {step}");
            let linear = some_linear(&mut random);
            let size = [1, 2, 4, 8][random.below(4) as usize];
            let why = [Access::Read, Access::Write, Access::ReadForWrite, Access::Fetch][random.below(4) as usize];
            match random.below(20) {
                0 => {
                    let pcid = (cpu.cr3 & 0xfff) as u16;
                    let what = match random.below(5) {
                        0 => Invalidate::Page { linear, pcid },
                        1 => Invalidate::Address { linear, pcid },
                        2 => Invalidate::Context { pcid },
                        3 => Invalidate::All,
                        _ => Invalidate::AllButGlobal,
                    };
                    mmu.invalidate(what);
                    plain.invalidate(what);
                }
                1 => cpu.seg[CS].selector = [0, 3][random.below(2) as usize],
                2 => match random.below(8) {
                    0 => cpu.cr0 ^= WP,
                    1 => cpu.cr4 ^= SMAP,
                    2 => cpu.cr4 ^= SMEP,
                    3 => cpu.flags ^= AC,
                    4 => cpu.cr4 ^= PGE,
                    5 => cpu.cr4 ^= PCIDE,
                    6 => cpu.cr3 = ROOT | random.below(3),
                    _ => cpu.cr0 ^= PG,
                },
                // The guest changes its tables, and may or may not say so.
                3 => {
                    let at = [LEAVES, ELSEWHERE][random.below(2) as usize] + 8 * random.below(8);
                    let entry = some_entry(&mut random);
                    mmu.physical.write(at, 8, entry);
                    plain.physical.write(at, 8, entry);
                }
                // Code is kept from a page.
                4 => {
                    let at = random.below(PAGES) << 12;
                    assert_eq!(mmu.watch(at), plain.watch(at), "{when}");
                }
                n => {
                    // Now and then a row that is asked for and never used.
                    if mmu.fill(&cpu, linear, size, why) {
                        filled += 1;
                        let rows = mmu.rows(&cpu);
                        // SAFETY: as in `rows_agree`.
                        let row = unsafe { *rows.add((linear >> 12) as usize % ROWS) };
                        let page = match why {
                            Access::Read => row.read,
                            Access::Fetch => row.fetch,
                            _ => row.write,
                        };
                        assert_eq!(page, linear & !0xfff, "filled and no row, {when}");
                    } else if n < 8 {
                        continue;
                    }
                    let value = linear.wrapping_mul(0x0101_0101);
                    let done = |mmu: &mut Mmu<Flat>, cpu: &mut Cpu| match why {
                        Access::Write => mmu.write(cpu, linear, size, value, why).map(|()| 0),
                        _ => mmu.read(cpu, linear, size, why),
                    };
                    assert_eq!(done(&mut mmu, &mut cpu.clone()), done(&mut plain, &mut cpu), "{why:?}, {when}");
                }
            }
            answered += rows_agree(&cpu, &mut mmu, &when);
            assert!(mmu.physical.bytes == plain.physical.bytes, "asking for a row changed memory, {when}");
        }
    }
    assert!(filled > 1000 && answered > 20_000, "{filled} filled, {answered} answered");
}

#[test]
fn a_row_is_not_filled_by_marking_a_watched_table() {
    // The bit the walk would set in the last table, and the access that sets it.
    for (missing, why) in [(A, Access::Read), (D, Access::Write)] {
        let (cpu, mut ram) = paged(&mut Xorshift(1));
        let entry = (P | W | U | A | D | 12 << 12) & !missing;
        ram.write(LEAVES, 8, entry);
        let mut mmu = Mmu::new(ram);
        assert!(mmu.watch(LEAVES));
        let (bytes, changes) = (mmu.physical.bytes.clone(), mmu.changes());

        assert!(!mmu.fill(&cpu, 0, 8, why), "{why:?}");
        assert_eq!(mmu.physical.bytes, bytes, "{why:?}");
        assert_eq!(mmu.changes(), changes, "{why:?}");
        assert!(mmu.physical.watched[(LEAVES >> 12) as usize], "{why:?}");

        // A write of the guest's own takes the watch away, and then the walk may mark.
        mmu.physical.write(LEAVES, 8, entry);
        assert!(mmu.fill(&cpu, 0, 8, why), "{why:?}");
        assert_eq!(mmu.physical.read(LEAVES, 8), entry | missing, "{why:?}");
    }
}
