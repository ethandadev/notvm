//! Profiles of real Arm laptops.
//!
//! A machine's names (SMBIOS, ACPI's OEM IDs, the battery, the processor's name) are normally an Intel ThinkPad's,
//! whatever processor the Mac gives it. These entries are laptops that really have an Arm processor, so that the
//! names agree with the processor's: a Snapdragon X laptop claims to be a Qualcomm Oryon part, and with `--midr
//! profile` the guest's `MIDR_EL1` says so too.
//!
//! Every value says where it comes from in [docs/stealth.md](../../../docs/stealth.md) ("ARM laptop profiles"); a
//! value nothing public supports is the least specific one that still reads as that maker's. A profile is chosen with
//! `preset = "<id>"` in a `--profile` file and changes nothing else about a machine that does not choose one.
//! What stays the Mac's whatever the entry says is listed there as well.

use crate::smbios::HardwareProfile;

/// `MIDR_EL1` of the Apple core every machine presents (implementer 0x61, part 0x039: M2 Max "Avalanche").
pub const APPLE_MIDR: u64 = 0x610f_0390;

/// Qualcomm's implementer code and the Oryon part number, from Linux's `arch/arm64/include/asm/cputype.h`:
/// `ARM_CPU_IMP_QCOM` is 0x51 and `QCOM_CPU_PART_ORYON_X1` is 0x001. The variant (1) and revision (0) are the ones
/// `lscpu` shows on Snapdragon X machines (r1p0), the one value here that the header does not give.
pub const ORYON_MIDR: u64 = 0x511f_0010;

/// How a maker's serial numbers look, so that a machine made for a profile does not carry a ThinkPad's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Serials {
    /// `PF` and six letters or digits, as ThinkPad serial numbers are written.
    Lenovo,
    /// A seven-character service tag of capitals and digits (Dell's own description of it).
    Dell,
    /// Twelve digits, one of the two forms Microsoft says a Surface serial number has.
    Surface,
}

#[derive(Debug)]
pub struct Battery {
    pub manufacturer: &'static str,
    pub serial: &'static str,
    pub technology: &'static str,
    /// Design and last full capacity in mWh, as `_BIF` reports them. They must be what `dsdt` carries.
    pub design_mwh: u32,
    pub full_mwh: u32,
}

#[derive(Debug)]
pub struct Laptop {
    /// What `preset = "..."` and the app's `Model` call it.
    pub id: &'static str,
    pub maker: &'static str,
    pub product_name: &'static str,
    pub product_version: &'static str,
    pub family: &'static str,
    pub sku: &'static str,
    pub board_product: &'static str,
    pub board_version: &'static str,
    pub bios_vendor: &'static str,
    pub bios_version: &'static str,
    pub bios_date: &'static str,
    /// SMBIOS type 4's manufacturer and version, and the part's name as its maker spells it (`soc`).
    pub cpu_manufacturer: &'static str,
    pub cpu_version: &'static str,
    pub soc: &'static str,
    pub cpu_max_mhz: u16,
    /// Cores of the real part.
    pub soc_cores: u32,
    /// What `MIDR_EL1` of the real part reads.
    pub midr: u64,
    /// What a new machine of this profile gets, before it is cut to what the Mac has.
    pub default_cpus: u32,
    pub default_mem_mib: u32,
    pub memory_mhz: u16,
    pub acpi_oem_id: &'static [u8; 6],
    pub acpi_oem_table_id: &'static [u8; 8],
    pub battery: Battery,
    /// The DSDT compiled with this battery (`scripts/build-dsdt.sh`).
    pub dsdt: &'static [u8],
    pub serials: Serials,
    /// The maker's PCI vendor ID, which its machines' devices carry as their subsystem vendor.
    pub pci_vendor: u16,
}

/// Qualcomm's PCI vendor ID, and what the devices of a machine of one of these laptops are (see
/// [`HardwareProfile::is_arm_hardware`]). The host bridge's is the ID a Snapdragon X laptop's PCIe root ports report.
/// Such a laptop's USB is part of the chip and not a PCI device, so its ID is one that no list of devices gives to
/// anything: a driver takes it by its class. The sound controller cannot say Qualcomm: Linux's driver takes HD Audio by
/// class from Intel, AMD, ATI and NVIDIA only, and the machine would have no sound.
pub const QUALCOMM: u16 = 0x17cb;
pub const PCI_HOST_BRIDGE: u16 = 0x0111;
pub const PCI_XHCI: u16 = 0x0115;

/// The OEM drive these laptops are given: Samsung's PM9B1, which a Surface Laptop 7 is sold with. This is the name
/// of its 512 GB model. The disk keeps the size the machine has.
const DRIVE_512: &str = "SAMSUNG MZVL4512HBLU-00B07";

pub static ALL: [Laptop; 3] = [
    Laptop {
        id: "surface-laptop-7",
        maker: "Microsoft Corporation",
        product_name: "Microsoft Surface Laptop, 7th Edition",
        product_version: "124I:00108T:000M:0000000F:0B:10C:10M:02D:03U:07T:2R:21S:0A:0",
        family: "Surface",
        sku: "Surface_Laptop_7th_Edition_2036",
        board_product: "Microsoft Surface Laptop, 7th Edition",
        board_version: "",
        bios_vendor: "Microsoft Corporation",
        bios_version: "175.327.235",
        bios_date: "06/24/2026",
        cpu_manufacturer: "Qualcomm Technologies Inc",
        cpu_version: "Snapdragon(R) X Plus - X1P64100 - Qualcomm(R) Oryon(TM) CPU",
        soc: "X1P64100",
        cpu_max_mhz: 3400,
        soc_cores: 10,
        midr: ORYON_MIDR,
        default_cpus: 10,
        default_mem_mib: 16 << 10,
        memory_mhz: 8448,
        acpi_oem_id: b"MSFT  ",
        acpi_oem_table_id: b"SURFACE ",
        battery: Battery {
            manufacturer: "Microsoft",
            serial: "0001",
            technology: "Li-ion",
            design_mwh: 54000,
            full_mwh: 52380,
        },
        dsdt: include_bytes!("../acpi/dsdt-surface-laptop-7.aml"),
        serials: Serials::Surface,
        pci_vendor: 0x1414,
    },
    Laptop {
        id: "thinkpad-t14s-gen-6",
        maker: "LENOVO",
        product_name: "21N1CTO1WW",
        product_version: "ThinkPad T14s Gen 6",
        family: "ThinkPad T14s Gen 6",
        sku: "LENOVO_MT_21N1_BU_Think_FM_ThinkPad T14s Gen 6",
        board_product: "21N1CTO1WW",
        board_version: "SDK0T76574 WIN",
        bios_vendor: "LENOVO",
        bios_version: "N42ET85W (2.15 )",
        bios_date: "11/22/2024",
        cpu_manufacturer: "Qualcomm Technologies Inc",
        cpu_version: "Snapdragon(R) X Elite - X1E78100 - Qualcomm(R) Oryon(TM) CPU",
        soc: "X1E78100",
        cpu_max_mhz: 3417,
        soc_cores: 12,
        midr: ORYON_MIDR,
        default_cpus: 12,
        default_mem_mib: 32 << 10,
        memory_mhz: 8448,
        acpi_oem_id: b"LENOVO",
        acpi_oem_table_id: b"TP-N42  ",
        battery: Battery {
            manufacturer: "LGC",
            serial: "0001",
            technology: "Li-ion",
            design_mwh: 58000,
            full_mwh: 56260,
        },
        dsdt: include_bytes!("../acpi/dsdt-thinkpad-t14s-gen-6.aml"),
        serials: Serials::Lenovo,
        pci_vendor: 0x17aa,
    },
    Laptop {
        id: "dell-xps-13-9345",
        maker: "Dell Inc.",
        product_name: "XPS 13 9345",
        product_version: "",
        family: "XPS",
        sku: "",
        board_product: "XPS 13 9345",
        board_version: "",
        bios_vendor: "Dell Inc.",
        bios_version: "2.12.0",
        bios_date: "04/23/2026",
        cpu_manufacturer: "Qualcomm Technologies Inc",
        cpu_version: "Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Oryon(TM) CPU",
        soc: "X1E80100",
        cpu_max_mhz: 3417,
        soc_cores: 12,
        midr: ORYON_MIDR,
        default_cpus: 12,
        default_mem_mib: 16 << 10,
        memory_mhz: 8448,
        acpi_oem_id: b"DELL  ",
        acpi_oem_table_id: b"XPS9345 ",
        battery: Battery {
            manufacturer: "DELL",
            serial: "0001",
            technology: "Li-ion",
            design_mwh: 55000,
            full_mwh: 53350,
        },
        dsdt: include_bytes!("../acpi/dsdt-xps-13-9345.aml"),
        serials: Serials::Dell,
        pci_vendor: 0x1028,
    },
];

pub fn by_id(id: &str) -> Option<&'static Laptop> {
    ALL.iter().find(|l| l.id == id)
}

/// Who an implementer code in `MIDR_EL1` is, as Linux's `cputype.h` names them.
pub fn implementer_name(midr: u64) -> Option<&'static str> {
    match (midr >> 24) as u8 {
        0x51 => Some("Qualcomm"),
        0x61 => Some("Apple"),
        _ => None,
    }
}

impl Serials {
    /// A serial number of this maker's shape, the same for the same seed.
    pub fn draw(self, seed: u64) -> String {
        let mut draw = crate::smbios::Draw(seed ^ 0x6c61_7074_6f70);
        let caps = b"0123456789ABCDEFGHJKLMNPRSTUVWXYZ";
        match self {
            Serials::Lenovo => format!("PF{}", draw.of(caps, 6)),
            Serials::Dell => draw.of(caps, 7),
            Serials::Surface => draw.of(b"0123456789", 12),
        }
    }

    pub fn fits(self, serial: &str) -> bool {
        let all = |ok: fn(char) -> bool| serial.chars().all(ok);
        match self {
            Serials::Lenovo => serial.len() == 8 && serial.starts_with("PF") && all(|c| c.is_ascii_alphanumeric()),
            Serials::Dell => serial.len() == 7 && all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
            Serials::Surface => serial.len() == 12 && all(|c| c.is_ascii_digit()),
        }
    }
}

impl HardwareProfile {
    /// Take this laptop's names. Serial numbers come out in its maker's shape from the machine's seed.
    pub fn apply_laptop(&mut self, l: &'static Laptop) {
        self.laptop = Some(l);
        self.system_manufacturer = l.maker.into();
        self.product_name = l.product_name.into();
        self.product_version = l.product_version.into();
        self.family = l.family.into();
        self.sku = l.sku.into();
        self.board_product = l.board_product.into();
        self.board_version = l.board_version.into();
        self.bios_vendor = l.bios_vendor.into();
        self.bios_version = l.bios_version.into();
        self.bios_date = l.bios_date.into();
        self.cpu_manufacturer = l.cpu_manufacturer.into();
        self.cpu_version = l.cpu_version.into();
        self.cpu_max_mhz = l.cpu_max_mhz;
        self.cpu_cores = l.soc_cores as u8;
        self.ram_bytes = (l.default_mem_mib as u64) << 20;
        // LPDDR5, soldered next to the processor ("row of chips"), at the speed the part's memory runs at.
        self.memory_type = 0x23;
        self.memory_form = 0x0b;
        self.memory_mhz = l.memory_mhz;
        self.memory_mv = 1050;
        // Soldered: no socket to upgrade, and a notebook has no height in rack units.
        self.cpu_upgrade = 0x06;
        self.chassis_height = 0;
        // Not any maker's part number: nothing public gives the chips a laptop of these has.
        self.dimm_manufacturer = "Not Specified".into();
        self.dimm_part = "Not Specified".into();
        let serial = l.serials.draw(self.seed.unwrap_or(0));
        self.serial_number = serial.clone();
        self.chassis_serial = serial.clone();
        // A ThinkPad's board has a serial of its own, as `personalize` drew it; the others' do not look like theirs.
        if l.serials != Serials::Lenovo {
            self.board_serial = serial;
        }
        if self.is_arm_hardware() {
            let mut draw = crate::smbios::Draw(self.seed.unwrap_or(0) ^ 0x0064_7269_7665);
            self.disk_serial = format!("S65DNE0R{}", draw.of(b"0123456789", 6));
            self.use_oem_drive();
        }
    }

    /// Whether the machine is one of an Arm laptop whose devices are that laptop's too, as far as they can be: the
    /// drive, the PCI IDs, and the network on USB. Only with [`crate::hardware::V1_2`].
    pub fn is_arm_hardware(&self) -> bool {
        self.laptop.is_some() && self.has_own_hardware() && self.hardware >= crate::hardware::V1_2
    }

    /// In place of the retail drive every other machine has, by the name notvm or the app gave it for its size, the OEM
    /// drive of that size. A name of any other kind stays.
    pub(crate) fn use_oem_drive(&mut self) {
        if !self.is_arm_hardware() {
            return;
        }
        let oem = match self.disk_model.strip_prefix("Samsung SSD 970 EVO Plus ") {
            Some("250GB") => "SAMSUNG MZVL4256HBJD-00B07",
            Some("500GB") => DRIVE_512,
            Some("1TB") => "SAMSUNG MZVL41T0HBLB-00B07",
            _ => return,
        };
        self.disk_model = oem.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smbios;

    fn strings(table: &[u8]) -> Vec<(u8, Vec<String>)> {
        let mut i = 0;
        let mut out = Vec::new();
        while i < table.len() {
            let (ty, len) = (table[i], table[i + 1] as usize);
            let mut j = i + len;
            let mut strs = Vec::new();
            while table[j] != 0 {
                let end = j + table[j..].iter().position(|b| *b == 0).unwrap();
                strs.push(String::from_utf8(table[j..end].to_vec()).unwrap());
                j = end + 1;
            }
            i = j + 1 + usize::from(strs.is_empty());
            out.push((ty, strs));
            if ty == 127 {
                break;
            }
        }
        out
    }

    fn profile(l: &'static Laptop) -> HardwareProfile {
        let mut p = HardwareProfile::default();
        p.personalize(7);
        p.apply_laptop(l);
        p
    }

    /// The part's name, the core count, the maker's name for it and the MIDR must all be the same processor.
    #[test]
    fn the_processor_is_one_processor_everywhere() {
        for l in &ALL {
            let who = implementer_name(l.midr).expect(l.id);
            assert!(l.cpu_manufacturer.contains(who), "{}: MIDR says {who}, SMBIOS says {}", l.id, l.cpu_manufacturer);
            assert!(!l.cpu_version.contains("Apple") && l.cpu_manufacturer != "Apple", "{}", l.id);
            assert!(l.cpu_version.contains(l.soc), "{}: {} is not in {}", l.id, l.soc, l.cpu_version);
            assert!(l.cpu_version.contains("Oryon"), "{}", l.id);
            // Oryon's part number, from cputype.h (QCOM_CPU_PART_ORYON_X1).
            assert_eq!((l.midr >> 4) & 0xfff, 0x001, "{}", l.id);
            assert_eq!(l.midr >> 24, 0x51, "{}", l.id);
            assert_eq!((l.midr >> 16) & 0xf, 0xf, "{}: architecture field is 'see ID registers'", l.id);
            assert_eq!(l.midr >> 32, 0, "{}", l.id);
            // X Elite parts have 12 cores, X Plus 10, and the name says which.
            let cores = if l.cpu_version.contains(" Elite ") { 12 } else { 10 };
            assert_eq!(l.soc_cores, cores, "{}", l.id);
            assert!(l.default_cpus >= 4 && l.default_cpus <= l.soc_cores, "{}", l.id);
            assert!((3000..=4300).contains(&l.cpu_max_mhz), "{}", l.id);
        }
    }

    #[test]
    fn the_names_belong_to_one_maker() {
        for l in &ALL {
            let key = match l.maker {
                "Microsoft Corporation" => "MSFT",
                "LENOVO" => "LENOVO",
                "Dell Inc." => "DELL",
                other => panic!("{other}"),
            };
            assert_eq!(std::str::from_utf8(l.acpi_oem_id).unwrap().trim(), key, "{}", l.id);
            assert_eq!(l.bios_vendor, l.maker, "{}", l.id);
            assert!(l.board_product.contains(l.product_name) || l.product_name.contains(l.board_product), "{}", l.id);
            assert!(l.battery.manufacturer.len() >= 3 && l.battery.serial.len() >= 3, "{}", l.id);
            // A battery of 40 to 75 Wh that holds somewhat less than it was made for, as a used one does.
            let b = &l.battery;
            assert!((40_000..=75_000).contains(&b.design_mwh), "{}", l.id);
            assert!(b.full_mwh < b.design_mwh && b.full_mwh * 100 >= b.design_mwh * 90, "{}", l.id);
            assert!(l.default_mem_mib >= 8 << 10 && l.default_mem_mib.is_power_of_two(), "{}", l.id);
            assert_eq!(l.bios_date.len(), 10, "{}", l.id);
            if l.maker == "LENOVO" {
                // Lenovo's own pattern: the machine type in the SKU, the name in family and version.
                assert!(l.sku.ends_with(l.product_version) && l.family == l.product_version, "{}", l.id);
                assert_eq!(&l.acpi_oem_table_id[..3], b"TP-", "{}", l.id);
                assert!(
                    l.bios_version.starts_with(std::str::from_utf8(&l.acpi_oem_table_id[3..6]).unwrap()),
                    "{}",
                    l.id
                );
            }
        }
    }

    /// The battery the DSDT reports is the one the entry says, to the byte.
    #[test]
    fn the_dsdt_carries_the_entrys_battery() {
        for l in &ALL {
            let find = |needle: &[u8]| l.dsdt.windows(needle.len()).any(|w| w == needle);
            let b = &l.battery;
            for s in ["BAT0", b.serial, b.manufacturer, b.technology] {
                assert!(find(format!("{s}\0").as_bytes()), "{}: {s} is not in its DSDT", l.id);
            }
            // The numbers follow the macro's order: a word is 0x0b, a dword 0x0c, preceded by the opcode.
            let dword = |v: u32| [&[0x0c][..], &v.to_le_bytes()].concat();
            let word_or_dword =
                |v: u32| if v <= 0xffff { [&[0x0b][..], &(v as u16).to_le_bytes()].concat() } else { dword(v) };
            assert!(find(&word_or_dword(b.design_mwh)), "{}", l.id);
            // `_BIF` starts with the power unit: Zero is mWh, which is what a profile's numbers are.
            assert!(find(&[&[0x00][..], &word_or_dword(b.design_mwh)].concat()), "{}: power unit", l.id);
            assert!(find(&word_or_dword(b.full_mwh)), "{}", l.id);
            assert_eq!(&l.dsdt[..4], b"DSDT");
            // Another entry's numbers are not in it.
            for other in ALL.iter().filter(|o| o.id != l.id) {
                assert!(!find(&word_or_dword(other.battery.design_mwh)), "{} has {}'s", l.id, other.id);
            }
        }
        let usual = include_bytes!("../acpi/dsdt.aml");
        assert!(usual.windows(4).any(|w| w == b"LGC\0"));
    }

    #[test]
    fn serial_numbers_have_the_makers_shape() {
        for l in &ALL {
            for seed in [0, 1, 99, u64::MAX] {
                let s = l.serials.draw(seed);
                assert!(l.serials.fits(&s), "{}: {s}", l.id);
                assert_eq!(s, l.serials.draw(seed));
            }
            assert_ne!(l.serials.draw(1), l.serials.draw(2));
            let p = profile(l);
            assert!(l.serials.fits(&p.serial_number) && p.chassis_serial == p.serial_number, "{}", l.id);
        }
    }

    #[test]
    fn smbios_of_a_profile_says_what_the_entry_says() {
        for l in &ALL {
            let p = profile(l).with_cores(l.default_cpus);
            let (_, table) = smbios::build(&p, 0);
            let s = strings(&table);
            let of = |ty: u8| s.iter().find(|x| x.0 == ty).unwrap().1.clone();
            let flat = s.iter().flat_map(|x| x.1.clone()).collect::<Vec<_>>().join("|");
            assert_eq!(of(0)[..2], [l.bios_vendor, l.bios_version], "{}", l.id);
            assert_eq!(of(1)[..2], [l.maker, l.product_name], "{}", l.id);
            assert!(of(1).contains(&l.family.to_string()), "{}", l.id);
            assert_eq!(of(2)[..2], [l.maker, l.board_product], "{}", l.id);
            assert_eq!(of(3)[0], l.maker, "{}", l.id);
            assert_eq!(of(4), ["SOC", l.cpu_manufacturer, l.cpu_version], "{}", l.id);
            assert_eq!(of(17)[2], "Not Specified", "{}", l.id);
            assert!(!flat.contains("Apple"), "{}: {flat}", l.id);
            if l.maker == "LENOVO" {
                assert!(!flat.contains("X1 Carbon"), "{}", l.id);
            } else {
                assert!(!flat.contains("LENOVO") && !flat.contains("ThinkPad"), "{}: {flat}", l.id);
                // Type 2's version used to be Lenovo's board revision for every maker.
                assert!(!flat.contains("SDK0T"), "{}", l.id);
            }
            // The processor structure: core count, max speed.
            let mut i = 0;
            while table[i] != 4 {
                let mut j = i + table[i + 1] as usize;
                while !(table[j] == 0 && table[j + 1] == 0) {
                    j += 1;
                }
                i = j + 2;
            }
            let t = &table[i..];
            assert_eq!(u16::from_le_bytes([t[0x14], t[0x15]]), l.cpu_max_mhz);
            assert_eq!(t[0x23] as u32, l.default_cpus);
            assert_eq!(t[0x19], 0x06, "no socket: the processor is soldered");
        }
    }

    #[test]
    fn memory_follows_the_machine() {
        for l in &ALL {
            let mut p = profile(l);
            assert_eq!(p.ram_bytes, (l.default_mem_mib as u64) << 20);
            for gib in [4u64, 16, 32, 64] {
                p.ram_bytes = gib << 30;
                let (_, table) = smbios::build(&p, 0);
                let mut i = 0;
                while table[i] != 17 {
                    let mut j = i + table[i + 1] as usize;
                    while !(table[j] == 0 && table[j + 1] == 0) {
                        j += 1;
                    }
                    i = j + 2;
                }
                let t = &table[i..];
                let size = u16::from_le_bytes([t[0x0c], t[0x0d]]);
                let extended = u32::from_le_bytes([t[0x1c], t[0x1d], t[0x1e], t[0x1f]]);
                if gib << 10 < 0x7fff {
                    assert_eq!((size as u64, extended), (gib << 10, 0));
                } else {
                    assert_eq!((size, extended as u64), (0x7fff, gib << 10), "{}", l.id);
                }
                assert_eq!(t[0x12], 0x23, "LPDDR5");
                assert_eq!(u16::from_le_bytes([t[0x15], t[0x16]]), l.memory_mhz);
            }
        }
    }

    #[test]
    fn the_preset_key_is_the_same_as_applying_the_entry() {
        for l in &ALL {
            let mut a = HardwareProfile::default();
            a.personalize(3);
            a.apply_overrides(&format!("preset = \"{}\"", l.id)).unwrap();
            let mut b = HardwareProfile::default();
            b.personalize(3);
            b.apply_laptop(l);
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "{}", l.id);
            // Lines after it still count over it, whichever way round the file is written.
            let mut c = HardwareProfile::default();
            c.apply_overrides(&format!("product_name = \"Mine\"\npreset = \"{}\"", l.id)).unwrap();
            assert_eq!(c.product_name, "Mine");
        }
        assert!(HardwareProfile::default().apply_overrides("preset = \"nothing\"").is_err());
    }

    #[test]
    fn the_acpi_ids_reach_every_table() {
        for l in &ALL {
            let p = profile(l);
            let tables = crate::acpi::tables_for(4, true, &p);
            assert_eq!(tables.len(), 10);
            for t in &tables {
                assert_eq!(&t[10..16], l.acpi_oem_id, "{} {:?}", l.id, &t[..4]);
                assert_eq!(&t[16..24], l.acpi_oem_table_id, "{} {:?}", l.id, &t[..4]);
                assert_eq!(t.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0, "checksum of {:?}", &t[..4]);
                assert_eq!(u32::from_le_bytes(t[4..8].try_into().unwrap()) as usize, t.len());
            }
            let dsdt = tables.iter().find(|t| t.starts_with(b"DSDT")).unwrap();
            assert_eq!(&dsdt[36..], &l.dsdt[36..]);
        }
    }

    /// The app shows these names on the laptop's card and offers these sizes; they are written out again in Swift, so
    /// the two must not drift.
    #[test]
    fn the_app_lists_the_same_laptops() {
        let swift = include_str!("../../../app/Sources/Notvm/Identity.swift");
        for l in &ALL {
            let mut wanted = vec![l.id, l.maker, l.product_name, l.family, l.board_product, l.bios_vendor];
            wanted.extend([l.bios_version, l.bios_date]);
            for w in wanted {
                assert!(swift.contains(&format!("\"{w}\"")), "{}: {w:?} is not in Identity.swift", l.id);
            }
            let sizes = format!("cpus: {}, memoryGB: {}", l.default_cpus, l.default_mem_mib >> 10);
            assert!(swift.contains(&sizes), "{}: {sizes}", l.id);
        }
    }

    #[test]
    fn a_new_machine_of_a_laptop_has_that_laptops_devices_and_an_older_one_keeps_its_own() {
        use crate::hardware::{V0_9, V1_1, V1_2};
        let made = |l: &'static Laptop, revision, lines: &str| {
            let mut p = HardwareProfile::default();
            p.personalize(7);
            p.set_hardware(revision);
            p.apply_overrides(&format!("preset = \"{}\"\n{lines}", l.id)).unwrap();
            p
        };
        let usual = HardwareProfile::default();
        for l in &ALL {
            for old in [V0_9, V1_1] {
                let p = made(l, old, "");
                assert!(!p.is_arm_hardware(), "{}", l.id);
                assert_eq!((p.disk_model.as_str(), p.disk_bytes), (usual.disk_model.as_str(), usual.disk_bytes));
                let app = made(l, old, "disk_model = \"Samsung SSD 970 EVO Plus 1TB\"");
                assert_eq!(app.disk_model, "Samsung SSD 970 EVO Plus 1TB");
            }
            let p = made(l, V1_2, "");
            assert!(p.is_arm_hardware(), "{}", l.id);
            // The drive's size stays what the machine had: a disk that shrinks destroys what is on it.
            assert_eq!((p.disk_model.as_str(), p.disk_bytes), (DRIVE_512, usual.disk_bytes));
            assert!(p.disk_serial.starts_with("S65DNE0R") && p.disk_serial.len() == 14, "{}", p.disk_serial);
            // The app's line for a drive of another size, and a name somebody chose.
            let app = made(l, V1_2, "disk_model = \"Samsung SSD 970 EVO Plus 1TB\"\ndisk_bytes = 1000204886016");
            assert_eq!((app.disk_model.as_str(), app.disk_bytes), ("SAMSUNG MZVL41T0HBLB-00B07", 1_000_204_886_016));
            assert_eq!(made(l, V1_2, "disk_model = \"Mine\"").disk_model, "Mine");
            // A second file with only the preset, after the app's size.
            let mut second = app;
            second.apply_overrides(&format!("preset = \"{}\"", l.id)).unwrap();
            assert_eq!(second.disk_bytes, 1_000_204_886_016);
        }
        // No identity of its own, no laptop, or neither: nothing new.
        let mut p = HardwareProfile::default();
        p.set_hardware(V1_2);
        p.apply_laptop(&ALL[0]);
        assert!(!p.is_arm_hardware());
        let mut p = HardwareProfile::default();
        p.personalize(7);
        p.set_hardware(V1_2);
        p.apply_overrides("disk_model = \"Samsung SSD 970 EVO Plus 1TB\"").unwrap();
        assert_eq!(p.disk_model, "Samsung SSD 970 EVO Plus 1TB");
    }

    #[test]
    fn no_profile_means_the_usual_machine() {
        let p = HardwareProfile::default();
        assert!(p.laptop.is_none());
        assert_eq!(APPLE_MIDR, 0x610f_0390);
        assert_eq!(implementer_name(APPLE_MIDR), Some("Apple"));
        assert_eq!(crate::acpi::tables_for(4, true, &p), crate::acpi::tables(4, true));
    }
}
