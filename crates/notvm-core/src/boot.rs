//! Direct Linux boot (arm64 Image + FDT).
use crate::fb::FB_BASE;
use crate::fdt::Fdt;
use crate::mem::GuestRam;
use crate::topology::{mpidr, CLUSTER_CPUS, L1D, L1I, L2};

pub const FLASH_BASE: u64 = 0x0;
pub const FLASH_SIZE: u64 = 0x0400_0000; // 64 MiB code flash; the variable store follows at 0x0400_0000
/// NOR flash holding the UEFI variables: variable store, write journal and spare, 256 KiB each, rounded up.
pub const NVRAM_BASE: u64 = FLASH_BASE + FLASH_SIZE;
pub const NVRAM_SIZE: u64 = 0x10_0000;
pub const RAM_BASE: u64 = 0x8_0000_0000;
/// A second, small bank of RAM below 4 GiB, for firmware boots: GRUB 2.16 finds no memory on a machine that has all of
/// it high up. Not where QEMU's `virt` starts its RAM.
pub const LOW_RAM_BASE: u64 = 0x5000_0000;

/// How much of a machine's memory goes to the low bank: a quarter, up to what fits below the devices.
pub const fn low_ram_size(total: usize) -> usize {
    let quarter = total / 4;
    let most = 0x3000_0000;
    // Whole 2 MiB, which both the Mac's pages and the guest's large ones divide.
    (if quarter < most { quarter } else { most }) & !0x1f_ffff
}
pub const GIC_DIST_BASE: u64 = 0x2_0000_0000;
pub const GIC_REDIST_BASE: u64 = 0x2_0010_0000;
pub const UART_BASE: u64 = 0x2_0100_0000;
/// Each processor's redistributor is 128 KiB, one after another from [`GIC_REDIST_BASE`]; more than this many would
/// run into the UART.
pub const MAX_CPUS: u32 = ((UART_BASE - GIC_REDIST_BASE) / 0x2_0000) as u32;
/// The GIC's message frame (GICv2m registers): a device writes an interrupt number here to raise it (MSI).
pub const GIC_MSI_BASE: u64 = 0x2_0400_0000;
/// The interrupts set aside for messages, clear of the wired ones below.
pub const MSI_INTID_BASE: u32 = 128;
pub const MSI_INTID_COUNT: u32 = 64;
// Below 4 GiB: EDK2's PL031 driver keeps the base in a 32-bit PCD.
pub const RTC_BASE: u64 = 0x9000_0000;
/// Registers behind the ACPI battery and adapter (see `acpi/dsdt.asl`, which has the same address).
pub const BATTERY_BASE: u64 = 0x9001_0000;
/// TPM 2.0 registers (see `acpi/tpm.asl`).
pub const TPM_BASE: u64 = 0x9004_0000;
pub const RTC_SPI: u32 = 2; // GIC INTID 34
pub const UART_SPI: u32 = 1; // GIC INTID 33
pub const PCIE_ECAM_BASE: u64 = 0x2_8000_0000;
pub const PCIE_ECAM_SIZE: u64 = 0x0100_0000;
pub const PCIE_MMIO_BASE: u64 = 0xa000_0000;
pub const PCIE_MMIO_SIZE: u64 = 0x4000_0000;
/// Where PCI memory too big for the 32-bit window goes (the graphics adapter's Vulkan window), between the ECAM and
/// RAM. Nothing is mapped there unless a guest asks. The DSDT (`acpi/dsdt.asl`) has the same numbers.
pub const PCIE_MMIO64_BASE: u64 = 0x4_0000_0000;
// Room for a 4 GiB BAR, which sits on a 4 GiB boundary, beside the other devices' 64-bit BARs.
pub const PCIE_MMIO64_SIZE: u64 = 0x2_0000_0000;
pub const PCIE_IO_BASE: u64 = 0x2_0200_0000;
pub const PCIE_IO_SIZE: u64 = 0x1_0000;
pub const PCIE_NVME_DEV: u32 = 1;
pub const PCIE_NVME_SPI: u32 = 3; // GIC INTID 35
pub const PCIE_NIC_DEV: u32 = 2;
pub const PCIE_NIC_SPI: u32 = 4; // GIC INTID 36
pub const PCIE_XHCI_DEV: u32 = 3;
pub const PCIE_XHCI_SPI: u32 = 5; // GIC INTID 37
pub const PCIE_GPU_DEV: u32 = 4;
pub const PCIE_GPU_SPI: u32 = 6; // GIC INTID 38
pub const PCIE_AUDIO_DEV: u32 = 5;
pub const PCIE_AUDIO_SPI: u32 = 7; // GIC INTID 39
pub const PCIE_SHARE_DEV: u32 = 6;
pub const PCIE_SHARE_SPI: u32 = 8; // GIC INTID 40
pub const PCIE_BALLOON_DEV: u32 = 7;
pub const PCIE_BALLOON_SPI: u32 = 10; // GIC INTID 42
/// A second NVMe drive, as laptops with two M.2 slots have.
pub const PCIE_NVME2_DEV: u32 = 8;
pub const PCIE_NVME2_SPI: u32 = 11; // GIC INTID 43
/// Pulsed when the power button is pressed (see `acpi/dsdt.asl`).
pub const POWER_BUTTON_SPI: u32 = 9; // GIC INTID 41
/// Pulsed when the power adapter goes in or out, on a machine with `acpi/power.asl`, which has the same number.
pub const POWER_CHANGE_SPI: u32 = 12; // GIC INTID 44

const INITRD_OFFSET: u64 = 0x0400_0000; // 64 MiB into RAM
const DTB_OFFSET: u64 = 0x0800_0000; // 128 MiB into RAM
/// Where the firmware table pack (ACPI + SMBIOS) lives, 144 MiB into RAM. At most `TABLES_MAX` bytes.
pub const TABLES_OFFSET: u64 = 0x0900_0000;
pub const TABLES_MAX: usize = 0x10_0000;

pub struct BootInfo {
    pub entry: u64,
    pub dtb: u64,
}

pub struct BootConfig<'a> {
    pub kernel: &'a [u8],
    pub initrd: Option<&'a [u8]>,
    pub cmdline: &'a str,
    pub cpus: u32,
    /// PCI slots with an interrupt: (device number, GIC SPI). Empty means no PCIe host in the device tree.
    pub pcie_irqs: Vec<(u32, u32)>,
    /// Offer the window at [`PCIE_MMIO64_BASE`] too. The firmware then puts every 64-bit BAR there, so it is only
    /// offered when a device needs the room.
    pub pcie64: bool,
    pub dist_size: u64,
    pub redist_size: u64,
    /// Firmware table pack (see `tablepack`); advertised in the device tree when present.
    pub tables: Option<&'a [u8]>,
    /// Framebuffer size in pixels (see `fb`); advertised in the device tree when present.
    pub screen: Option<(u32, u32)>,
    /// There is a variable flash at [`NVRAM_BASE`] (firmware boots).
    pub nvram: bool,
    /// There is a TPM at [`TPM_BASE`].
    pub tpm: bool,
    /// The firmware should enroll its keys and turn Secure Boot on.
    pub secure_boot: bool,
    /// The processors have the hypervisor's level, so the interrupt controller has its maintenance interrupt to name.
    pub nested: bool,
}

/// Load a position-independent, device-tree-driven UEFI image (EDK2 `ArmVirtKvmTool`) at the
/// start of RAM and hand it the DTB in x0, the way a bootloader would.
pub fn load_firmware(ram: &GuestRam, image: &[u8], cfg: &BootConfig) -> Result<BootInfo, String> {
    if image.len() as u64 > DTB_OFFSET {
        return Err("firmware image too large for fixed layout".into());
    }
    ram.write(RAM_BASE, image);
    if let Some(t) = cfg.tables {
        if t.len() > TABLES_MAX {
            return Err("table pack too large".into());
        }
        ram.write(RAM_BASE + TABLES_OFFSET, t);
    }
    let dtb = build_dtb(ram, cfg, None);
    let dtb_addr = RAM_BASE + DTB_OFFSET;
    ram.write(dtb_addr, &dtb);
    Ok(BootInfo { entry: RAM_BASE, dtb: dtb_addr })
}

pub fn load(ram: &GuestRam, cfg: &BootConfig) -> Result<BootInfo, String> {
    if cfg.kernel.len() < 64 || &cfg.kernel[0x38..0x3c] != b"ARM\x64" {
        return Err("kernel is not an arm64 Image (missing ARM\\x64 magic)".into());
    }
    let text_offset = u64::from_le_bytes(cfg.kernel[8..16].try_into().unwrap());
    let image_size = u64::from_le_bytes(cfg.kernel[16..24].try_into().unwrap());
    let entry = RAM_BASE + text_offset;
    ram.write(entry, cfg.kernel);
    let image_end = entry + image_size.max(cfg.kernel.len() as u64);
    if image_end > RAM_BASE + INITRD_OFFSET {
        return Err("kernel too large for fixed layout".into());
    }

    let mut initrd_range = None;
    if let Some(rd) = cfg.initrd {
        let start = RAM_BASE + INITRD_OFFSET;
        if INITRD_OFFSET + rd.len() as u64 > DTB_OFFSET {
            return Err("initrd too large for fixed layout".into());
        }
        ram.write(start, rd);
        initrd_range = Some((start, start + rd.len() as u64));
    }

    let dtb = build_dtb(ram, cfg, initrd_range);
    let dtb_addr = RAM_BASE + DTB_OFFSET;
    ram.write(dtb_addr, &dtb);
    Ok(BootInfo { entry, dtb: dtb_addr })
}

fn build_dtb(ram: &GuestRam, cfg: &BootConfig, initrd: Option<(u64, u64)>) -> Vec<u8> {
    const GIC_PHANDLE: u32 = 1;
    const MSI_PHANDLE: u32 = 3;
    const CLK_PHANDLE: u32 = 2;
    const L2_PHANDLE: u32 = 0x10; // + cluster number
    const CPU_PHANDLE: u32 = 0x100; // + CPU number
    let mut f = Fdt::new();
    f.begin_node("");
    f.prop_u32("#address-cells", 2);
    f.prop_u32("#size-cells", 2);
    f.prop_strs("compatible", &["generic,armv8-workstation"]);
    f.prop_strs("model", &["ARMv8 Workstation"]);
    f.prop_u32("interrupt-parent", GIC_PHANDLE);

    f.begin_node("chosen");
    f.prop_strs("bootargs", &[cfg.cmdline]);
    if let Some((s, e)) = initrd {
        f.prop_u64("linux,initrd-start", s);
        f.prop_u64("linux,initrd-end", e);
    }
    // Asks the firmware to enroll its keys (NotvmSecureBootDxe).
    if cfg.secure_boot {
        f.prop_empty("notvm,secure-boot");
    }
    if let Some((width, height)) = cfg.screen {
        // Linux drives this directly; the firmware's NotvmDisplayDxe turns it into UEFI graphics output.
        f.prop_u32("#address-cells", 2);
        f.prop_u32("#size-cells", 2);
        f.prop_empty("ranges");
        f.begin_node(&format!("framebuffer@{FB_BASE:x}"));
        f.prop_strs("compatible", &["simple-framebuffer"]);
        let size = width * height * 4;
        f.prop_cells("reg", &[(FB_BASE >> 32) as u32, FB_BASE as u32, 0, size]);
        f.prop_u32("width", width);
        f.prop_u32("height", height);
        f.prop_u32("stride", width * 4);
        f.prop_strs("format", &["x8r8g8b8"]);
        f.end_node();
    }
    f.end_node();

    // The main bank is named first: the firmware makes its home in the first one it finds.
    for (base, size) in ram.banks().into_iter().filter(|&(_, size)| size > 0) {
        f.begin_node(&format!("memory@{base:x}"));
        f.prop_strs("device_type", &["memory"]);
        f.prop_cells("reg", &[(base >> 32) as u32, base as u32, (size as u64 >> 32) as u32, size as u32]);
        f.end_node();
    }

    f.begin_node("cpus");
    f.prop_u32("#address-cells", 1);
    f.prop_u32("#size-cells", 0);
    for i in 0..cfg.cpus {
        // Node name and `reg` are the processor's affinity, which is what PSCI is given to start it.
        let affinity = mpidr(i) as u32;
        f.begin_node(&format!("cpu@{affinity:x}"));
        f.prop_strs("device_type", &["cpu"]);
        f.prop_strs("compatible", &["arm,arm-v8"]);
        f.prop_u32("reg", affinity);
        f.prop_strs("enable-method", &["psci"]);
        for (prefix, cache) in [("d", &L1D), ("i", &L1I)] {
            f.prop_u32(&format!("{prefix}-cache-size"), cache.size);
            f.prop_u32(&format!("{prefix}-cache-line-size"), cache.line as u32);
            f.prop_u32(&format!("{prefix}-cache-sets"), cache.sets());
        }
        f.prop_u32("next-level-cache", L2_PHANDLE + i / CLUSTER_CPUS);
        f.prop_u32("phandle", CPU_PHANDLE + i);
        f.end_node();
    }
    f.begin_node("cpu-map");
    for cluster in 0..cfg.cpus.div_ceil(CLUSTER_CPUS) {
        f.begin_node(&format!("cluster{cluster}"));
        for core in 0..CLUSTER_CPUS.min(cfg.cpus - cluster * CLUSTER_CPUS) {
            f.begin_node(&format!("core{core}"));
            f.prop_u32("cpu", CPU_PHANDLE + cluster * CLUSTER_CPUS + core);
            f.end_node();
        }
        f.end_node();
    }
    f.end_node();
    f.end_node();

    for cluster in 0..cfg.cpus.div_ceil(CLUSTER_CPUS) {
        f.begin_node(&format!("l2-cache{cluster}"));
        f.prop_strs("compatible", &["cache"]);
        f.prop_u32("cache-level", 2);
        f.prop_empty("cache-unified");
        f.prop_u32("cache-size", L2.size);
        f.prop_u32("cache-line-size", L2.line as u32);
        f.prop_u32("cache-sets", L2.sets());
        f.prop_u32("phandle", L2_PHANDLE + cluster);
        f.end_node();
    }

    // The firmware looks its variable store up by this label (and hides it from the OS it boots).
    if cfg.nvram {
        f.begin_node(&format!("flash@{NVRAM_BASE:x}"));
        f.prop_strs("compatible", &["cfi-flash"]);
        f.prop_strs("label", &["System-firmware"]);
        f.prop_cells("reg", &[(NVRAM_BASE >> 32) as u32, NVRAM_BASE as u32, 0, NVRAM_SIZE as u32]);
        f.prop_u32("bank-width", 4);
        f.end_node();
    }

    if cfg.tpm {
        f.begin_node(&format!("tpm@{TPM_BASE:x}"));
        f.prop_strs("compatible", &["tcg,tpm-crb"]);
        f.prop_cells("reg", &[(TPM_BASE >> 32) as u32, TPM_BASE as u32, 0, 0x1000]);
        f.end_node();
    }

    f.begin_node("psci");
    f.prop_strs("compatible", &["arm,psci-1.0", "arm,psci-0.2"]);
    f.prop_strs("method", &["smc"]);
    f.end_node();

    f.begin_node("timer");
    f.prop_strs("compatible", &["arm,armv8-timer"]);
    // PPIs: secure phys (13), non-secure phys (14), virtual (11), hyp (10); level-low.
    f.prop_cells("interrupts", &[1, 13, 4, 1, 14, 4, 1, 11, 4, 1, 10, 4]);
    f.prop_empty("always-on");
    f.end_node();

    f.begin_node(&format!("intc@{:x}", GIC_DIST_BASE));
    f.prop_strs("compatible", &["arm,gic-v3"]);
    if cfg.nested {
        // The virtual interface's maintenance interrupt, PPI 9 (INTID 25), which a hypervisor in the guest needs.
        f.prop_cells("interrupts", &[1, 9, 4]);
    }
    f.prop_u32("#interrupt-cells", 3);
    f.prop_empty("interrupt-controller");
    f.prop_u32("#address-cells", 2);
    f.prop_u32("#size-cells", 2);
    let redist_total = cfg.redist_size * cfg.cpus as u64;
    f.prop_cells(
        "reg",
        &[
            (GIC_DIST_BASE >> 32) as u32,
            GIC_DIST_BASE as u32,
            (cfg.dist_size >> 32) as u32,
            cfg.dist_size as u32,
            (GIC_REDIST_BASE >> 32) as u32,
            GIC_REDIST_BASE as u32,
            (redist_total >> 32) as u32,
            redist_total as u32,
        ],
    );
    f.prop_u32("phandle", GIC_PHANDLE);
    // The message frame (GICv2m registers) for MSI.
    f.prop_empty("ranges");
    f.begin_node(&format!("v2m@{:x}", GIC_MSI_BASE));
    f.prop_strs("compatible", &["arm,gic-v2m-frame"]);
    f.prop_empty("msi-controller");
    f.prop_cells("reg", &[(GIC_MSI_BASE >> 32) as u32, GIC_MSI_BASE as u32, 0, 0x1000]);
    f.prop_u32("arm,msi-base-spi", MSI_INTID_BASE);
    f.prop_u32("arm,msi-num-spis", MSI_INTID_COUNT);
    f.prop_u32("phandle", MSI_PHANDLE);
    f.end_node();
    f.end_node();

    f.begin_node("apb-pclk");
    f.prop_strs("compatible", &["fixed-clock"]);
    f.prop_u32("#clock-cells", 0);
    f.prop_u32("clock-frequency", 24_000_000);
    f.prop_strs("clock-output-names", &["clk24mhz"]);
    f.prop_u32("phandle", CLK_PHANDLE);
    f.end_node();

    f.begin_node(&format!("serial@{:x}", UART_BASE));
    f.prop_strs("compatible", &["arm,pl011", "arm,primecell"]);
    f.prop_cells("reg", &[(UART_BASE >> 32) as u32, UART_BASE as u32, 0, 0x1000]);
    f.prop_cells("interrupts", &[0, UART_SPI, 4]);
    f.prop_cells("clocks", &[CLK_PHANDLE, CLK_PHANDLE]);
    f.prop_strs("clock-names", &["uartclk", "apb_pclk"]);
    f.end_node();

    f.begin_node(&format!("rtc@{:x}", RTC_BASE));
    f.prop_strs("compatible", &["arm,pl031", "arm,primecell"]);
    f.prop_cells("reg", &[(RTC_BASE >> 32) as u32, RTC_BASE as u32, 0, 0x1000]);
    f.prop_cells("interrupts", &[0, RTC_SPI, 4]);
    f.prop_cells("clocks", &[CLK_PHANDLE]);
    f.prop_strs("clock-names", &["apb_pclk"]);
    f.end_node();

    if let Some(t) = cfg.tables {
        // Read by the firmware's NotvmTablesDxe driver; Linux ignores it.
        let base = RAM_BASE + TABLES_OFFSET;
        f.begin_node(&format!("notvm-tables@{base:x}"));
        f.prop_strs("compatible", &["notvm,tables"]);
        f.prop_cells("reg", &[(base >> 32) as u32, base as u32, 0, t.len() as u32]);
        f.end_node();
    }

    if !cfg.pcie_irqs.is_empty() {
        f.begin_node(&format!("pcie@{:x}", PCIE_ECAM_BASE));
        f.prop_strs("compatible", &["pci-host-ecam-generic"]);
        f.prop_u32("msi-parent", MSI_PHANDLE);
        f.prop_strs("device_type", &["pci"]);
        f.prop_u32("#address-cells", 3);
        f.prop_u32("#size-cells", 2);
        f.prop_cells("bus-range", &[0, 0xf]);
        f.prop_cells("reg", &[(PCIE_ECAM_BASE >> 32) as u32, PCIE_ECAM_BASE as u32, 0, PCIE_ECAM_SIZE as u32]);
        let mut ranges = vec![
            0x0100_0000,
            0,
            0,
            (PCIE_IO_BASE >> 32) as u32,
            PCIE_IO_BASE as u32,
            0,
            PCIE_IO_SIZE as u32, // I/O space
            0x0200_0000,
            0,
            PCIE_MMIO_BASE as u32,
            0,
            PCIE_MMIO_BASE as u32,
            0,
            PCIE_MMIO_SIZE as u32,
        ];
        if cfg.pcie64 {
            ranges.extend([
                0x0300_0000, // 64-bit memory
                (PCIE_MMIO64_BASE >> 32) as u32,
                PCIE_MMIO64_BASE as u32,
                (PCIE_MMIO64_BASE >> 32) as u32,
                PCIE_MMIO64_BASE as u32,
                (PCIE_MMIO64_SIZE >> 32) as u32,
                PCIE_MMIO64_SIZE as u32,
            ]);
        }
        f.prop_cells("ranges", &ranges);
        f.prop_u32("#interrupt-cells", 1);
        f.prop_cells("interrupt-map-mask", &[0xf800, 0, 0, 7]);
        // INTA of each slot -> GIC SPI, level high.
        let map: Vec<u32> =
            cfg.pcie_irqs.iter().flat_map(|&(dev, spi)| [dev << 11, 0, 0, 1, GIC_PHANDLE, 0, 0, 0, spi, 4]).collect();
        f.prop_cells("interrupt-map", &map);
        f.prop_empty("dma-coherent");
        f.end_node();
    }

    f.end_node();
    f.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name and `reg` of every node in the device tree that is a processor.
    fn processors(dtb: &[u8]) -> Vec<(String, u32)> {
        let word = |o: usize| u32::from_be_bytes(dtb[o..o + 4].try_into().unwrap());
        let text = |o: usize| std::str::from_utf8(&dtb[o..o + dtb[o..].iter().position(|&b| b == 0).unwrap()]).unwrap();
        let (mut at, strings) = (word(8) as usize, word(12) as usize);
        let (mut node, mut found) = ("", Vec::new());
        loop {
            let token = word(at);
            at += 4;
            match token {
                1 => {
                    node = text(at);
                    at += (node.len() + 1).next_multiple_of(4);
                }
                3 => {
                    let (len, name) = (word(at) as usize, text(strings + word(at + 4) as usize));
                    if node.starts_with("cpu@") && name == "reg" {
                        found.push((node.to_string(), word(at + 8)));
                    }
                    at += 8 + len.next_multiple_of(4);
                }
                9 => return found,
                _ => {}
            }
        }
    }

    #[test]
    fn processor_nodes_carry_their_affinity() {
        let ram = GuestRam::new(RAM_BASE, 16 << 20);
        let cfg = BootConfig {
            kernel: &[],
            initrd: None,
            cmdline: "",
            cpus: 34,
            pcie_irqs: Vec::new(),
            pcie64: false,
            dist_size: 0x1_0000,
            redist_size: 0x2_0000,
            tables: None,
            screen: None,
            nvram: false,
            tpm: false,
            secure_boot: false,
            nested: false,
        };
        let found = processors(&build_dtb(&ram, &cfg, None));
        assert_eq!(found.len(), 34);
        assert_eq!(found[15], ("cpu@f".to_string(), 0xf));
        assert_eq!(found[16], ("cpu@100".to_string(), 0x100));
        assert_eq!(found[33], ("cpu@201".to_string(), 0x201));
        // The maintenance interrupt is named only for a machine whose guest can use it.
        let cells: Vec<u8> = [1u32, 9, 4].iter().flat_map(|c| c.to_be_bytes()).collect();
        let named = |blob: Vec<u8>| blob.windows(cells.len()).any(|w| w == cells.as_slice());
        assert!(!named(build_dtb(&ram, &cfg, None)));
        assert!(named(build_dtb(&ram, &BootConfig { nested: true, ..cfg }, None)));
    }
}
