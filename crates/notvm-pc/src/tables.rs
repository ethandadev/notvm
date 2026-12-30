//! The ACPI tables: RSDP, XSDT, FADT, FACS, MADT, MCFG and DSDT, after the ACPI specification, 6.4. The DSDT
//! comes from `acpi/dsdt.asl`.
//!
//! The PC has full ACPI hardware: fixed registers at [`map::POWER`], with a power button among them. It
//! has no 8259, no 8042, no VGA and no clock alarm, and there is no switching into ACPI mode.

use crate::map;
use crate::power;

const DSDT: &[u8] = include_bytes!("../acpi/dsdt.aml");

const OEM: &[u8; 6] = b"NOTVM ";
const OEM_TABLE: &[u8; 8] = b"NOTVMPC ";

const RSDP_SIZE: usize = 36;
const HEADER: usize = 36;
const FADT_SIZE: usize = 276;
const FACS_SIZE: usize = 64;

/// FADT flags: WBINVD works, C1 is there, no fixed sleep button, no wake by the clock in the fixed
/// registers, the PM timer is 32 bits and the reset register exists. The power button stays fixed.
const FLAGS: u32 = 1 << 0 | 1 << 2 | 1 << 5 | 1 << 6 | 1 << 8 | 1 << 10;
/// IAPC_BOOT_ARCH: devices on the ISA bus, no 8042 (bit 1 clear) and no VGA.
const BOOT_ARCH: u16 = 1 << 0 | 1 << 2;

/// The kinds of address a generic address structure names, and its access widths.
const IO_SPACE: u8 = 1;
const BYTE: u8 = 1;
const WORD: u8 = 2;
const DWORD: u8 = 3;

/// Write them into RAM from [`map::TABLES`], and answer where the RSDP is.
///
/// # Panics
///
/// If `ram` ends before [`map::TABLES_END`].
pub fn write(ram: &mut [u8]) -> u64 {
    let space = &mut ram[map::TABLES as usize..map::TABLES_END as usize];
    space.fill(0);
    // Behind the RSDP, each table where the one before it ends.
    let mut end = RSDP_SIZE;
    let mut put = |bytes: &[u8], align: usize| {
        let at = end.next_multiple_of(align);
        end = at + bytes.len();
        space[at..end].copy_from_slice(bytes);
        map::TABLES + at as u64
    };
    let dsdt = put(DSDT, 16);
    let facs = put(&facs(), 64);
    let fadt = put(&fadt(facs as u32, dsdt), 16);
    let madt = put(&madt(), 16);
    let mcfg = put(&mcfg(), 16);
    let entries: Vec<u8> = [fadt, madt, mcfg].iter().flat_map(|at| at.to_le_bytes()).collect();
    let xsdt = put(&table(b"XSDT", 1, &entries), 16);
    space[..RSDP_SIZE].copy_from_slice(&rsdp(xsdt));
    map::TABLES
}

/// What makes the bytes add up to nothing.
fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, &b| sum.wrapping_sub(b))
}

/// A table: the header every one of them starts with, and its body.
fn table(signature: &[u8; 4], revision: u8, body: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(HEADER + body.len());
    t.extend_from_slice(signature);
    t.extend_from_slice(&((HEADER + body.len()) as u32).to_le_bytes());
    t.extend_from_slice(&[revision, 0]);
    t.extend_from_slice(OEM);
    t.extend_from_slice(OEM_TABLE);
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(b"NTVM");
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(body);
    t[9] = checksum(&t);
    t
}

/// The pointer to the XSDT; there is no RSDT.
fn rsdp(xsdt: u64) -> [u8; RSDP_SIZE] {
    let mut p = [0; RSDP_SIZE];
    p[..8].copy_from_slice(b"RSD PTR ");
    p[9..15].copy_from_slice(OEM);
    p[15] = 2;
    p[20..24].copy_from_slice(&(RSDP_SIZE as u32).to_le_bytes());
    p[24..32].copy_from_slice(&xsdt.to_le_bytes());
    p[8] = checksum(&p[..20]);
    p[32] = checksum(&p);
    p
}

/// The firmware's own structure, with the global lock in it. It has no checksum.
fn facs() -> [u8; FACS_SIZE] {
    let mut f = [0; FACS_SIZE];
    f[..4].copy_from_slice(b"FACS");
    f[4..8].copy_from_slice(&(FACS_SIZE as u32).to_le_bytes());
    f[32] = 2; // Version.
    f
}

/// A generic address: a register among the ports.
fn gas(port: u16, bytes: u8, access: u8) -> [u8; 12] {
    let mut g = [0; 12];
    g[..4].copy_from_slice(&[IO_SPACE, bytes * 8, 0, access]);
    g[4..12].copy_from_slice(&u64::from(port).to_le_bytes());
    g
}

fn fadt(facs: u32, dsdt: u64) -> Vec<u8> {
    let mut body = [0; FADT_SIZE - HEADER];
    // Offsets as the specification counts them, from the start of the table.
    let mut set = |at: usize, bytes: &[u8]| body[at - HEADER..at - HEADER + bytes.len()].copy_from_slice(bytes);
    let events = map::POWER + power::STATUS;
    let control = map::POWER + power::CONTROL;
    let timer = map::POWER + power::TIMER;
    set(36, &facs.to_le_bytes());
    set(40, &(dsdt as u32).to_le_bytes());
    set(46, &u16::from(map::SCI_LINE).to_le_bytes());
    // SMI_CMD stays 0: ACPI mode is all there is.
    set(56, &u32::from(events).to_le_bytes());
    set(64, &u32::from(control).to_le_bytes());
    set(76, &u32::from(timer).to_le_bytes());
    set(88, &[4, 2, 0, 4]); // The lengths of the event, control, PM2 and timer blocks.
    set(96, &101u16.to_le_bytes()); // Over 100 us: no C2.
    set(98, &1001u16.to_le_bytes()); // Over 1000 us: no C3.
    set(108, &[0x32]); // Where the clock keeps the century.
    set(109, &BOOT_ARCH.to_le_bytes());
    set(112, &FLAGS.to_le_bytes());
    set(116, &gas(map::POWER + power::RESET, 1, BYTE));
    set(128, &[power::RESET_VALUE]);
    set(131, &[4]); // ACPI 6.4.
    set(140, &dsdt.to_le_bytes());
    set(148, &gas(events, 4, WORD));
    set(172, &gas(control, 2, WORD));
    set(208, &gas(timer, 4, DWORD));
    set(268, b"notvm\0\0\0");
    table(b"FACP", 6, &body)
}

/// One processor, one I/O APIC, and no 8259 beside them.
fn madt() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&(map::LAPIC as u32).to_le_bytes());
    body.extend_from_slice(&0u32.to_le_bytes()); // Flags: PCAT_COMPAT clear.
                                                 // Local APIC: processor UID 0, APIC ID 0, enabled.
    body.extend_from_slice(&[0, 8, 0, 0]);
    body.extend_from_slice(&1u32.to_le_bytes());
    // I/O APIC 0, its lines the global interrupts from 0.
    body.extend_from_slice(&[1, 12, 0, 0]);
    body.extend_from_slice(&(map::IOAPIC as u32).to_le_bytes());
    body.extend_from_slice(&0u32.to_le_bytes());
    // ACPI's interrupt is not as ISA lines are: level-triggered, active high.
    body.extend_from_slice(&[2, 10, 0, map::SCI_LINE]);
    body.extend_from_slice(&u32::from(map::SCI_LINE).to_le_bytes());
    body.extend_from_slice(&0x000du16.to_le_bytes());
    table(b"APIC", 5, &body)
}

/// Where the PCI bus's configuration space is: one segment with one bus.
fn mcfg() -> Vec<u8> {
    let mut body = vec![0; 8];
    body.extend_from_slice(&map::ECAM.to_le_bytes());
    body.extend_from_slice(&[0; 8]); // Segment 0, from bus 0 to bus 0.
    table(b"MCFG", 1, &body)
}
