//! Parts of a chipset that a system lists but has no work for: what `lspci` and Device Manager show of a laptop
//! before any driver comes into it.
use crate::pci::{PciConfig, PciFunction};
use notvm_core::hardware::V1_2;
use notvm_core::state::{Reader, Writer};

/// Intel's, and the maker of the laptop the profile describes.
const INTEL: u16 = 0x8086;
const LENOVO: u16 = 0x17aa;

/// The device ID of the sound controller of a machine that shows Intel's chipset: the audio function of the same
/// processor as the display function, 8086:51ca.
///
/// Linux drives that one only once Intel's graphics driver has answered it (`snd_hda_intel: couldn't bind with audio
/// component`), which next to a [`Quiet::display`] never happens, and there is no sound. So beside that function a
/// machine of [`V1_2`] or later shows an Intel laptop controller whose sound needs no graphics driver: Broadwell's,
/// 8086:9ca0. An older machine keeps what it had.
pub fn audio_id(hardware: u32, beside_the_display: bool) -> u16 {
    if beside_the_display && hardware >= V1_2 {
        0x9ca0
    } else {
        0x51ca
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_core::hardware::{V0_9, V1_0, V1_1};

    #[test]
    fn only_a_new_machine_with_the_quiet_display_has_the_other_sound_controller() {
        for old in [V0_9, V1_0, V1_1] {
            assert_eq!(audio_id(old, true), 0x51ca);
        }
        assert_eq!(audio_id(V1_2, true), 0x9ca0);
        assert_eq!(audio_id(V1_2, false), 0x51ca, "with --gpu, and on an Arm laptop, there is no such display");
    }
}
