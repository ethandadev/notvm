//! The start of a Linux kernel without firmware: a bzImage entered at its 64-bit entry, as
//! Documentation/arch/x86/boot.rst has it. Not written yet.

use crate::machine::Machine;

/// Put a kernel, its initramfs and command line into a new machine's RAM with the ACPI tables, and the
/// processor at the kernel's entry.
pub fn load(_machine: &mut Machine, _kernel: &[u8], _initramfs: &[u8], _command_line: &str) -> Result<(), String> {
    Err("starting a Linux kernel is not written yet".into())
}
