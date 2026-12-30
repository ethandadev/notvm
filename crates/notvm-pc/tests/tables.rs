//! The ACPI tables as they land in RAM, and the DSDT's source against the machine's map.

use notvm_pc::{map, power, tables};

const ASL: &str = include_str!("../acpi/dsdt.asl");

struct Ram(Vec<u8>);

impl Ram {
    fn new() -> Ram {
        let mut ram = vec![0xaa; 2 << 20];
        assert_eq!(tables::write(&mut ram), map::TABLES);
        let (below, above) = (&ram[..map::TABLES as usize], &ram[map::TABLES_END as usize..]);
        assert!(below.iter().chain(above).all(|&b| b == 0xaa), "outside the tables' space");
        Ram(ram)
    }

    fn at(&self, at: u64, len: usize) -> &[u8] {
        assert!(at >= map::TABLES && at + len as u64 <= map::TABLES_END);
        &self.0[at as usize..][..len]
    }

    /// The table at an address, its checksum right.
    fn table(&self, at: u64, signature: &str) -> &[u8] {
        let len = u32_at(self.at(at, 8), 4) as usize;
        let table = self.at(at, len);
        assert_eq!(&table[..4], signature.as_bytes());
        assert_eq!(sum(table), 0, "{signature}");
        table
    }

    fn rsdp(&self) -> &[u8] {
        self.at(map::TABLES, 36)
    }

    /// The addresses of the FADT, the MADT and the MCFG.
    fn listed(&self) -> [u64; 3] {
        let xsdt = self.table(u64_at(self.rsdp(), 24), "XSDT");
        assert_eq!(xsdt.len(), 36 + 3 * 8);
        [u64_at(xsdt, 36), u64_at(xsdt, 44), u64_at(xsdt, 52)]
    }
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, &b| sum.wrapping_add(b))
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn the_pointers_and_checksums() {
    let ram = Ram::new();
    let rsdp = ram.rsdp();
    assert_eq!(map::TABLES % 16, 0);
    assert_eq!((&rsdp[..8], rsdp[15], u32_at(rsdp, 20)), (&b"RSD PTR "[..], 2, 36));
    assert_eq!((sum(&rsdp[..20]), sum(rsdp)), (0, 0));
    assert_eq!(u32_at(rsdp, 16), 0, "no RSDT");

    let [fadt, ..] = ram.listed();
    let fadt = ram.table(fadt, "FACP");
    assert_eq!(fadt.len(), 276);
    let dsdt = u64_at(fadt, 140);
    assert_eq!(u64::from(u32_at(fadt, 40)), dsdt);
    ram.table(dsdt, "DSDT");
    let facs = u64::from(u32_at(fadt, 36));
    assert_eq!(facs % 64, 0);
    assert_eq!((&ram.at(facs, 64)[..4], u32_at(ram.at(facs, 64), 4)), (&b"FACS"[..], 64));
    assert_eq!(u64_at(fadt, 132), 0, "one of the two FACS fields");
}

#[test]
fn the_fadt_matches_the_registers() {
    let ram = Ram::new();
    let fadt = ram.table(ram.listed()[0], "FACP");
    let at = |offset: u16| u64::from(map::POWER + offset);
    assert_eq!(u16_at(fadt, 46), u16::from(map::SCI_LINE));
    assert_eq!(u32_at(fadt, 48), 0, "no SMI command");
    // The 32-bit field, the X_ field, the length and the generic address's width and access size.
    for (old, new, length, offset, bytes, access) in
        [(56, 148, 88, power::STATUS, 4, 2), (64, 172, 89, power::CONTROL, 2, 2), (76, 208, 91, power::TIMER, 4, 3)]
    {
        assert_eq!(u64::from(u32_at(fadt, old)), at(offset));
        assert_eq!(fadt[length], bytes);
        assert_eq!(fadt[new..new + 4], [1, 8 * bytes, 0, access]);
        assert_eq!(u64_at(fadt, new + 4), at(offset));
    }
    assert_eq!(power::ENABLE, power::STATUS + 2);
    assert_eq!(fadt[116..120], [1, 8, 0, 1]);
    assert_eq!((u64_at(fadt, 120), fadt[128]), (at(power::RESET), power::RESET_VALUE));
    let flags = u32_at(fadt, 112);
    assert_eq!(flags & (1 << 8 | 1 << 10), 1 << 8 | 1 << 10, "32-bit timer and reset register");
    assert_eq!(flags & (1 << 4 | 1 << 20), 0, "a fixed power button on full ACPI hardware");
    // No 8042, no VGA, and the CMOS clock is there.
    assert_eq!(u16_at(fadt, 109) & (1 << 1 | 1 << 2 | 1 << 5), 1 << 2);
    assert_eq!(fadt[108], 0x32);
}

#[test]
fn the_madt_matches_the_map() {
    let ram = Ram::new();
    let madt = ram.table(ram.listed()[1], "APIC");
    assert_eq!(u64::from(u32_at(madt, 36)), map::LAPIC);
    assert_eq!(u32_at(madt, 40), 0, "no 8259");
    let mut entries = Vec::new();
    let mut at = 44;
    while at < madt.len() {
        entries.push(&madt[at..at + usize::from(madt[at + 1])]);
        at += usize::from(madt[at + 1]);
    }
    let [processor, io, over] = entries[..] else { panic!("{entries:?}") };
    assert_eq!(processor, [0, 8, 0, 0, 1, 0, 0, 0]);
    assert_eq!((io[0], u64::from(u32_at(io, 4)), u32_at(io, 8)), (1, map::IOAPIC, 0));
    assert_eq!((over[0], over[2], over[3], u32_at(over, 4)), (2, 0, map::SCI_LINE, map::SCI_LINE.into()));
    assert_eq!(u16_at(over, 8), 0b11_01, "level, active high");
}

#[test]
fn the_mcfg_matches_the_map() {
    let ram = Ram::new();
    let mcfg = ram.table(ram.listed()[2], "MCFG");
    assert_eq!(mcfg.len(), 44 + 16, "one bus segment");
    assert_eq!(u64_at(mcfg, 44), map::ECAM);
    assert_eq!((u16_at(mcfg, 52), mcfg[54], mcfg[55]), (0, 0, 0), "segment 0, bus 0 only");
    // A megabyte for the 32 slots of 8 functions of one bus.
    assert_eq!(map::ECAM_SIZE, 32 * 8 * 4096);
}

#[test]
fn the_dsdt_matches_the_map() {
    let ram = Ram::new();
    let fadt = ram.table(ram.listed()[0], "FACP");
    let dsdt = ram.table(u64_at(fadt, 140), "DSDT");
    assert_eq!(dsdt, include_bytes!("../acpi/dsdt.aml"));
    let has = |bytes: &[u8]| dsdt.windows(bytes.len()).any(|w| w == bytes);

    for (port, count) in [(map::COM1, 8), (map::CMOS, 2)] {
        let line = format!("IO (Decode16, {port:#06X}, {port:#06X}, 0x01, {count:#04X})").replace("0X", "0x");
        assert!(ASL.contains(&line), "{line}");
        // And the same as compiled: an I/O port descriptor.
        let [low, high] = port.to_le_bytes();
        assert!(has(&[0x47, 0x01, low, high, low, high, 0x01, count]), "dsdt.aml is older than dsdt.asl");
    }
    assert!(ASL.contains(&format!("IRQNoFlags () {{{}}}", map::COM1_LINE)));
    assert!(has(&[&[0x22][..], &(1u16 << map::COM1_LINE).to_le_bytes()].concat()));

    let s5 = power::S5;
    assert!(ASL.contains(&format!("Name (\\_S5, Package () {{ {s5}, {s5}, 0, 0 }})")));
    assert!(has(&[b'_', b'S', b'5', b'_', 0x12, 0x08, 0x04, 0x0a, s5, 0x0a, s5]));

    // The bus: its windows, and each slot's line.
    let end = map::PCI + map::PCI_SIZE - 1;
    assert!(ASL.contains(
        &format!("0x00000000, {:#010X}, {end:#010X}, 0x00000000, {:#X})", map::PCI, map::PCI_SIZE).replace("0X", "0x")
    ));
    assert!(has(&[
        &(map::PCI as u32).to_le_bytes()[..],
        &(end as u32).to_le_bytes(),
        &[0; 4],
        &(map::PCI_SIZE as u32).to_le_bytes()
    ]
    .concat()));
    assert!(ASL.contains(&format!("0x0000, {:#06X}, 0xFFFF, 0x0000", map::PCI_PORTS).replace("0X", "0x")));
    assert!(has(&[0xf8, 0x0c, 0xf8, 0x0c, 0x01, 0x08]), "the ports of configuration space");
    for slot in 1..=map::PCI_SLOTS {
        let line = map::PCI_LINE + slot - 1;
        assert!(ASL.contains(&format!("Package () {{0x{slot:04X}FFFF, 0, 0, {line}}}")), "slot {slot}");
        // A double word, two zeros and a byte.
        assert!(has(&[0x0c, 0xff, 0xff, slot, 0, 0, 0, 0x0a, line]), "slot {slot}");
    }
}
