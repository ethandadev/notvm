//! SMBIOS 3.x table generator.
//!
//! Produces the 64-bit entry point (`_SM3_`) followed by the structure table, ready to be placed in guest
//! memory for firmware to publish. Contents come from a [`HardwareProfile`] so that every identity string a
//! guest can read (DMI) stays consistent with the rest of the machine.

/// Identity of the machine as the guest sees it through DMI.
#[derive(Clone, Debug)]
pub struct HardwareProfile {
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub system_manufacturer: String,
    pub product_name: String,
    pub product_version: String,
    pub serial_number: String,
    pub sku: String,
    pub family: String,
    pub uuid: [u8; 16],
    pub board_product: String,
    pub board_serial: String,
    pub chassis_serial: String,
    pub cpu_manufacturer: String,
    pub cpu_version: String,
    pub cpu_max_mhz: u16,
    pub cpu_cores: u8,
    pub ram_bytes: u64,
    pub dimm_manufacturer: String,
    pub dimm_part: String,
    pub dimm_serial: String,
    pub disk_model: String,
    pub disk_serial: String,
    pub disk_bytes: u64,
    pub nic_mac: [u8; 6],
    /// Type 2's version. Empty is "not specified".
    pub board_version: String,
    /// Type 17's memory type (SMBIOS 7.18.2), form factor, speed in MT/s and voltage.
    pub memory_type: u8,
    pub memory_form: u8,
    pub memory_mhz: u16,
    pub memory_mv: u16,
    /// Type 4's upgrade (socket) byte and type 3's height in U, which a laptop of any kind leaves at "none" and 0.
    pub cpu_upgrade: u8,
    pub chassis_height: u8,
    /// The Arm laptop this machine passes for, if one was chosen (see [`crate::laptops`]). What a machine with none
    /// reports is exactly what it was before profiles existed.
    pub laptop: Option<&'static crate::laptops::Laptop>,
    /// What `personalize` was given, for what a profile draws afterwards.
    pub(crate) seed: Option<u64>,
    /// The hardware revision (see [`crate::hardware`]): what changed since v0.9.0 is shown only from the next one.
    pub hardware: u32,
}

impl Default for HardwareProfile {
    /// A believable laptop. Names are descriptive only; nothing here mentions virtualization. It must not be an
    /// Arm laptop: distributions recognise those by name and load drivers for hardware that is not here (Ubuntu
    /// hung at boot as a ThinkPad X13s).
    fn default() -> Self {
        HardwareProfile {
            bios_vendor: "LENOVO".into(),
            bios_version: "N3XET52W (1.27 )".into(),
            bios_date: "09/12/2025".into(),
            system_manufacturer: "LENOVO".into(),
            product_name: "21HMCTO1WW".into(),
            product_version: "ThinkPad X1 Carbon Gen 11".into(),
            serial_number: "PF3K7RQ2".into(),
            sku: "LENOVO_MT_21HM_BU_Think_FM_ThinkPad X1 Carbon Gen 11".into(),
            family: "ThinkPad X1 Carbon Gen 11".into(),
            uuid: [0x8a, 0x41, 0x2c, 0xe0, 0x5b, 0x17, 0x4d, 0x93, 0xa6, 0x0f, 0x71, 0xd2, 0x3c, 0x88, 0xb5, 0x1e],
            board_product: "21HMCTO1WW".into(),
            board_serial: "L1HF38S04LE".into(),
            chassis_serial: "PF3K7RQ2".into(),
            cpu_manufacturer: "Apple".into(),
            cpu_version: "Apple M2 Max".into(),
            cpu_max_mhz: 3490,
            cpu_cores: 4,
            ram_bytes: 2 << 30,
            dimm_manufacturer: "Samsung".into(),
            dimm_part: "K3KL8L80QM-MGCT".into(),
            dimm_serial: "4A1C9E07".into(),
            disk_model: "Samsung SSD 970 EVO Plus 500GB".into(),
            disk_serial: "S4EVNM0R603821J".into(),
            disk_bytes: 500_107_862_016,
            nic_mac: [0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e],
            board_version: "SDK0T76530 WIN".into(),
            memory_type: 0x1e,
            memory_form: 0x0d,
            memory_mhz: 4266,
            memory_mv: 1100,
            cpu_upgrade: 0x2b,
            chassis_height: 1,
            laptop: None,
            seed: None,
            hardware: crate::hardware::V0_9,
        }
    }
}

impl HardwareProfile {
    /// Give this machine serial numbers, a UUID and an adapter address of its own, the same ones for the same seed.
    /// Were they the same on every Mac, they would be the surest sign of what made them.
    pub fn personalize(&mut self, seed: u64) {
        self.seed = Some(seed);
        let mut draw = Draw(seed);
        self.serial_number = format!("PF{}", draw.of(b"0123456789ABCDEFGHJKLMNPRSTUVWXYZ", 6));
        self.chassis_serial = self.serial_number.clone();
        self.board_serial = format!("L1HF{}", draw.of(b"0123456789ABCDEFGHJKLMNPRSTUVWXYZ", 7));
        self.disk_serial = format!("S4EVNM0R{}J", draw.of(b"0123456789", 6));
        self.dimm_serial = draw.of(b"0123456789ABCDEF", 8);
        for half in self.uuid.chunks_mut(8) {
            half.copy_from_slice(&draw.next().to_le_bytes()[..half.len()]);
        }
        self.uuid[6] = self.uuid[6] & 0x0f | 0x40;
        self.uuid[8] = self.uuid[8] & 0x3f | 0x80;
        let own = draw.next().to_le_bytes();
        // TP-Link's, as the USB adapter says it is.
        self.nic_mac = [0x50, 0xc7, 0xbf, own[0], own[1], own[2]];
    }

    /// Show the hardware of this revision (see [`crate::hardware`]). Call it after [`HardwareProfile::personalize`]
    /// and before a laptop is applied. Revision [`crate::hardware::V0_9`], which a profile starts with, is what
    /// v0.9.0 showed to the byte.
    pub fn set_hardware(&mut self, revision: u32) {
        self.hardware = revision;
        // A laptop that was applied has its own memory and socket, which this does not touch.
        if self.has_own_hardware() && self.laptop.is_none() {
            // A current thin-and-light laptop's memory is LPDDR5 soldered next to the processor ("row of chips"), not
            // LPDDR4 in a SODIMM, which no laptop has; and its processor is not in a socket ("none").
            self.memory_type = 0x23;
            self.memory_form = 0x0b;
            self.memory_mhz = 6400;
            self.memory_mv = 1050;
            self.cpu_upgrade = 0x06;
        }
    }

    /// Whether the machine has an identity of its own and the hardware revision that describes it as a laptop: the
    /// SMBIOS caches, battery and boot status, the BIOS release, the battery in ACPI and the graphics' names.
    pub fn has_own_hardware(&self) -> bool {
        self.seed.is_some() && self.hardware >= crate::hardware::V1_0
    }

    /// What the machine's graphics are called, as a laptop of this kind's own driver names them: what the guest's
    /// OpenGL says its renderer is. Without one the host's own name (an Apple GPU's) is let through, as it always
    /// was for a machine that has run.
    pub fn gpu_renderer(&self) -> Option<&'static str> {
        if self.hardware < crate::hardware::V1_0 {
            return None;
        }
        match self.laptop {
            Some(l) if l.cpu_version.contains("X1E") => Some("Adreno X1-85"),
            Some(_) => Some("Adreno X1-45"),
            None if self.seed.is_some() => Some("Mesa Intel(R) Iris(R) Xe Graphics (RPL-P)"),
            None => None,
        }
    }

    /// The vendor and device ID, `vendor:device` in hexadecimal, the graphics report in Vulkan (`vendorID`, `deviceID`):
    /// Intel's for the display function the ThinkPad lists (8086:a7a1), Qualcomm's for the Arm laptops. None where
    /// [`HardwareProfile::gpu_renderer`] is.
    pub fn gpu_pci_id(&self) -> Option<&'static str> {
        self.gpu_renderer()?;
        match self.laptop {
            Some(_) => Some("5143:43052c01"),
            None if self.seed.is_some() => Some("8086:a7a1"),
            None => None,
        }
    }

    /// The same hardware with the machine's number of processors, which the guest sees for itself and would find
    /// SMBIOS to contradict.
    pub fn with_cores(&self, cores: u32) -> HardwareProfile {
        HardwareProfile { cpu_cores: cores.min(255) as u8, ..self.clone() }
    }

    /// Apply overrides from a simple `key = value` text file (`#` starts a comment). Unknown keys are errors
    /// so typos do not silently leave the default identity in place.
    pub fn apply_overrides(&mut self, text: &str) -> Result<(), String> {
        // A laptop profile first, wherever it is written, so that the lines of the file count over it.
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if let Some(("preset", id)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim().trim_matches('"'))) {
                let laptop = crate::laptops::by_id(id).ok_or(format!("line {}: no laptop profile {id:?}", n + 1))?;
                self.apply_laptop(laptop);
            }
        }
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (k, v) = line.split_once('=').ok_or(format!("line {}: expected key = value", n + 1))?;
            let (k, v) = (k.trim(), v.trim().trim_matches('"').to_string());
            let num = |v: &str| v.parse::<u64>().map_err(|_| format!("line {}: bad number {v:?}", n + 1));
            match k {
                "preset" => {}
                "board_version" => self.board_version = v,
                "bios_vendor" => self.bios_vendor = v,
                "bios_version" => self.bios_version = v,
                "bios_date" => self.bios_date = v,
                "manufacturer" => self.system_manufacturer = v,
                "product_name" => self.product_name = v,
                "product_version" => self.product_version = v,
                "serial_number" => self.serial_number = v,
                "sku" => self.sku = v,
                "family" => self.family = v,
                "board_product" => self.board_product = v,
                "board_serial" => self.board_serial = v,
                "chassis_serial" => self.chassis_serial = v,
                "cpu_version" => self.cpu_version = v,
                "cpu_max_mhz" => self.cpu_max_mhz = num(&v)? as u16,
                "dimm_manufacturer" => self.dimm_manufacturer = v,
                "dimm_part" => self.dimm_part = v,
                "dimm_serial" => self.dimm_serial = v,
                "disk_model" => self.disk_model = v,
                "disk_serial" => self.disk_serial = v,
                "disk_bytes" => self.disk_bytes = num(&v)?,
                "mac" => {
                    let p: Vec<u8> = v.split(':').filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
                    self.nic_mac = p.try_into().map_err(|_| format!("line {}: bad MAC {v:?}", n + 1))?;
                }
                "uuid" => {
                    let hex: String = v.chars().filter(|c| *c != '-').collect();
                    if hex.len() != 32 || !hex.is_ascii() {
                        return Err(format!("line {}: bad UUID {v:?}", n + 1));
                    }
                    for i in 0..16 {
                        self.uuid[i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
                            .map_err(|_| format!("line {}: bad UUID {v:?}", n + 1))?;
                    }
                }
                _ => return Err(format!("line {}: unknown key {k:?}", n + 1)),
            }
        }
        // The app names a machine's drive for its size in a line of its own, whatever the laptop.
        self.use_oem_drive();
        Ok(())
    }
}

/// Numbers from a seed (SplitMix64).
pub struct Draw(pub u64);

impl Draw {
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// So many of the characters in `set`.
    pub fn of(&mut self, set: &[u8], count: usize) -> String {
        (0..count).map(|_| set[(self.next() % set.len() as u64) as usize] as char).collect()
    }
}

/// The strings of one structure, numbered from 1 in the order they are first asked for. An empty one has no number.
#[derive(Default)]
struct Strings(Vec<String>);

impl Strings {
    fn of(&mut self, s: &str) -> u8 {
        if s.is_empty() {
            return 0;
        }
        self.0.push(s.to_string());
        self.0.len() as u8
    }

    fn list(&self) -> Vec<&str> {
        self.0.iter().map(String::as_str).collect()
    }
}

struct Table {
    out: Vec<u8>,
    handle: u16,
    max_struct: usize,
    count: u16,
}

impl Table {
    /// Append one structure: `body` is the formatted area after the 4-byte header; `strings` follow it.
    fn add(&mut self, ty: u8, body: &[u8], strings: &[&str]) -> u16 {
        let handle = self.handle;
        self.handle += 1;
        let start = self.out.len();
        self.out.push(ty);
        self.out.push(4 + body.len() as u8);
        self.out.extend_from_slice(&handle.to_le_bytes());
        self.out.extend_from_slice(body);
        if strings.is_empty() {
            self.out.extend_from_slice(&[0, 0]);
        } else {
            for s in strings {
                self.out.extend_from_slice(s.as_bytes());
                self.out.push(0);
            }
            self.out.push(0);
        }
        self.max_struct = self.max_struct.max(self.out.len() - start);
        self.count += 1;
        handle
    }
}

fn u16le(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}
fn u32le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// The `major.minor` in a BIOS version string such as `N3XET52W (1.27 )`.
fn release_of(version: &str) -> Option<(u8, u8)> {
    let inner = version.split('(').nth(1)?;
    let (major, rest) = inner.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.trim().parse().ok()?, minor.parse().ok()?))
}

/// Build the entry point and structure table. `table_addr` is where the table will live in guest memory.
/// Returns `(entry_point, table)`.
pub fn build(p: &HardwareProfile, table_addr: u64) -> (Vec<u8>, Vec<u8>) {
    let mut t = Table { out: Vec::new(), handle: 0x0100, max_struct: 0, count: 0 };

    // Type 0: BIOS information.
    let mut b = vec![1, 2]; // vendor, version strings
    b.extend_from_slice(&u16le(0xe000)); // start segment (unused on non-x86)
    b.push(3); // release date string
    b.push(0xff); // ROM size: see extended field
    b.extend_from_slice(&u64::to_le_bytes(0x0000_0000_0800_0990)); // characteristics: PCI, upgradeable, shadow, boot from CD, selectable boot
    b.extend_from_slice(&[0x03, 0x0c]); // ext char bytes: ACPI, USB legacy, UEFI spec
                                        // BIOS and EC release. A machine with an identity of its own says the release its version string does
                                        // ("N3XET52W (1.27 )" is 1.27); the ones that have run keep 1.50 as they were.
    let release = if p.has_own_hardware() { release_of(&p.bios_version) } else { None };
    let (major, minor) = release.unwrap_or((1, 50));
    b.extend_from_slice(&[major, minor, 1, 50]);
    b.extend_from_slice(&u16le(32)); // extended ROM size 32 MB
    t.add(0, &b, &[&p.bios_vendor, &p.bios_version, &p.bios_date]);

    // Type 1: system information. A string a profile leaves empty is "not specified": index 0, no string.
    let mut st = Strings::default();
    let mut b =
        vec![st.of(&p.system_manufacturer), st.of(&p.product_name), st.of(&p.product_version), st.of(&p.serial_number)];
    b.extend_from_slice(&p.uuid);
    b.push(0x06); // wake-up type: power switch
    b.extend_from_slice(&[st.of(&p.sku), st.of(&p.family)]);
    t.add(1, &b, &st.list());

    // Type 2: baseboard.
    let board_handle_chassis = t.handle + 1;
    // layout: manufacturer, product, version, serial, asset, features, location, chassis handle(2), type, contained count
    let mut st = Strings::default();
    let mut body = vec![st.of(&p.system_manufacturer), st.of(&p.board_product), st.of(&p.board_version)];
    body.extend_from_slice(&[st.of(&p.board_serial), 0, 0x09, 0]);
    body.extend_from_slice(&u16le(board_handle_chassis));
    body.push(0x0a); // board type: motherboard
    body.push(0); // no contained objects
    t.add(2, &body, &st.list());

    // Type 3: chassis (notebook).
    let mut body = vec![1, 0x0a, 2, 3, 0, 0x03, 0x03, 0x03, 0x02];
    body.extend_from_slice(&u32le(0)); // OEM-defined
    body.push(p.chassis_height); // height
    body.push(1); // power cords
    body.push(0); // contained elements
    body.push(0); // contained record length
    body.push(4); // SKU string
    t.add(3, &body, &[&p.system_manufacturer, "None", &p.chassis_serial, "Not Available"][..]);

    // Type 7: the caches (the sizes topology.rs tells the guest), for a machine with an identity of its own. Every
    // laptop's firmware lists them and Type 4 points at them.
    let (l1, l2) = if p.has_own_hardware() {
        use crate::topology::{L1D, L1I, L2};
        let mut cache = |name: &str, level: u16, c: &crate::topology::Cache, kind: u8, assoc: u8| {
            let kb = c.size >> 10;
            let mut body = vec![1];
            body.extend_from_slice(&u16le(0x0180 | (level - 1))); // enabled, write back, internal
            body.extend_from_slice(&u16le(kb as u16)); // maximum size, then installed size
            body.extend_from_slice(&u16le(kb as u16));
            body.extend_from_slice(&u16le(0x0002)); // supported SRAM type: unknown
            body.extend_from_slice(&u16le(0x0002)); // current SRAM type: unknown
            body.extend_from_slice(&[0, if level == 2 { 5 } else { 3 }, kind, assoc]); // speed, ECC, type, ways
            body.extend_from_slice(&u32le(kb));
            body.extend_from_slice(&u32le(kb));
            t.add(7, &body, &[name])
        };
        let l1 = cache("L1 Data Cache", 1, &L1D, 4, 7);
        cache("L1 Instruction Cache", 1, &L1I, 3, 2);
        (l1, cache("L2 Cache", 2, &L2, 5, 8))
    } else {
        (0xffff, 0xffff)
    };

    // Type 4: processor.
    let mut body = vec![1, 0x03, 0xfe]; // socket, central processor, family: see family 2
    body.push(2); // manufacturer
    body.extend_from_slice(&[0u8; 8]); // processor ID
    body.push(3); // version
    body.push(0x8b); // voltage
    body.extend_from_slice(&u16le(0)); // external clock
    body.extend_from_slice(&u16le(p.cpu_max_mhz));
    body.extend_from_slice(&u16le(p.cpu_max_mhz));
    body.push(0x41); // status: populated, enabled
    body.push(p.cpu_upgrade); // upgrade: 0x2b (a socket) unless a profile says none
    body.extend_from_slice(&u16le(l1)); // cache handles: L1, L2 and none for L3 (0xffff when there are none)
    body.extend_from_slice(&u16le(l2));
    body.extend_from_slice(&u16le(0xffff));
    body.push(0); // serial
    body.push(0); // asset
    body.push(0); // part
    body.push(p.cpu_cores);
    body.push(p.cpu_cores);
    body.push(p.cpu_cores);
    body.extend_from_slice(&u16le(0x0004)); // characteristics: 64-bit capable
    body.extend_from_slice(&u16le(0x0101)); // family 2: ARMv8
    body.extend_from_slice(&[p.cpu_cores, 0, p.cpu_cores, 0, p.cpu_cores, 0]); // 16-bit core/enabled/thread counts
    while body.len() + 4 < 0x30 {
        body.push(0);
    }
    t.add(4, &body, &["SOC", &p.cpu_manufacturer, &p.cpu_version]);

    // Type 16: physical memory array.
    let mem_array = t.handle;
    let mut body = vec![0x03, 0x03, 0x03]; // system board, use: system memory, ECC: none
    body.extend_from_slice(&u32le(0x8000_0000)); // maximum capacity: see extended
    body.extend_from_slice(&u16le(0xfffe)); // no error info
    body.extend_from_slice(&u16le(1)); // devices
    body.extend_from_slice(&u64::to_le_bytes(p.ram_bytes));
    t.add(16, &body, &[]);

    // Type 17: memory device.
    let mut body = Vec::new();
    body.extend_from_slice(&u16le(mem_array));
    body.extend_from_slice(&u16le(0xfffe));
    body.extend_from_slice(&u16le(64)); // total width
    body.extend_from_slice(&u16le(64)); // data width
                                        // Size in MB; from 32 GB the field says "see the extended size" (SMBIOS 7.18.5).
    let megabytes = p.ram_bytes >> 20;
    body.extend_from_slice(&u16le(if megabytes < 0x7fff { megabytes as u16 } else { 0x7fff }));
    body.push(p.memory_form); // SODIMM unless a profile has it soldered
    body.push(0);
    body.push(1); // device locator
    body.push(2); // bank locator
    body.push(p.memory_type); // 0x1e (LPDDR) unless a profile names a type
    body.extend_from_slice(&u16le(0x0080)); // type detail: synchronous
    body.extend_from_slice(&u16le(p.memory_mhz)); // speed
    body.push(3); // manufacturer
    body.push(4); // serial
    body.push(0); // asset
    body.push(5); // part number
    body.push(1); // attributes: rank
    body.extend_from_slice(&u32le(if megabytes < 0x7fff { 0 } else { megabytes as u32 })); // extended size
    body.extend_from_slice(&u16le(p.memory_mhz)); // configured speed
    body.extend_from_slice(&u16le(p.memory_mv)); // min voltage mV
    body.extend_from_slice(&u16le(p.memory_mv)); // max voltage mV
    body.extend_from_slice(&u16le(p.memory_mv)); // configured voltage mV
    t.add(17, &body, &["Controller0-ChannelA", "BANK 0", &p.dimm_manufacturer, &p.dimm_serial, &p.dimm_part]);

    // Type 19: memory array mapped address.
    let mut body = Vec::new();
    body.extend_from_slice(&u32le(0xffff_ffff));
    body.extend_from_slice(&u32le(0xffff_ffff));
    body.extend_from_slice(&u16le(mem_array));
    body.push(1);
    body.extend_from_slice(&u64::to_le_bytes(0x8_0000_0000));
    body.extend_from_slice(&u64::to_le_bytes(0x8_0000_0000 + p.ram_bytes - 1));
    t.add(19, &body, &[]);

    if p.has_own_hardware() {
        // Type 22: the battery the ACPI battery reports (the profile's, or the ThinkPad's 57 Wh), as a laptop's
        // firmware describes it. Without it a laptop has a battery in ACPI and none in SMBIOS.
        let (maker, mwh) = match p.laptop {
            Some(l) => (l.battery.manufacturer, l.battery.design_mwh),
            None => ("LGC", 57000),
        };
        let mut body = vec![1, 2, 0, 3, 4, 0x06]; // location, maker, date (see below), serial, name, Li-ion
        body.extend_from_slice(&u16le((mwh / 10).min(0xffff) as u16)); // design capacity, in units of 10 mWh
        body.extend_from_slice(&u16le(11520)); // design voltage
        body.push(5); // SBDS version
        body.push(0xff); // maximum error: unknown
        body.extend_from_slice(&u16le(0x3647)); // SBDS serial number
        body.extend_from_slice(&u16le((43 << 9) | (6 << 5) | 11)); // SBDS manufacture date: 11 June 2023
        body.push(6); // SBDS chemistry
        body.push(10); // design capacity multiplier: units of 10 mWh
        body.extend_from_slice(&u32le(0));
        t.add(22, &body, &["Front", maker, "3647", "02DL029", "03.01", "LION"]);
    }

    if p.has_own_hardware() {
        // Type 32: the boot status, "no errors detected", which every firmware reports.
        t.add(32, &[0, 0, 0, 0, 0, 0, 0], &[]);
    }

    // Type 127: end of table.
    t.add(127, &[], &[]);

    let table = t.out;
    let mut ep = Vec::with_capacity(24);
    ep.extend_from_slice(b"_SM3_");
    ep.push(0); // checksum placeholder
    ep.push(24);
    ep.extend_from_slice(&[3, 5, 0, 1]); // SMBIOS 3.5.0, entry point revision 1
    ep.push(0);
    ep.extend_from_slice(&u32le(table.len() as u32));
    ep.extend_from_slice(&u64::to_le_bytes(table_addr));
    let sum = ep.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    ep[5] = 0u8.wrapping_sub(sum);
    (ep, table)
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_seed_is_a_machine_of_its_own() {
        let of = |seed| {
            let mut p = HardwareProfile::default();
            p.personalize(seed);
            p
        };
        let (a, again, b, usual) = (of(1), of(1), of(2), HardwareProfile::default());
        let marks = |p: &HardwareProfile| {
            (
                p.serial_number.clone(),
                p.board_serial.clone(),
                p.disk_serial.clone(),
                p.dimm_serial.clone(),
                p.uuid,
                p.nic_mac,
            )
        };
        assert_eq!(marks(&a), marks(&again));
        for other in [&b, &usual] {
            assert_ne!(a.serial_number, other.serial_number);
            assert_ne!(a.board_serial, other.board_serial);
            assert_ne!(a.disk_serial, other.disk_serial);
            assert_ne!(a.uuid, other.uuid);
            assert_ne!(a.nic_mac, other.nic_mac);
        }
        assert_eq!(a.chassis_serial, a.serial_number);
        assert_eq!(a.serial_number.len(), usual.serial_number.len());
        assert_eq!(a.disk_serial.len(), usual.disk_serial.len());
        // The model stays; a random UUID says it is one; the adapter's maker is kept and is nobody's virtual one.
        assert_eq!(a.product_version, usual.product_version);
        assert_eq!((a.uuid[6] >> 4, a.uuid[8] >> 6), (4, 2));
        assert_eq!(a.nic_mac[..3], [0x50, 0xc7, 0xbf]);
    }

    use super::*;

    /// Walk the structure table and return (type, strings) for each structure.
    fn parse(table: &[u8]) -> Vec<(u8, Vec<String>)> {
        let mut i = 0;
        let mut out = Vec::new();
        while i < table.len() {
            let ty = table[i];
            let len = table[i + 1] as usize;
            let mut j = i + len;
            let mut strs = Vec::new();
            loop {
                let end = j + table[j..].iter().position(|b| *b == 0).unwrap();
                if end == j {
                    j += 1;
                    break;
                }
                strs.push(String::from_utf8(table[j..end].to_vec()).unwrap());
                j = end + 1;
            }
            // Structures with no strings end in two zero bytes; the loop above consumed the first.
            if strs.is_empty() {
                j += 1;
            }
            out.push((ty, strs));
            i = j;
            if ty == 127 {
                break;
            }
        }
        out
    }

    #[test]
    fn entry_point_checksum_and_length() {
        let (ep, table) = build(&HardwareProfile::default(), 0x8_1000_0000);
        assert_eq!(&ep[..5], b"_SM3_");
        assert_eq!(ep.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0);
        assert_eq!(u32::from_le_bytes(ep[12..16].try_into().unwrap()) as usize, table.len());
        assert_eq!(u64::from_le_bytes(ep[16..24].try_into().unwrap()), 0x8_1000_0000);
    }

    #[test]
    fn structures_parse_and_end_with_type_127() {
        let p = HardwareProfile::default();
        let (_, table) = build(&p, 0);
        let s = parse(&table);
        let types: Vec<u8> = s.iter().map(|x| x.0).collect();
        assert_eq!(types, vec![0, 1, 2, 3, 4, 16, 17, 19, 127]);
        assert_eq!(s[1].1[0], p.system_manufacturer);
        assert_eq!(s[1].1[1], p.product_name);
    }

    #[test]
    fn overrides_apply_and_unknown_keys_fail() {
        let mut p = HardwareProfile::default();
        p.apply_overrides("# comment\nmanufacturer = \"ACME\"\nmac = 02:11:22:33:44:55\nuuid = 00112233-4455-6677-8899-aabbccddeeff\ndisk_bytes = 1000").unwrap();
        assert_eq!(p.system_manufacturer, "ACME");
        assert_eq!(p.nic_mac, [2, 0x11, 0x22, 0x33, 0x44, 0x55]);
        assert_eq!(p.uuid[15], 0xff);
        assert_eq!(p.disk_bytes, 1000);
        assert!(p.apply_overrides("bogus = 1").is_err());
        assert!(p.apply_overrides("mac = zz").is_err());
    }

    #[test]
    fn the_processor_structure_counts_the_machines_processors() {
        let (_, table) = build(&HardwareProfile::default().with_cores(40), 0);
        let mut i = 0;
        while table[i] != 4 {
            let mut j = i + table[i + 1] as usize;
            while !(table[j] == 0 && table[j + 1] == 0) {
                j += 1;
            }
            i = j + 2;
        }
        let t = &table[i..];
        // Core, enabled and thread counts, as bytes and as words.
        assert_eq!(t[0x23..0x26], [40, 40, 40]);
        assert_eq!(t[0x2a..0x30], [40, 0, 40, 0, 40, 0]);
    }

    #[test]
    fn contains_no_virtualization_strings() {
        let (_, table) = build(&HardwareProfile::default(), 0);
        let text = String::from_utf8_lossy(&table).to_lowercase();
        for bad in ["qemu", "virtual", "vmware", "bochs", "kvm", "xen", "parallels", "notvm", "apple virtual"] {
            assert!(!text.contains(bad), "found {bad}");
        }
    }

    #[test]
    fn structure_lengths_match_spec() {
        // Minimum formatted-area lengths from SMBIOS 3.5 for the versions we claim.
        let (_, table) = build(&HardwareProfile::default(), 0);
        let mut i = 0;
        while i < table.len() {
            let ty = table[i];
            let len = table[i + 1] as usize;
            let min = match ty {
                0 => 0x1a,
                1 => 0x1b,
                2 => 0x0f,
                3 => 0x16,
                4 => 0x30,
                16 => 0x17,
                17 => 0x28,
                19 => 0x1f,
                127 => 4,
                _ => 0,
            };
            assert!(len >= min, "type {ty} len {len:#x} < {min:#x}");
            // skip strings
            let mut j = i + len;
            while !(table[j] == 0 && table[j + 1] == 0) {
                j += 1;
            }
            i = j + 2;
        }
    }

    #[test]
    fn the_bios_release_follows_the_version_string_only_with_an_identity() {
        assert_eq!(release_of("N3XET52W (1.27 )"), Some((1, 27)));
        assert_eq!(release_of("175.327.235"), None);
        let release = |p: &HardwareProfile| {
            let table = build(p, 0).1;
            [table[0x14], table[0x15]]
        };
        assert_eq!(release(&HardwareProfile::default()), [1, 50]);
        let mut own = HardwareProfile::default();
        own.personalize(5);
        own.set_hardware(crate::hardware::V1_0);
        assert_eq!(release(&own), [1, 27]);
    }

    #[test]
    fn a_machine_with_an_identity_lists_its_caches_and_the_processor_points_at_them() {
        let types = |p: &HardwareProfile| parse(&build(p, 0).1).iter().map(|s| s.0).collect::<Vec<_>>();
        assert!(!types(&HardwareProfile::default()).contains(&7));
        let mut own = HardwareProfile::default();
        own.personalize(5);
        own.set_hardware(crate::hardware::V1_0);
        assert_eq!(types(&own).iter().filter(|t| **t == 7).count(), 3);
    }

    #[test]
    fn a_machine_with_an_identity_has_a_battery_in_smbios() {
        let mut own = HardwareProfile::default();
        own.personalize(5);
        own.set_hardware(crate::hardware::V1_0);
        let found = parse(&build(&own, 0).1);
        let battery = found.iter().find(|s| s.0 == 22).expect("type 22");
        assert_eq!(battery.1[1], "LGC");
        assert!(found.iter().any(|s| s.0 == 32));
        assert!(!parse(&build(&HardwareProfile::default(), 0).1).iter().any(|s| s.0 == 22 || s.0 == 32));
    }

    #[test]
    fn the_graphics_are_named_for_the_machine_when_it_has_an_identity() {
        let mut p = HardwareProfile::default();
        assert_eq!(p.gpu_renderer(), None);
        p.personalize(5);
        p.set_hardware(crate::hardware::V1_0);
        assert!(p.gpu_renderer().unwrap().contains("Intel"));
    }
}
