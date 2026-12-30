//! The PC around the x86-64 processor of `notvm-x86`, on the way to step X3a of docs/x86-emulation-plan.md: one
//! processor, a serial console, and on a PCI bus the disk and the network card of notvm's arm64 machines.
//! Nothing in notvm uses it yet.
//!
//! There is no firmware, no 8259, no 8254 and no HPET: CPUID gives the clock's rate, the local APIC's timer
//! waits for a value of the time-stamp counter, and every line goes through the I/O APIC.

#![deny(unsafe_code)]

pub mod board;
pub mod bus;
pub mod cmos;
pub mod disk;
pub mod dma;
pub mod ioapic;
pub mod lapic;
pub mod linux;
pub mod machine;
pub mod map;
pub mod network;
pub mod pci;
pub mod power;
pub mod tables;
pub mod uart;

pub use board::Board;
pub use bus::{PcMemory, PcPorts};
pub use machine::{Machine, Stopped};
