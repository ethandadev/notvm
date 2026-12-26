//! Where things are, and on which line of the I/O APIC. The ACPI tables say the same to the guest.

/// RAM is one bank from 0, and ends below this.
pub const RAM_MAX: u64 = 0xc000_0000;
/// The ACPI tables, the RSDP first, where a PC's firmware is: not RAM to the guest.
pub const TABLES: u64 = 0xe_0000;
pub const TABLES_END: u64 = 0x10_0000;

pub const IOAPIC: u64 = 0xfec0_0000;
pub const LAPIC: u64 = 0xfee0_0000;
/// Each of the two fills a page.
pub const CHIP_SIZE: u64 = 0x1000;

/// The 16550's eight ports.
pub const COM1: u16 = 0x3f8;
pub const COM1_LINE: u8 = 4;
/// Index and data.
pub const CMOS: u16 = 0x70;
/// ACPI's registers, laid out as [`crate::power`] says.
pub const POWER: u16 = 0x600;
pub const POWER_SIZE: u16 = 0x20;
/// ACPI's own interrupt, level-triggered and active high.
pub const SCI_LINE: u8 = 9;
