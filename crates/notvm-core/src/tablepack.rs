//! The "table pack": ACPI tables and SMBIOS data handed from the VMM to the guest firmware.
//!
//! The VMM writes the pack into guest RAM and advertises its address in the device tree
//! (`notvm-tables`, compatible `notvm,tables`). The firmware driver in `firmware/NotvmPkg/Drivers/NotvmTablesDxe`
//! installs the ACPI tables and publishes the SMBIOS 3 entry point. This replaces QEMU's fw_cfg.
//!
//! Layout (all integers little-endian):
//! ```text
//! 0x00  "NVTB"        magic
//! 0x04  u32 version   1
//! 0x08  u32 count     number of entries
//! 0x0c  u32 size      total size of the pack
//! 0x10  count x { u32 kind, u32 offset, u32 length }   (offsets from the start of the pack)
//! ...   payloads, each 8-byte aligned
//! ```
//! Kinds: `1` = one ACPI table; `2` = SMBIOS 3 entry point (24 bytes) immediately followed by the structure
//! table, which the entry point addresses absolutely.
use crate::smbios::{self, HardwareProfile};

pub const MAGIC: &[u8; 4] = b"NVTB";
pub const VERSION: u32 = 1;
pub const KIND_ACPI: u32 = 1;
pub const KIND_SMBIOS3: u32 = 2;

fn align8(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(8) {
        v.push(0);
    }
}

/// Build a pack that will live at guest-physical address `base`.
pub fn build(acpi: &[Vec<u8>], profile: &HardwareProfile, base: u64) -> Vec<u8> {
    let count = acpi.len() + 1;
    let mut offsets = Vec::new();
    let mut off = 16 + 12 * count;
    off = off.div_ceil(8) * 8;
    for t in acpi {
        offsets.push(off);
        off += t.len().div_ceil(8) * 8;
    }
    let smbios_off = off;
    let (entry, table) = smbios::build(profile, base + (smbios_off + 24) as u64);
    assert_eq!(entry.len(), 24, "SMBIOS 3 entry point is 24 bytes");

    let mut pack = Vec::new();
    pack.extend_from_slice(MAGIC);
    pack.extend_from_slice(&VERSION.to_le_bytes());
    pack.extend_from_slice(&(count as u32).to_le_bytes());
    pack.extend_from_slice(&0u32.to_le_bytes()); // size, patched below
    for (t, o) in acpi.iter().zip(&offsets) {
        for v in [KIND_ACPI, *o as u32, t.len() as u32] {
            pack.extend_from_slice(&v.to_le_bytes());
        }
    }
    for v in [KIND_SMBIOS3, smbios_off as u32, (entry.len() + table.len()) as u32] {
        pack.extend_from_slice(&v.to_le_bytes());
    }
    for (t, o) in acpi.iter().zip(&offsets) {
        align8(&mut pack);
        assert_eq!(pack.len(), *o);
        pack.extend_from_slice(t);
    }
    align8(&mut pack);
    assert_eq!(pack.len(), smbios_off);
    pack.extend_from_slice(&entry);
    pack.extend_from_slice(&table);
    align8(&mut pack);
    let total = pack.len() as u32;
    pack[12..16].copy_from_slice(&total.to_le_bytes());
    pack
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acpi;

    const BASE: u64 = 0x8_0900_0000;

    fn pack() -> Vec<u8> {
        build(&acpi::tables(4), &HardwareProfile::default(), BASE)
    }

    fn u32_at(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    #[test]
    fn header_is_self_consistent() {
        let p = pack();
        assert_eq!(&p[0..4], MAGIC);
        assert_eq!(u32_at(&p, 4), VERSION);
        assert_eq!(u32_at(&p, 8), 7); // six ACPI tables + SMBIOS
        assert_eq!(u32_at(&p, 12) as usize, p.len());
        assert_eq!(p.len() % 8, 0);
    }

    #[test]
    fn entries_stay_inside_the_pack_and_are_aligned() {
        let p = pack();
        for i in 0..u32_at(&p, 8) as usize {
            let (kind, off, len) = (u32_at(&p, 16 + 12 * i), u32_at(&p, 20 + 12 * i), u32_at(&p, 24 + 12 * i));
            assert!(kind == KIND_ACPI || kind == KIND_SMBIOS3);
            assert_eq!(off % 8, 0);
            assert!((off + len) as usize <= p.len());
        }
    }

    #[test]
    fn acpi_entries_carry_valid_tables() {
        let p = pack();
        let sigs: Vec<&[u8]> = (0..6)
            .map(|i| {
                let off = u32_at(&p, 20 + 12 * i) as usize;
                let len = u32_at(&p, 24 + 12 * i) as usize;
                let t = &p[off..off + len];
                assert_eq!(u32_at(t, 4) as usize, len, "length field matches entry");
                assert_eq!(t.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0, "checksum");
                &t[0..4]
            })
            .collect();
        assert_eq!(sigs, [&b"FACP"[..], b"APIC", b"GTDT", b"MCFG", b"SPCR", b"DSDT"]);
    }

    #[test]
    fn smbios_entry_addresses_its_table_inside_the_pack() {
        let p = pack();
        let off = u32_at(&p, 20 + 12 * 6) as usize;
        let len = u32_at(&p, 24 + 12 * 6) as usize;
        let e = &p[off..off + 24];
        assert_eq!(&e[0..5], b"_SM3_");
        let table_len = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        let table_addr = u64::from_le_bytes(e[16..24].try_into().unwrap());
        assert_eq!(table_addr, BASE + (off + 24) as u64);
        assert_eq!(24 + table_len, len);
    }
}
