//! ACPI table generator (ACPI 6.3, hardware-reduced, ARM64 GICv3).
//!
//! Builds RSDP, XSDT, FADT, MADT, GTDT, MCFG, SPCR and a precompiled DSDT into a single blob whose internal
//! pointers assume it is loaded at `base`. The DSDT comes from `acpi/dsdt.asl` (compiled with `iasl`).
use crate::boot;

const DSDT_AML: &[u8] = include_bytes!("../acpi/dsdt.aml");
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
    // Flags: HW_REDUCED_ACPI (bit 20) | LOW_POWER_S0_IDLE_CAPABLE (bit 21).
    t[112..116].copy_from_slice(&((1u32 << 20) | (1 << 21)).to_le_bytes());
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
        t.extend_from_slice(&(i as u64).to_le_bytes()); // MPIDR
        t.extend_from_slice(&[0, 0, 0, 0]); // efficiency class + reserved
    }
    t.extend_from_slice(&[0x0c, 24, 0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes()); // GIC ID
    t.extend_from_slice(&boot::GIC_DIST_BASE.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes()); // system vector base
    t.extend_from_slice(&[3, 0, 0, 0]); // GICv3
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

fn dsdt() -> Vec<u8> {
    finish(DSDT_AML.to_vec())
}

fn align8(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(8) {
        v.push(0);
    }
}

/// The individual tables (FADT, MADT, GTDT, MCFG, SPCR, DSDT) without RSDP/XSDT, for firmware that installs them
/// through the ACPI table protocol (which rebuilds the XSDT and patches the FADT's DSDT pointer itself).
pub fn tables(cpus: u32) -> Vec<Vec<u8>> {
    vec![fadt(0), madt(cpus), gtdt(), mcfg(), spcr(), dsdt()]
}

/// Build the complete table set. Returns the blob and the guest-physical address of the RSDP inside it
/// (always `cfg.base`).
pub fn build(cfg: &AcpiConfig) -> Vec<u8> {
    // Layout: RSDP (36) | XSDT | FADT | MADT | GTDT | MCFG | SPCR | DSDT, each 8-byte aligned.
    let bodies = [madt(cfg.cpus), gtdt(), mcfg(), spcr()];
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
        assert_eq!(sigs, ["FACP", "APIC", "GTDT", "MCFG", "SPCR"]);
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
        let (mut giccs, mut gicd, mut gicr) = (0, 0, 0);
        while i < madt.len() {
            match madt[i] {
                0x0b => giccs += 1,
                0x0c => gicd += 1,
                0x0e => gicr += 1,
                t => panic!("unexpected type {t}"),
            }
            i += madt[i + 1] as usize;
        }
        assert_eq!((giccs, gicd, gicr), (4, 1, 1));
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
        let b = blob();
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
}
