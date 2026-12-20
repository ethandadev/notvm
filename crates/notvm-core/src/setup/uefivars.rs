//! The UEFI variables in the NVRAM file, read and changed from outside, before the machine starts.
//!
//! The firmware keeps its variables in a flash of 1 MiB that is saved to `<disk>.nvram`: a firmware volume holding a
//! variable store of the format EDK2 uses (with or without authenticated variables). That is where the firmware's
//! boot entries (`Boot0001`) and their order (`BootOrder`) are, which is how the setup screen's boot order and
//! "boot once" reach the firmware without rebuilding it: the order is written into the variables the firmware reads.
//! Nothing here runs while the machine does.

use super::BootDevice;

pub type Guid = [u8; 16];

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

/// The namespace of the variables the UEFI specification names (`BootOrder`, `PK`).
pub const GLOBAL: Guid = guid(0x8be4df61, 0x93ca, 0x11d2, [0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c]);
const AUTH_STORE: Guid = guid(0xaaf32c78, 0x947b, 0x439a, [0xa1, 0x80, 0x2e, 0x14, 0x4e, 0xc3, 0x77, 0x92]);
const PLAIN_STORE: Guid = guid(0xddcf3616, 0x3275, 0x4164, [0x98, 0xb6, 0xfe, 0x85, 0x70, 0x7f, 0xfe, 0x7d]);

const START: u16 = 0x55aa;
const ADDED: u8 = 0x3f;
const IN_DELETED_TRANSITION: u8 = 0x3e;
const DELETED: u8 = 0xfd;
const STORE_HEADER: usize = 28;
/// Non-volatile, boot services and runtime access: what the boot variables have.
pub const BOOT_ATTRIBUTES: u32 = 7;

/// A variable's place in the image.
#[derive(Clone, Debug)]
pub struct Variable {
    pub at: usize,
    pub state: u8,
    pub attributes: u32,
    pub name: String,
    pub guid: Guid,
    pub data_at: usize,
    pub data_len: usize,
    next: usize,
}

impl Variable {
    /// Whether the firmware still counts it.
    pub fn live(&self) -> bool {
        self.state == ADDED || self.state == IN_DELETED_TRANSITION
    }
}

/// The variable store inside an image of the flash.
pub struct Store<'a> {
    image: &'a mut [u8],
    start: usize,
    end: usize,
    auth: bool,
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

fn u32_at(image: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(image[at..at + 4].try_into().unwrap())
}

impl<'a> Store<'a> {
    /// The store in `image`, or `None` if it holds none of a format this knows (a flash nothing has been written to
    /// is erased: all ones).
    pub fn open(image: &'a mut [u8]) -> Option<Store<'a>> {
        if image.len() < 0x80 || &image[0x28..0x2c] != b"_FVH" {
            return None;
        }
        let header = u16::from_le_bytes([image[0x30], image[0x31]]) as usize;
        if header + STORE_HEADER > image.len() {
            return None;
        }
        let kind: Guid = image[header..header + 16].try_into().unwrap();
        let auth = match kind {
            AUTH_STORE => true,
            PLAIN_STORE => false,
            _ => return None,
        };
        let size = u32_at(image, header + 16) as usize;
        if image[header + 20] != 0x5a || size <= STORE_HEADER {
            return None;
        }
        let end = (header + size).min(image.len());
        Some(Store { start: header + STORE_HEADER, end, auth, image })
    }

    fn header_len(&self) -> usize {
        if self.auth {
            60
        } else {
            32
        }
    }

    /// The variable that starts at `at`, or `None` where there are none any more.
    fn read_at(&self, at: usize) -> Option<Variable> {
        let h = self.header_len();
        if at + h > self.end || u16::from_le_bytes([self.image[at], self.image[at + 1]]) != START {
            return None;
        }
        let (name_size, data_size, guid_at) = if self.auth {
            (u32_at(self.image, at + 36), u32_at(self.image, at + 40), at + 44)
        } else {
            (u32_at(self.image, at + 8), u32_at(self.image, at + 12), at + 16)
        };
        let (name_size, data_size) = (name_size as usize, data_size as usize);
        let total = h.checked_add(name_size)?.checked_add(data_size)?;
        if at + total > self.end || name_size % 2 != 0 {
            return None;
        }
        let name_at = at + h;
        let units: Vec<u16> = self.image[name_at..name_at + name_size]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        Some(Variable {
            at,
            state: self.image[at + 2],
            attributes: u32_at(self.image, at + 4),
            name: String::from_utf16_lossy(&units),
            guid: self.image[guid_at..guid_at + 16].try_into().unwrap(),
            data_at: name_at + name_size,
            data_len: data_size,
            next: align4(at + total),
        })
    }

    /// Every variable in the store, deleted ones too, in order.
    pub fn variables(&self) -> Vec<Variable> {
        let mut out = Vec::new();
        let mut at = self.start;
        while let Some(v) = self.read_at(at) {
            at = v.next;
            out.push(v);
        }
        out
    }

    #[cfg(test)]
    pub fn find_for_test(&self, name: &str) -> usize {
        self.find(name, &GLOBAL).unwrap().at
    }

    fn find(&self, name: &str, guid: &Guid) -> Option<Variable> {
        self.variables().into_iter().rev().find(|v| v.live() && v.name == name && &v.guid == guid)
    }

    pub fn get(&self, name: &str, guid: &Guid) -> Option<Vec<u8>> {
        let v = self.find(name, guid)?;
        Some(self.image[v.data_at..v.data_at + v.data_len].to_vec())
    }

    /// The place after the last variable, if the store ends there with erased flash.
    fn free(&self) -> Option<usize> {
        let mut at = self.start;
        while let Some(v) = self.read_at(at) {
            at = v.next;
        }
        let erased = self.image.get(at..at + 2).is_some_and(|b| b == [0xff, 0xff]) || at + 2 > self.end;
        erased.then_some(at)
    }

    /// Take the variable out, as the firmware does: its state loses the bit that says it is there.
    pub fn delete(&mut self, name: &str, guid: &Guid) -> bool {
        let mut any = false;
        for v in self.variables().into_iter().filter(|v| v.live() && v.name == name && &v.guid == guid) {
            self.image[v.at + 2] &= DELETED;
            any = true;
        }
        any
    }

    /// Give the variable this value: in place if it has one of that length, else as a new variable at the end.
    pub fn set(&mut self, name: &str, guid: &Guid, attributes: u32, data: &[u8]) -> Result<(), String> {
        if let Some(v) = self.find(name, guid).filter(|v| v.data_len == data.len() && v.attributes == attributes) {
            self.image[v.data_at..v.data_at + data.len()].copy_from_slice(data);
            return Ok(());
        }
        let at = self.free().ok_or("the variable store is not in a state this can add to")?;
        let name_bytes: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let h = self.header_len();
        let total = h + name_bytes.len() + data.len();
        if at + align4(total) > self.end {
            return Err("the variable store is full".into());
        }
        let mut header = vec![0u8; h];
        header[0..2].copy_from_slice(&START.to_le_bytes());
        header[2] = ADDED;
        header[4..8].copy_from_slice(&attributes.to_le_bytes());
        let (sizes, guid_at) = if self.auth { (36, 44) } else { (8, 16) };
        header[sizes..sizes + 4].copy_from_slice(&(name_bytes.len() as u32).to_le_bytes());
        header[sizes + 4..sizes + 8].copy_from_slice(&(data.len() as u32).to_le_bytes());
        header[guid_at..guid_at + 16].copy_from_slice(guid);
        // The old one goes only once the new one is written.
        self.image[at..at + h].copy_from_slice(&header);
        self.image[at + h..at + h + name_bytes.len()].copy_from_slice(&name_bytes);
        self.image[at + h + name_bytes.len()..at + total].copy_from_slice(data);
        let new_at = at;
        for v in
            self.variables().into_iter().filter(|v| v.live() && v.name == name && &v.guid == guid && v.at != new_at)
        {
            self.image[v.at + 2] &= DELETED;
        }
        Ok(())
    }
}

/// A boot entry the firmware has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootEntry {
    pub number: u16,
    pub description: String,
    /// What it starts from, if it is one of the three the setup screen knows.
    pub device: Option<BootDevice>,
}

/// What a boot entry starts from, by the nodes of its device path (the `FilePathList` of an `EFI_LOAD_OPTION`).
pub fn classify(path: &[u8]) -> Option<BootDevice> {
    let mut at = 0;
    while at + 4 <= path.len() {
        let (kind, sub) = (path[at], path[at + 1]);
        let len = u16::from_le_bytes([path[at + 2], path[at + 3]]) as usize;
        if kind == 0x7f || len < 4 {
            return None;
        }
        if kind == 3 {
            match sub {
                // USB, USB class.
                0x05 | 0x0f => return Some(BootDevice::Usb),
                // NVMe, SATA, ATAPI, SCSI.
                0x17 | 0x12 | 0x01 | 0x02 => return Some(BootDevice::Disk),
                // MAC address, IPv4, IPv6, URI.
                0x0b | 0x0c | 0x0d | 0x18 => return Some(BootDevice::Network),
                _ => {}
            }
        }
        at += len;
    }
    None
}

/// An `EFI_LOAD_OPTION`'s description and the device it starts from.
fn parse_option(data: &[u8]) -> Option<(String, Option<BootDevice>)> {
    if data.len() < 8 {
        return None;
    }
    let path_len = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut units = Vec::new();
    let mut at = 6;
    loop {
        let unit = u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]);
        at += 2;
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    let path = data.get(at..at + path_len)?;
    Some((String::from_utf16_lossy(&units), classify(path)))
}

fn option_name(number: u16) -> String {
    format!("Boot{number:04X}")
}

/// The firmware's boot entries, in the order of `BootOrder`.
pub fn boot_entries(store: &Store) -> Vec<BootEntry> {
    let Some(order) = store.get("BootOrder", &GLOBAL) else { return Vec::new() };
    order
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|c| {
            let number = u16::from_le_bytes([c[0], c[1]]);
            let data = store.get(&option_name(number), &GLOBAL)?;
            let (description, device) = parse_option(&data)?;
            Some(BootEntry { number, description, device })
        })
        .collect()
}

/// The order of the three devices that the firmware's entries come in now, with any that have no entry after them.
pub fn current_order(entries: &[BootEntry]) -> [BootDevice; 3] {
    let mut order = Vec::new();
    for device in entries.iter().filter_map(|e| e.device) {
        if !order.contains(&device) {
            order.push(device);
        }
    }
    for device in BootDevice::ALL {
        if !order.contains(&device) {
            order.push(device);
        }
    }
    [order[0], order[1], order[2]]
}

/// Put the firmware's entries in `order`: those that start from the first device first, and so on, the others last.
/// Entries of one device keep their order. True if `BootOrder` changed.
pub fn set_boot_order(store: &mut Store, order: &[BootDevice; 3]) -> Result<bool, String> {
    let entries = boot_entries(store);
    if entries.is_empty() {
        return Ok(false);
    }
    let rank = |e: &BootEntry| e.device.and_then(|d| order.iter().position(|o| *o == d)).unwrap_or(3);
    let mut sorted = entries.clone();
    sorted.sort_by_key(rank);
    if sorted == entries {
        return Ok(false);
    }
    let data: Vec<u8> = sorted.iter().flat_map(|e| e.number.to_le_bytes()).collect();
    store.set("BootOrder", &GLOBAL, BOOT_ATTRIBUTES, &data)?;
    Ok(true)
}

/// Have the firmware start from the first entry of `device` at the next start only. False if it has none.
pub fn set_boot_next(store: &mut Store, device: BootDevice) -> Result<bool, String> {
    let Some(entry) = boot_entries(store).into_iter().find(|e| e.device == Some(device)) else { return Ok(false) };
    store.set("BootNext", &GLOBAL, BOOT_ATTRIBUTES, &entry.number.to_le_bytes())?;
    Ok(true)
}

/// Take out the platform key, which is what turns Secure Boot off (the firmware is then in setup mode). True if there
/// was one.
pub fn remove_platform_key(store: &mut Store) -> bool {
    store.delete("PK", &GLOBAL)
}

/// Whether the store has a platform key, which is what Secure Boot being on rests on.
pub fn has_platform_key(store: &Store) -> bool {
    store.get("PK", &GLOBAL).is_some()
}

/// An empty flash image holding a variable store, for tests of this and of what uses it.
pub fn blank_image(size: usize, auth: bool) -> Vec<u8> {
    let mut image = vec![0xffu8; size];
    image[..0x28].fill(0);
    image[0x28..0x2c].copy_from_slice(b"_FVH");
    image[0x30..0x32].copy_from_slice(&0x48u16.to_le_bytes());
    let store = 0x48;
    image[store..store + 16].copy_from_slice(&if auth { AUTH_STORE } else { PLAIN_STORE });
    image[store + 16..store + 20].copy_from_slice(&((size - 0x48) as u32).to_le_bytes());
    image[store + 20] = 0x5a;
    image[store + 21] = 0xfe;
    image[store + 22..store + 28].fill(0);
    image
}

/// The data of an `EFI_LOAD_OPTION` for tests: a description and a device path made of the given nodes.
pub fn load_option(description: &str, nodes: &[(u8, u8, &[u8])]) -> Vec<u8> {
    let mut path = Vec::new();
    for (kind, sub, body) in nodes {
        path.extend([*kind, *sub]);
        path.extend(((4 + body.len()) as u16).to_le_bytes());
        path.extend(*body);
    }
    path.extend([0x7f, 0xff, 4, 0]);
    let mut out = 1u32.to_le_bytes().to_vec();
    out.extend((path.len() as u16).to_le_bytes());
    out.extend(description.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    out.extend(path);
    out
}
