//! ACPI table generator (ACPI 6.3, hardware-reduced, ARM64 GICv3).
//!
//! Builds RSDP, XSDT, FADT, MADT, GTDT, MCFG, SPCR, PPTT and a precompiled DSDT into a single blob whose internal
//! pointers assume it is loaded at `base`. The DSDT comes from `acpi/dsdt.asl` (compiled with `iasl`).
use crate::boot;
use crate::topology::{mpidr, Cache, CLUSTER_CPUS, L1D, L1I, L2};

const DSDT_AML: &[u8] = include_bytes!("../acpi/dsdt.aml");
/// The same DSDT with a ThinkPad X1 Carbon's 57 Wh battery, in mWh, for a machine with an identity of its own: the
/// plain one reports 49.5 Ah at 11.5 V (570 Wh), which no laptop has.
const DSDT_OWN_AML: &[u8] = include_bytes!("../acpi/dsdt-thinkpad-x1-carbon-11.aml");
const TPM_AML: &[u8] = include_bytes!("../acpi/tpm.aml");
/// From hardware 1.1 on: the battery's `_BIX` and the `_OSC` that goes with `_CPC` (`acpi/power.asl`).
const POWER_AML: &[u8] = include_bytes!("../acpi/power.aml");
const OEM_ID: &[u8; 6] = b"LENOVO";
const OEM_TABLE_ID: &[u8; 8] = b"TP-N3H  ";
const CREATOR_ID: &[u8; 4] = b"INTL";

/// Inputs that shape the tables.
pub struct AcpiConfig {
    pub cpus: u32,
    pub base: u64,
}

fn header(sig: &[u8; 4], len: u32, rev: u8) -> Vec<u8> {
    let mut h = Vec::with_capacity(len as usize);
    h.extend_from_slice(sig);
    h.extend_from_slice(&len.to_le_bytes());
    h.push(rev);
    h.push(0); // checksum, filled by `finish`
    h.extend_from_slice(OEM_ID);
    h.extend_from_slice(OEM_TABLE_ID);
    h.extend_from_slice(&1u32.to_le_bytes()); // OEM revision
    h.extend_from_slice(CREATOR_ID);
    h.extend_from_slice(&20250101u32.to_le_bytes());
    h
}

/// Fix the length field and checksum of a finished table.
fn finish(mut t: Vec<u8>) -> Vec<u8> {
    let len = t.len() as u32;
    t[4..8].copy_from_slice(&len.to_le_bytes());
    t[9] = 0;
    let sum = t.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    t[9] = 0u8.wrapping_sub(sum);
    t
}

fn gas(space: u8, width: u8, access: u8, addr: u64) -> [u8; 12] {
    let mut g = [0u8; 12];
    g[0] = space;
    g[1] = width;
    g[3] = access;
    g[4..12].copy_from_slice(&addr.to_le_bytes());
    g
}

fn fadt(dsdt_addr: u64) -> Vec<u8> {
    let mut t = header(b"FACP", 276, 6);
    t.resize(276, 0);
    // Flags: HW_REDUCED_ACPI (bit 20). Not LOW_POWER_S0_IDLE_CAPABLE (bit 21): with it Windows takes the power
    // button for "sleep" and only turns its screen off, so the machine cannot be shut down from outside.
    t[112..116].copy_from_slice(&(1u32 << 20).to_le_bytes());
    t[129..131].copy_from_slice(&1u16.to_le_bytes()); // ARM_BOOT_ARCH: PSCI compliant, SMC conduit
    t[131] = 3; // FADT minor version
    t[140..148].copy_from_slice(&dsdt_addr.to_le_bytes());
    finish(t)
}

fn madt(cpus: u32) -> Vec<u8> {
    let mut t = header(b"APIC", 44, 4);
    t.extend_from_slice(&0u32.to_le_bytes()); // local interrupt controller address (unused with GICv3)
    t.extend_from_slice(&0u32.to_le_bytes()); // flags
    for i in 0..cpus {
        t.extend_from_slice(&[0x0b, 80, 0, 0]);
        t.extend_from_slice(&i.to_le_bytes()); // CPU interface number
        t.extend_from_slice(&i.to_le_bytes()); // ACPI processor UID
        t.extend_from_slice(&1u32.to_le_bytes()); // flags: enabled
        t.extend_from_slice(&0u32.to_le_bytes()); // parking protocol version
        t.extend_from_slice(&23u32.to_le_bytes()); // performance interrupt (PMU PPI)
        t.extend_from_slice(&0u64.to_le_bytes()); // parked address
        t.extend_from_slice(&0u64.to_le_bytes()); // physical base (system-register interface)
        t.extend_from_slice(&0u64.to_le_bytes()); // GICV
        t.extend_from_slice(&0u64.to_le_bytes()); // GICH
        t.extend_from_slice(&25u32.to_le_bytes()); // VGIC maintenance interrupt
        t.extend_from_slice(&0u64.to_le_bytes()); // GICR base (described by the GICR structure)
        t.extend_from_slice(&mpidr(i).to_le_bytes());
        t.extend_from_slice(&[0, 0, 0, 0]); // efficiency class + reserved
    }
    t.extend_from_slice(&[0x0c, 24, 0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes()); // GIC ID
    t.extend_from_slice(&boot::GIC_DIST_BASE.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes()); // system vector base
    t.extend_from_slice(&[3, 0, 0, 0]); // GICv3
                                        // The message frame, which PCI devices write to for their MSI-X interrupts.
    t.extend_from_slice(&[0x0d, 24, 0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes()); // frame ID
    t.extend_from_slice(&boot::GIC_MSI_BASE.to_le_bytes());
    t.extend_from_slice(&1u32.to_le_bytes()); // flags: take the interrupt range from here
    t.extend_from_slice(&(boot::MSI_INTID_COUNT as u16).to_le_bytes());
    t.extend_from_slice(&(boot::MSI_INTID_BASE as u16).to_le_bytes());
    t.extend_from_slice(&[0x0e, 16, 0, 0]);
    t.extend_from_slice(&boot::GIC_REDIST_BASE.to_le_bytes());
    t.extend_from_slice(&(0x20000 * cpus).to_le_bytes());
    finish(t)
}

fn gtdt() -> Vec<u8> {
    let mut t = header(b"GTDT", 104, 2);
    t.extend_from_slice(&u64::MAX.to_le_bytes()); // CntControlBase: none
    t.extend_from_slice(&0u32.to_le_bytes()); // reserved
                                              // Secure EL1, non-secure EL1, virtual, non-secure EL2 timers: GSIV (PPI + 16) and flags (always-on).
    for gsiv in [29u32, 30, 27, 26] {
        t.extend_from_slice(&gsiv.to_le_bytes());
        t.extend_from_slice(&4u32.to_le_bytes());
    }
    t.extend_from_slice(&u64::MAX.to_le_bytes()); // CntReadBase: none
    t.extend_from_slice(&0u32.to_le_bytes()); // platform timer count
    t.extend_from_slice(&0u32.to_le_bytes()); // platform timer offset
    t.extend_from_slice(&0u32.to_le_bytes()); // virtual EL2 GSIV (absent)
    t.extend_from_slice(&0u32.to_le_bytes()); // virtual EL2 flags
    t.resize(104, 0);
    finish(t)
}

fn mcfg() -> Vec<u8> {
    let mut t = header(b"MCFG", 44, 1);
    t.extend_from_slice(&0u64.to_le_bytes()); // reserved
    t.extend_from_slice(&boot::PCIE_ECAM_BASE.to_le_bytes());
    t.extend_from_slice(&0u16.to_le_bytes()); // segment
    t.extend_from_slice(&[0, 0xf]); // bus range
    t.extend_from_slice(&0u32.to_le_bytes());
    finish(t)
}

fn spcr() -> Vec<u8> {
    let mut t = header(b"SPCR", 80, 2);
    t.push(3); // interface type: ARM PL011
    t.extend_from_slice(&[0, 0, 0]);
    t.extend_from_slice(&gas(0, 32, 3, boot::UART_BASE));
    t.push(8); // interrupt type: ARMH GIC
    t.push(0); // PC-AT IRQ
    t.extend_from_slice(&(32 + boot::UART_SPI).to_le_bytes()); // GSIV
    t.push(3); // baud rate: 115200
    t.push(0); // parity
    t.push(1); // stop bits
    t.push(0); // flow control
    t.push(2); // terminal type: VT-UTF8
    t.push(0); // language
    t.extend_from_slice(&0xffffu16.to_le_bytes()); // PCI device id: not PCI
    t.extend_from_slice(&0xffffu16.to_le_bytes()); // PCI vendor id
    t.extend_from_slice(&[0, 0, 0]); // PCI bus/device/function
    t.extend_from_slice(&0u32.to_le_bytes()); // PCI flags
    t.push(0); // PCI segment
    t.resize(80, 0);
    finish(t)
}

/// PPTT cache type structure. `kind` is the ACPI cache type: 0 data, 1 instruction, 2 unified.
///
/// The "next level" field stays zero: Linux counts a cache reached through it as private to the starting core,
/// which would turn the shared L2 into one per core. Each level is listed on the node that shares it instead.
fn pptt_cache(t: &mut Vec<u8>, kind: u8, cache: &Cache) -> u32 {
    let off = t.len() as u32;
    t.extend_from_slice(&[1, 24, 0, 0]);
    t.extend_from_slice(&0x7fu32.to_le_bytes()); // size, sets, ways, allocation, type, policy and line size valid
    t.extend_from_slice(&0u32.to_le_bytes()); // next level (see above)
    t.extend_from_slice(&cache.size.to_le_bytes());
    t.extend_from_slice(&cache.sets().to_le_bytes());
    t.push(cache.ways);
    t.push(0x03 | (kind << 2)); // read and write allocate, write-back
    t.extend_from_slice(&cache.line.to_le_bytes());
    off
}

/// PPTT processor hierarchy node with its private caches. Returns the node's offset in the table.
fn pptt_node(t: &mut Vec<u8>, flags: u32, parent: u32, id: u32, caches: &[u32]) -> u32 {
    let off = t.len() as u32;
    t.extend_from_slice(&[0, 20 + 4 * caches.len() as u8, 0, 0]);
    t.extend_from_slice(&flags.to_le_bytes());
    t.extend_from_slice(&parent.to_le_bytes());
    t.extend_from_slice(&id.to_le_bytes());
    t.extend_from_slice(&(caches.len() as u32).to_le_bytes());
    for c in caches {
        t.extend_from_slice(&c.to_le_bytes());
    }
    off
}

/// Processor topology: one package, clusters sharing an L2, private L1 caches per core.
fn pptt(cpus: u32) -> Vec<u8> {
    const PACKAGE: u32 = 1 << 0;
    const ID_VALID: u32 = 1 << 1;
    const LEAF: u32 = 1 << 3;
    const IDENTICAL: u32 = 1 << 4;
    let mut t = header(b"PPTT", 36, 2);
    let package = pptt_node(&mut t, PACKAGE | ID_VALID | IDENTICAL, 0, 0, &[]);
    for cluster in 0..cpus.div_ceil(CLUSTER_CPUS) {
        let l2 = pptt_cache(&mut t, 2, &L2);
        let node = pptt_node(&mut t, ID_VALID | IDENTICAL, package, cluster, &[l2]);
        for cpu in cluster * CLUSTER_CPUS..cpus.min((cluster + 1) * CLUSTER_CPUS) {
            let l1d = pptt_cache(&mut t, 0, &L1D);
            let l1i = pptt_cache(&mut t, 1, &L1I);
            // The leaf's ID is the ACPI processor UID used in the MADT.
            pptt_node(&mut t, ID_VALID | LEAF, node, cpu, &[l1d, l1i]);
        }
    }
    finish(t)
}

/// An AML package: `op`, the PkgLength encoding (which counts its own bytes), then the contents.
fn aml_package(op: &[u8], contents: &[u8]) -> Vec<u8> {
    let mut out = op.to_vec();
    let len = contents.len();
    if len + 1 < 0x40 {
        out.push((len + 1) as u8);
    } else {
        // Two bytes hold twelve bits of length, three hold twenty.
        let more = if len + 2 <= 0xfff { 1 } else { 2 };
        let total = len + 1 + more;
        assert!(total <= 0xf_ffff, "AML package too large");
        out.push((more << 6) as u8 | (total & 0xf) as u8);
        out.extend_from_slice(&((total >> 4) as u16).to_le_bytes()[..more]);
    }
    out.extend_from_slice(contents);
    out
}

/// How fast the processors are said to be, for `_CPC`; performance is counted in MHz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speeds {
    pub highest: u32,
    pub nominal: u32,
}

/// The speeds of the processors of `profile`, for a machine that is shown them. The highest is SMBIOS's, the nominal
/// one two thirds of it, as a thin laptop's base clock is to its boost.
pub fn speeds(profile: &crate::smbios::HardwareProfile) -> Option<Speeds> {
    let highest = u32::from(profile.cpu_max_mhz);
    shows_power(profile).then_some(Speeds { highest, nominal: highest * 2 / 3 / 100 * 100 })
}

/// An AML integer in its shortest form.
fn aml_integer(out: &mut Vec<u8>, v: u32) {
    match v {
        0 | 1 => out.push(v as u8),
        2..=0xff => out.extend_from_slice(&[0x0a, v as u8]),
        0x100..=0xffff => {
            out.push(0x0b);
            out.extend_from_slice(&(v as u16).to_le_bytes());
        }
        _ => {
            out.push(0x0c);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// `ResourceTemplate () { Register (SystemMemory, width, 0, address, access) }`; all zeros is a register there is not.
fn aml_register(out: &mut Vec<u8>, width: u8, address: u64) {
    let access = match width {
        32 => 3,
        64 => 4,
        _ => 0,
    };
    let mut resource = vec![0x0a, 17, 0x82, 12, 0, 0, width, 0, access];
    resource.extend_from_slice(&address.to_le_bytes());
    resource.extend_from_slice(&[0x79, 0]);
    out.extend(aml_package(&[0x11], &resource)); // BufferOp
}

/// The registers behind the battery's that the guest's frequency driver uses (`notvm-devices`' `battery.rs` has the
/// same places): each processor's desired performance, and its reference and delivered counters.
const CPC_DESIRED: u64 = boot::BATTERY_BASE + 0x100;
const CPC_COUNTERS: u64 = boot::BATTERY_BASE + 0x400;
const CPC_LIMITED: u64 = boot::BATTERY_BASE + 0x28;
const _: () = assert!(CPC_DESIRED + 4 * boot::MAX_CPUS as u64 <= CPC_COUNTERS);
const _: () = assert!(CPC_COUNTERS + 16 * boot::MAX_CPUS as u64 <= boot::BATTERY_BASE + 0x1000);

/// `Name (_CPC, ...)` of processor `cpu`, revision 3 (ACPI 6.2, 8.4.7.1).
fn cpc(cpu: u32, speeds: Speeds) -> Vec<u8> {
    const LOWEST_NONLINEAR: u32 = 1000;
    const LOWEST: u32 = 400;
    let mut e = vec![23u8]; // NumElements
    let int = aml_integer;
    let none = |e: &mut Vec<u8>| aml_register(e, 0, 0);
    int(&mut e, 23); // NumEntries
    int(&mut e, 3); // Revision
    for v in [speeds.highest, speeds.nominal, LOWEST_NONLINEAR, LOWEST] {
        int(&mut e, v);
    }
    none(&mut e); // guaranteed performance
    aml_register(&mut e, 32, CPC_DESIRED + 4 * u64::from(cpu));
    (0..4).for_each(|_| none(&mut e)); // minimum, maximum, tolerance, time window
    int(&mut e, 0); // the counters never wrap
    let counters = CPC_COUNTERS + 16 * u64::from(cpu);
    aml_register(&mut e, 64, counters);
    aml_register(&mut e, 64, counters + 8);
    // Performance limited is not one of the optional ones. A word of the battery's window that reads 0, never
    // limited, and drops what is written to it.
    aml_register(&mut e, 32, CPC_LIMITED);
    none(&mut e); // enable
    int(&mut e, 0); // no autonomous selection
    (0..2).for_each(|_| none(&mut e)); // activity window, energy preference
    int(&mut e, speeds.nominal); // the reference counter's performance
    int(&mut e, LOWEST); // MHz
    int(&mut e, speeds.nominal); // MHz
    let mut name = b"\x08_CPC".to_vec();
    name.extend(aml_package(&[0x12], &e)); // PackageOp
    name
}

/// SSDT declaring one processor device (`ACPI0007`) per CPU under `\_SB`. Operating systems register their CPU
/// devices from these; `_UID` matches the MADT and PPTT processor UID.
fn cpu_ssdt(cpus: u32, speeds: Option<Speeds>) -> Vec<u8> {
    let mut scope = b"\\_SB_".to_vec();
    for cpu in 0..cpus {
        let mut dev = format!("C{cpu:03X}").into_bytes();
        dev.extend_from_slice(b"\x08_HID\x0dACPI0007\0"); // Name(_HID, "ACPI0007")
        dev.extend_from_slice(b"\x08_UID\x0a"); // Name(_UID, <byte>)
        dev.push(cpu as u8);
        if let Some(speeds) = speeds {
            dev.extend(cpc(cpu, speeds));
        }
        scope.extend(aml_package(&[0x5b, 0x82], &dev)); // DeviceOp
    }
    let mut t = header(b"SSDT", 36, 2);
    t.extend(aml_package(&[0x10], &scope)); // ScopeOp
    finish(t)
}

fn dsdt() -> Vec<u8> {
    finish(DSDT_AML.to_vec())
}

fn align8(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(8) {
        v.push(0);
    }
}

/// The individual tables (FADT, MADT, GTDT, MCFG, SPCR, PPTT, SSDT, DSDT) without RSDP/XSDT, for firmware that installs them
/// through the ACPI table protocol (which rebuilds the XSDT and patches the FADT's DSDT pointer itself).
pub fn tables(cpus: u32, tpm: bool) -> Vec<Vec<u8>> {
    let mut all = vec![fadt(0), madt(cpus), gtdt(), mcfg(), spcr(), pptt(cpus), cpu_ssdt(cpus, None), dsdt()];
    if tpm {
        all.extend([tpm2(), TPM_AML.to_vec()]);
    }
    all
}

/// Whether the machine is shown the power tables of hardware 1.1: `_BIX` and the processors' `_CPC`.
pub fn shows_power(profile: &crate::smbios::HardwareProfile) -> bool {
    profile.has_own_hardware() && profile.hardware >= crate::hardware::V1_1
}

/// The same tables for a machine that passes for one of the Arm laptops (see [`crate::laptops`]): its OEM IDs in every
/// header and its battery in the DSDT. A machine with no laptop gets exactly what [`tables`] makes.
pub fn tables_for(cpus: u32, tpm: bool, profile: &crate::smbios::HardwareProfile) -> Vec<Vec<u8>> {
    let mut all = tables(cpus, tpm);
    if let Some(speeds) = speeds(profile) {
        for t in &mut all {
            if t.starts_with(b"SSDT") && t.windows(8).any(|w| w == b"ACPI0007") {
                *t = cpu_ssdt(cpus, Some(speeds));
            }
        }
        all.push(POWER_AML.to_vec());
    }
    if profile.laptop.is_none() && profile.has_own_hardware() {
        for t in &mut all {
            if t.starts_with(b"DSDT") {
                *t = finish(DSDT_OWN_AML.to_vec());
            }
        }
    }
    if let Some(laptop) = profile.laptop {
        for t in &mut all {
            if t.starts_with(b"DSDT") {
                *t = laptop.dsdt.to_vec();
            }
            t[10..16].copy_from_slice(laptop.acpi_oem_id);
            t[16..24].copy_from_slice(laptop.acpi_oem_table_id);
            *t = finish(std::mem::take(t));
        }
    }
    all
}

/// The TPM2 table: where the command buffer registers are, and that they are started through them.
fn tpm2() -> Vec<u8> {
    let mut t = header(b"TPM2", 52, 4);
    t.extend_from_slice(&0u16.to_le_bytes()); // platform class: client
    t.extend_from_slice(&0u16.to_le_bytes()); // reserved
    t.extend_from_slice(&(boot::TPM_BASE + 0x40).to_le_bytes()); // control area
    t.extend_from_slice(&7u32.to_le_bytes()); // start method: command response buffer
    finish(t)
}

/// Build the complete table set. Returns the blob and the guest-physical address of the RSDP inside it
/// (always `cfg.base`).
pub fn build(cfg: &AcpiConfig) -> Vec<u8> {
    // Layout: RSDP (36) | XSDT | FADT | MADT | GTDT | MCFG | SPCR | PPTT | SSDT | DSDT, each 8-byte aligned.
    let bodies = [madt(cfg.cpus), gtdt(), mcfg(), spcr(), pptt(cfg.cpus), cpu_ssdt(cfg.cpus, None)];
    let rsdp_len = 40usize; // 36-byte RSDP padded to 8
    let xsdt_len = 36 + 8 * (bodies.len() + 1);
    let mut off = rsdp_len;
    let xsdt_off = off;
    off += xsdt_len.div_ceil(8) * 8;
    let fadt_off = off;
    off += 276usize.div_ceil(8) * 8;
    let mut offs = Vec::new();
    for b in &bodies {
        offs.push(off);
        off += b.len().div_ceil(8) * 8;
    }
    let dsdt_off = off;

    let mut blob = vec![0u8; rsdp_len];
    // RSDP (ACPI 2.0+).
    blob[0..8].copy_from_slice(b"RSD PTR ");
    blob[9..15].copy_from_slice(OEM_ID);
    blob[15] = 2;
    blob[20..24].copy_from_slice(&36u32.to_le_bytes());
    blob[24..32].copy_from_slice(&(cfg.base + xsdt_off as u64).to_le_bytes());
    let c1 = blob[..20].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    blob[8] = 0u8.wrapping_sub(c1);
    let c2 = blob[..36].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    blob[32] = 0u8.wrapping_sub(c2);

    // XSDT.
    let mut x = header(b"XSDT", 0, 1);
    x.extend_from_slice(&(cfg.base + fadt_off as u64).to_le_bytes());
    for o in &offs {
        x.extend_from_slice(&(cfg.base + *o as u64).to_le_bytes());
    }
    blob.extend_from_slice(&finish(x));
    align8(&mut blob);
    assert_eq!(blob.len(), fadt_off);
    blob.extend_from_slice(&fadt(cfg.base + dsdt_off as u64));
    align8(&mut blob);
    for (b, o) in bodies.iter().zip(&offs) {
        assert_eq!(blob.len(), *o);
        blob.extend_from_slice(b);
        align8(&mut blob);
    }
    assert_eq!(blob.len(), dsdt_off);
    blob.extend_from_slice(&dsdt());
    blob
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x8_0f00_0000;

    fn blob() -> Vec<u8> {
        build(&AcpiConfig { cpus: 4, base: BASE })
    }

    fn table_at(b: &[u8], addr: u64) -> &[u8] {
        let o = (addr - BASE) as usize;
        let len = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize;
        &b[o..o + len]
    }

    #[test]
    fn rsdp_and_xsdt_chain_with_valid_checksums() {
        let b = blob();
        assert_eq!(&b[0..8], b"RSD PTR ");
        assert_eq!(b[..20].iter().fold(0u8, |a, x| a.wrapping_add(*x)), 0);
        assert_eq!(b[..36].iter().fold(0u8, |a, x| a.wrapping_add(*x)), 0);
        let xsdt = table_at(&b, u64::from_le_bytes(b[24..32].try_into().unwrap()));
        assert_eq!(&xsdt[0..4], b"XSDT");
        assert_eq!(xsdt.iter().fold(0u8, |a, x| a.wrapping_add(*x)), 0);
        let mut sigs = Vec::new();
        for e in xsdt[36..].chunks(8) {
            let t = table_at(&b, u64::from_le_bytes(e.try_into().unwrap()));
            assert_eq!(t.iter().fold(0u8, |a, x| a.wrapping_add(*x)), 0, "{:?}", &t[0..4]);
            sigs.push(String::from_utf8(t[0..4].to_vec()).unwrap());
        }
        assert_eq!(sigs, ["FACP", "APIC", "GTDT", "MCFG", "SPCR", "PPTT", "SSDT"]);
    }

    #[test]
    fn fadt_points_at_dsdt_and_is_hardware_reduced() {
        let b = blob();
        let xsdt = table_at(&b, u64::from_le_bytes(b[24..32].try_into().unwrap()));
        let fadt = table_at(&b, u64::from_le_bytes(xsdt[36..44].try_into().unwrap()));
        let flags = u32::from_le_bytes(fadt[112..116].try_into().unwrap());
        assert_ne!(flags & (1 << 20), 0);
        let dsdt = table_at(&b, u64::from_le_bytes(fadt[140..148].try_into().unwrap()));
        assert_eq!(&dsdt[0..4], b"DSDT");
        assert_eq!(dsdt.iter().fold(0u8, |a, x| a.wrapping_add(*x)), 0);
    }

    #[test]
    fn madt_has_one_gicc_per_cpu() {
        let b = blob();
        let xsdt = table_at(&b, u64::from_le_bytes(b[24..32].try_into().unwrap()));
        let madt = table_at(&b, u64::from_le_bytes(xsdt[44..52].try_into().unwrap()));
        let mut i = 44;
        let (mut giccs, mut gicd, mut gicr, mut frames) = (0, 0, 0, 0);
        while i < madt.len() {
            match madt[i] {
                0x0b => giccs += 1,
                0x0c => gicd += 1,
                0x0d => frames += 1,
                0x0e => gicr += 1,
                t => panic!("unexpected type {t}"),
            }
            i += madt[i + 1] as usize;
        }
        assert_eq!((giccs, gicd, gicr, frames), (4, 1, 1, 1));
    }

    #[test]
    fn a_hypervisor_in_the_guest_finds_what_it_needs() {
        // With --nested the guest starts at EL2, where only these tables tell KVM what is there.
        let b = blob();
        let xsdt = table_at(&b, u64::from_le_bytes(b[24..32].try_into().unwrap()));
        let fadt = table_at(&b, u64::from_le_bytes(xsdt[36..44].try_into().unwrap()));
        // PSCI by SMC (bit 1 would say HVC, which at EL2 is the guest's own).
        assert_eq!(u16::from_le_bytes(fadt[129..131].try_into().unwrap()), 1);
        // The virtual interrupt interface's maintenance interrupt in each processor's entry, and EL2's timer.
        assert_eq!(u32::from_le_bytes(madt(1)[44 + 56..44 + 60].try_into().unwrap()), 25);
        assert_eq!(u32::from_le_bytes(gtdt()[72..76].try_into().unwrap()), 26);
    }

    #[test]
    fn madt_gives_each_cpu_its_affinity_and_its_own_uid() {
        let t = madt(20);
        let mut found = Vec::new();
        let mut i = 44;
        while i < t.len() {
            if t[i] == 0x0b {
                let uid = u32::from_le_bytes(t[i + 8..i + 12].try_into().unwrap());
                found.push((uid, u64::from_le_bytes(t[i + 68..i + 76].try_into().unwrap())));
            }
            i += t[i + 1] as usize;
        }
        assert_eq!(found, (0..20).map(|c| (c, mpidr(c))).collect::<Vec<_>>());
        assert_eq!(found[16], (16, 0x100));
    }

    #[test]
    fn pptt_describes_every_cpu_under_a_cluster() {
        let t = pptt(6);
        let u32_at = |o: usize| u32::from_le_bytes(t[o..o + 4].try_into().unwrap());
        let (mut i, mut leaves, mut clusters, mut caches) = (36, Vec::new(), Vec::new(), Vec::new());
        while i < t.len() {
            match t[i] {
                1 => {
                    assert_eq!(u32_at(i + 8), 0, "next level must stay zero (see pptt_cache)");
                    caches.push(i as u32);
                }
                0 if u32_at(i + 4) & (1 << 3) != 0 => leaves.push((u32_at(i + 12), u32_at(i + 8))),
                0 if u32_at(i + 4) & 1 == 0 => clusters.push(i as u32),
                0 => {}
                k => panic!("unexpected structure {k}"),
            }
            i += t[i + 1] as usize;
        }
        assert_eq!(i, t.len());
        assert_eq!(clusters.len(), 2);
        assert_eq!(caches.len(), 2 + 6 * 2); // one L2 per cluster, L1d and L1i per core
        let expected: Vec<(u32, u32)> = (0..6).map(|c| (c, clusters[c as usize / 4])).collect();
        assert_eq!(leaves, expected);
    }

    #[test]
    fn ssdt_declares_one_processor_device_per_cpu() {
        for cpus in [1, 4, 16, 64, boot::MAX_CPUS] {
            let t = cpu_ssdt(cpus, None);
            let count = t.windows(8).filter(|w| w == b"ACPI0007").count();
            assert_eq!(count, cpus as usize);
        }
    }

    #[test]
    fn cpc_has_a_performance_limited_register() {
        let mut register = Vec::new();
        aml_register(&mut register, 32, CPC_LIMITED);
        let package = cpc(0, Speeds { highest: 3400, nominal: 2200 });
        assert!(package.windows(register.len()).any(|w| w == register));
    }

    /// The reference compiler reads the package back with every register where it is said to be.
    #[test]
    fn iasl_reads_cpc() {
        if std::process::Command::new("iasl").arg("-v").output().is_err() {
            eprintln!("iasl not installed; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("notvm-cpc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = cpu_ssdt(boot::MAX_CPUS, Some(Speeds { highest: 3400, nominal: 2200 }));
        std::fs::write(dir.join("cpu.dat"), &t).unwrap();
        let out = std::process::Command::new("iasl").arg("-d").arg(dir.join("cpu.dat")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let asl = std::fs::read_to_string(dir.join("cpu.dsl")).unwrap();
        assert_eq!(asl.matches("Name (_CPC, Package (0x17)").count(), boot::MAX_CPUS as usize);
        // The disassembler shows the register descriptors as plain buffers, its own compiler's too.
        for address in [CPC_COUNTERS, CPC_COUNTERS + 24, CPC_DESIRED + 4] {
            assert!(t.windows(8).any(|w| w == address.to_le_bytes()), "{address:#x}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_virtualization_strings() {
        let text = String::from_utf8_lossy(&blob()).to_lowercase();
        for bad in ["qemu", "bochs", "vmware", "virt", "kvm", "xen", "notvm"] {
            assert!(!text.contains(bad), "found {bad}");
        }
    }

    /// Disassemble every table with the reference compiler when it is installed.
    #[test]
    fn iasl_accepts_all_tables() {
        if std::process::Command::new("iasl").arg("-v").output().is_err() {
            eprintln!("iasl not installed; skipping");
            return;
        }
        let b = build(&AcpiConfig { cpus: 32, base: BASE });
        let dir = std::env::temp_dir().join(format!("notvm-acpi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let xsdt = table_at(&b, u64::from_le_bytes(b[24..32].try_into().unwrap()));
        let mut addrs: Vec<u64> = xsdt[36..].chunks(8).map(|e| u64::from_le_bytes(e.try_into().unwrap())).collect();
        let fadt = table_at(&b, addrs[0]);
        addrs.push(u64::from_le_bytes(fadt[140..148].try_into().unwrap()));
        for a in addrs {
            let t = table_at(&b, a);
            let name = String::from_utf8(t[0..4].to_vec()).unwrap();
            let path = dir.join(format!("{name}.dat"));
            std::fs::write(&path, t).unwrap();
            let out = std::process::Command::new("iasl").arg("-d").arg(&path).output().unwrap();
            let log = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name}: {log}");
            assert!(!log.contains("Error"), "{name}: {log}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn from_1_1_a_machine_with_an_identity_has_the_power_table() {
        let mut p = crate::smbios::HardwareProfile::default();
        p.personalize(9);
        let count = |p: &crate::smbios::HardwareProfile| {
            tables_for(4, false, p).iter().filter(|t| t.windows(4).any(|w| w == b"_BIX")).count()
        };
        p.set_hardware(crate::hardware::V1_0);
        assert_eq!(count(&p), 0);
        p.set_hardware(crate::hardware::V1_1);
        assert_eq!(count(&p), 1);
    }

    #[test]
    fn a_machine_with_an_identity_has_a_57_wh_battery_and_the_others_keep_theirs() {
        let dsdt = |p: &crate::smbios::HardwareProfile| {
            tables_for(4, false, p).into_iter().find(|t| t.starts_with(b"DSDT")).unwrap()
        };
        let plain = crate::smbios::HardwareProfile::default();
        assert_eq!(dsdt(&plain), finish(DSDT_AML.to_vec()));
        let mut own = plain.clone();
        own.personalize(9);
        own.set_hardware(crate::hardware::V1_0);
        let own_dsdt = dsdt(&own);
        assert_eq!(&own_dsdt[10..16], &dsdt(&plain)[10..16], "the same OEM ID");
        assert_eq!(own_dsdt.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0);
        assert!(own_dsdt.windows(7).any(|w| w == b"02DL029"));
    }
}
