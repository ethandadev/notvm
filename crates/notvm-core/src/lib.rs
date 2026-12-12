//! Core VMM building blocks: guest memory, MMIO bus, device tree, boot loader and vCPU runner.
pub mod acpi;
pub mod boot;
pub mod bus;
pub mod cpus;
pub mod emulate;
pub mod fb;
pub mod fdt;
pub mod machine;
pub mod mem;
pub mod pause;
pub mod ramfile;
pub mod smbios;
pub mod state;
pub mod surface;
pub mod tablepack;
pub mod timing;
pub mod topology;
