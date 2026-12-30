//! What the drive writes to memory by itself is told of to the last page: every kind of transfer, at random, with
//! the memory before and after compared.

use std::sync::Arc;

use notvm_core::mem::GuestRam;
use notvm_pc::dma::Dma;
use notvm_pc::map;
use notvm_pc::pci::Pci;

const PAGE: u64 = 4096;
const PAGES: u64 = 1024;
const ENTRIES: u64 = 16;
/// The queues, admin first, then the lists of pages; data goes from page 16 on.
const QUEUES: [(u64, u64); 2] = [(0x1000, 0x2000), (0x3000, 0x4000)];
const LISTS: u64 = 0x5000;

struct Rig {
    pci: Pci,
    ram: Arc<GuestRam>,
    dma: Arc<Dma>,
    tails: [u64; 2],
}

impl Rig {
    /// Give one command to a queue: the status of its answer, and whether no page but the told ones changed.
    fn give(&mut self, queue: usize, words: &[(usize, u64)]) -> u16 {
        let (commands, answers) = QUEUES[queue];
        let tail = self.tails[queue];
        let mut command = [0; 64];
        for &(at, value) in words {
            command[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        self.ram.write(commands + 64 * tail, &command);
        self.tails[queue] = (tail + 1) % ENTRIES;
        let before = self.memory();
        self.dma.take();
        self.pci.write(map::PCI + 0x1000 + 8 * queue as u64, 4, self.tails[queue]);
        let told = self.dma.take();
        let after = self.memory();
        for page in 0..PAGES {
            let bytes = (page * PAGE) as usize..((page + 1) * PAGE) as usize;
            assert!(
                before[bytes.clone()] == after[bytes] || told.contains(&page),
                "page {page:#x} was written and not told of: {command:x?}, told {told:x?}"
            );
        }
        self.pci.write(map::PCI + 0x1004 + 8 * queue as u64, 4, self.tails[queue]);
        let mut status = [0; 2];
        self.ram.read(answers + 16 * tail + 14, &mut status);
        u16::from_le_bytes(status) >> 1
    }

    fn memory(&self) -> Vec<u8> {
        let mut bytes = vec![0; (PAGES * PAGE) as usize];
        self.ram.read(0, &mut bytes);
        bytes
    }
}

#[test]
fn every_page_a_command_fills_is_told_of() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("disk-pages");
    let blocks: Vec<u8> = (0..(4u32 << 20) / 4).flat_map(|n| (n | 1 << 31).to_le_bytes()).collect();
    std::fs::write(&path, blocks).unwrap();
    let file = std::fs::File::options().read(true).write(true).open(&path).unwrap();
    let (ram, dma) = (Arc::new(GuestRam::new(0, (PAGES * PAGE) as usize)), Arc::new(Dma::default()));
    let mut pci = Pci::new(ram.clone(), dma.clone());
    pci.add_disk(file.into(), "PC1").unwrap();
    pci.write(map::ECAM + (1 << 15) + 4, 2, 6);
    for (register, size, value) in [
        (0x24, 4, (ENTRIES - 1) << 16 | (ENTRIES - 1)),
        (0x28, 8, QUEUES[0].0),
        (0x30, 8, QUEUES[0].1),
        (0x14, 4, 4 << 20 | 6 << 16 | 1),
    ] {
        pci.write(map::PCI + register, size, value);
    }
    assert_eq!(pci.read(map::PCI + 0x1c, 4), 1, "ready");
    let mut rig = Rig { pci, ram, dma, tails: [0; 2] };
    let sizes = (ENTRIES - 1) << 16 | 1;
    assert_eq!(rig.give(0, &[(0, 5), (24, QUEUES[1].1), (40, 1 << 32 | sizes)]), 0);
    assert_eq!(rig.give(0, &[(0, 1), (24, QUEUES[1].0), (40, (1 << 16 | 1) << 32 | sizes)]), 0);

    // xorshift
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let mut worked = 0;
    for _ in 0..600 {
        let mut data = || 16 * PAGE + random(PAGES - 32) * PAGE;
        let first = data();
        let list = [(); 200].map(|()| data());
        let first = first + random(1024) * 4;
        // Up to 256 KiB, more often little. A list may begin anywhere in its page and go on in another.
        let count = if random(2) == 0 { 1 + random(24) } else { 1 + random(512) };
        let start = if random(2) == 0 { 0 } else { random(512) * 8 };
        for (n, page) in list.iter().enumerate() {
            rig.ram.write(LISTS + start + 8 * n as u64, &page.to_le_bytes());
        }
        let left = (count * 512).saturating_sub(PAGE - first % PAGE);
        let second = if left <= PAGE { list[0] } else { LISTS + start };
        let block = random(8192 - 512);
        let status = match random(8) {
            // Identify, and the log of errors.
            0 => rig.give(0, &[(0, 6), (24, first), (32, list[0]), (40, 1)]),
            1 => rig.give(0, &[(0, 2), (24, first), (32, list[0]), (40, 1023 << 16 | 1)]),
            2 => rig.give(1, &[(0, 1 | 1 << 32), (24, first), (32, second), (40, block), (48, count - 1)]),
            // Past the end of the disk.
            3 => rig.give(1, &[(0, 2 | 1 << 32), (24, first), (32, second), (40, 8190), (48, count + 1)]),
            _ => rig.give(1, &[(0, 2 | 1 << 32), (24, first), (32, second), (40, block), (48, count - 1)]),
        };
        worked += usize::from(status == 0);
    }
    assert!(worked > 400, "only {worked} commands worked");
}
