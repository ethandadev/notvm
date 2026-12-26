//! The I/O APIC, an 82093AA of version 0x11: 24 lines, each sent on to the local APIC as its entry says.
//!
//! Fixed and lowest priority delivery reach the processor; SMI, NMI, INIT and ExtINT are dropped. A line
//! is what its wire carries: with the entry's polarity bit set, the line asks for service when down.

use crate::lapic::Lapic;

pub const LINES: u8 = 24;

/// The two registers in memory.
const INDEX: u16 = 0x00;
const WINDOW: u16 = 0x10;

const ID: u8 = 0x00;
const VERSION: u8 = 0x01;
const ARBITRATION: u8 = 0x02;
const TABLE: u8 = 0x10;

const VERSION_VALUE: u32 = 0x11 | (LINES as u32 - 1) << 16;

const LOGICAL: u64 = 1 << 11;
const ACTIVE_LOW: u64 = 1 << 13;
const REMOTE_IRR: u64 = 1 << 14;
const LEVEL: u64 = 1 << 15;
const MASKED: u64 = 1 << 16;
/// Vector, delivery mode, destination mode, polarity, trigger, mask and destination. Delivery status
/// reads idle, and remote IRR is the chip's own.
const WRITABLE: u64 = 0xff00_0000_0001_afff;

#[derive(Debug)]
pub struct IoApic {
    index: u8,
    id: u8,
    entries: [u64; LINES as usize],
    /// The wires that are up, one bit for each line.
    up: u32,
}

impl Default for IoApic {
    fn default() -> IoApic {
        IoApic::new()
    }
}

impl IoApic {
    /// As after a reset: every line masked.
    pub fn new() -> IoApic {
        IoApic { index: 0, id: 0, entries: [MASKED; LINES as usize], up: 0 }
    }

    /// The 32-bit register at an offset into its page: 0x00 selects, 0x10 is the window.
    pub fn read(&mut self, offset: u16) -> u32 {
        match offset {
            INDEX => self.index.into(),
            WINDOW => match self.index {
                ID | ARBITRATION => u32::from(self.id) << 24,
                VERSION => VERSION_VALUE,
                n => self.entry(n).map_or(0, |(line, half)| (self.entries[line] >> (32 * half)) as u32),
            },
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u16, value: u32, lapic: &mut Lapic) {
        match (offset, self.index) {
            (INDEX, _) => self.index = value as u8,
            (WINDOW, ID) => self.id = (value >> 24) as u8 & 0xf,
            (WINDOW, n) => {
                let Some((line, half)) = self.entry(n) else { return };
                let mask = WRITABLE & u64::from(u32::MAX) << (32 * half);
                let entry = &mut self.entries[line];
                *entry = *entry & !mask | u64::from(value) << (32 * half) & mask;
                // An edge-triggered entry has nothing to wait for. Linux ends a level one this way.
                if *entry & LEVEL == 0 {
                    *entry &= !REMOTE_IRR;
                }
                self.level(line, lapic);
            }
            _ => {}
        }
    }

    /// A line is now up or down; said again after every access, changed or not.
    pub fn set(&mut self, line: u8, up: bool, lapic: &mut Lapic) {
        if line >= LINES {
            return;
        }
        let n = usize::from(line);
        let was = self.asserted(n);
        self.up = self.up & !(1 << line) | u32::from(up) << line;
        if self.entries[n] & LEVEL != 0 {
            self.level(n, lapic);
        } else if !was && self.asserted(n) && self.entries[n] & MASKED == 0 {
            // An edge that arrives while masked is lost.
            self.send(n, lapic);
        }
    }

    /// The processor has ended the level-triggered interrupt with this vector.
    pub fn end(&mut self, vector: u8, lapic: &mut Lapic) {
        for line in 0..usize::from(LINES) {
            let entry = self.entries[line];
            if entry & REMOTE_IRR != 0 && entry as u8 == vector {
                self.entries[line] &= !REMOTE_IRR;
                self.level(line, lapic);
            }
        }
    }

    /// The line and half a register number names.
    fn entry(&self, n: u8) -> Option<(usize, u32)> {
        let at = n.checked_sub(TABLE).filter(|&at| at < 2 * LINES)?;
        Some((usize::from(at / 2), u32::from(at % 2)))
    }

    fn asserted(&self, line: usize) -> bool {
        (self.up >> line & 1 != 0) != (self.entries[line] & ACTIVE_LOW != 0)
    }

    /// A level-triggered line that asks sends once, until the processor ends it.
    fn level(&mut self, line: usize, lapic: &mut Lapic) {
        if self.entries[line] & (LEVEL | MASKED | REMOTE_IRR) == LEVEL && self.asserted(line) && self.send(line, lapic) {
            self.entries[line] |= REMOTE_IRR;
        }
    }

    /// Whether the local APIC heard it.
    fn send(&self, line: usize, lapic: &mut Lapic) -> bool {
        let entry = self.entries[line];
        let heard = entry >> 8 & 7 <= 1
            && lapic.enabled()
            && lapic.addressed((entry >> 56) as u8, entry & LOGICAL != 0);
        if heard {
            lapic.accept(entry as u8, entry & LEVEL != 0);
        }
        heard
    }
}
