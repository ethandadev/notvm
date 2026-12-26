//! The ACPI tables: RSDP, XSDT, FADT, MADT and DSDT. Not written yet.

/// Write them into RAM from [`crate::map::TABLES`], and answer where the RSDP is.
pub fn write(_ram: &mut [u8]) -> u64 {
    crate::map::TABLES
}
