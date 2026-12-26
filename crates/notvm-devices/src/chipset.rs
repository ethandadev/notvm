//! Parts of a chipset that a system lists but has no work for: what `lspci` and Device Manager show of a laptop
//! before any driver comes into it.
use crate::pci::{PciConfig, PciFunction};
use notvm_core::state::{Reader, Writer};

/// Intel's, and the maker of the laptop the profile describes.
const INTEL: u16 = 0x8086;
const LENOVO: u16 = 0x17aa;

/// A function with registers that read as zero and ignore what is written.
pub struct Quiet(PciConfig);

impl Quiet {
    /// The host bridge of a 13th-generation Core, which sits at device 0.
    pub fn host_bridge() -> Quiet {
        Quiet(PciConfig::new(INTEL, 0xa706, 0x060000, LENOVO, 0x2315, 0))
    }

    /// The host bridge of an Arm laptop's machine, with the maker's subsystem vendor.
    pub fn arm_host_bridge(maker: u16) -> Quiet {
        use notvm_core::laptops::{PCI_HOST_BRIDGE, QUALCOMM};
        Quiet(PciConfig::new(QUALCOMM, PCI_HOST_BRIDGE, 0x060000, maker, 0x0001, 0))
    }

    /// The display controller of the same processor, at device 2 as Intel's always is. The screen itself is the
    /// plain framebuffer the firmware set up: Intel's driver is not built for Arm, and the newer one leaves this
    /// generation alone unless told otherwise, so nothing tries to drive it.
    pub fn display() -> Quiet {
        let mut config = PciConfig::new(INTEL, 0xa7a1, 0x030000, LENOVO, 0x2315, 0);
        config.add_bar64(0, 16 << 20);
        config.add_bar64(2, 256 << 20);
        Quiet(config)
    }
}

impl PciFunction for Quiet {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.0
    }

    fn bar_read(&mut self, _bar: usize, _offset: u64, _size: usize) -> u64 {
        0
    }

    fn bar_write(&mut self, _bar: usize, _offset: u64, _size: usize, _value: u64) {}

    // Nothing to remember but the configuration space, which the host keeps.
    fn save(&mut self, _w: &mut Writer) -> Result<(), String> {
        Ok(())
    }

    fn restore(&mut self, _r: &mut Reader) -> Result<(), String> {
        Ok(())
    }
}
