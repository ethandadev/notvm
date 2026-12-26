//! The I/O APIC: 24 lines, each sent on to the local APIC as its entry says. So far it sends nothing.

use crate::lapic::Lapic;

pub const LINES: u8 = 24;

#[derive(Debug, Default)]
pub struct IoApic {}

impl IoApic {
    pub fn new() -> IoApic {
        IoApic {}
    }

    /// The 32-bit register at an offset into its page: 0x00 selects, 0x10 is the window.
    pub fn read(&mut self, _offset: u16) -> u32 {
        0
    }

    pub fn write(&mut self, _offset: u16, _value: u32, _lapic: &mut Lapic) {}

    /// A line is now up or down; said again after every access, changed or not.
    pub fn set(&mut self, _line: u8, _up: bool, _lapic: &mut Lapic) {}

    /// The processor has ended the level-triggered interrupt with this vector.
    pub fn end(&mut self, _vector: u8, _lapic: &mut Lapic) {}
}
