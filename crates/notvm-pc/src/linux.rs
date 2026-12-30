//! The start of a Linux kernel without firmware: a bzImage entered at its 64-bit entry, as
//! Documentation/arch/x86/boot.rst of the kernel has it.
//!
//! What this puts in RAM below 640 KiB is at fixed places, and the kernel is done with it before it takes
//! the memory: the GDT at 0x1000, the RNG seed at 0x2000, the zero page at 0x7000, page tables that map the
//! first 4 GiB to themselves from 0x9000 to 0xf000, and the command line from 0x20000. The kernel goes to
//! its preferred address, the initramfs as high in RAM as it may.

use std::io::Read;

use notvm_x86::state::{CS, DS, ES, FS, GS, RSI, RSP, SS};
use notvm_x86::sys::{attr, Table};
use notvm_x86::{Invalidate, Memory, Segment};

use crate::machine::Machine;
use crate::{map, tables};

const PAGE: u64 = 4096;

const GDT: u64 = 0x1000;
const SEED: u64 = 0x2000;
const STACK: u64 = 0x7000;
const ZERO_PAGE: u64 = 0x7000;
const PML4: u64 = 0x9000;
const PDPT: u64 = 0xa000;
const PD: u64 = 0xb000;
const COMMAND_LINE: u64 = 0x2_0000;
/// Where conventional memory ends; above it a PC has its BIOS data and ROM.
const LOW_END: u64 = 0x9_fc00;
const HIGH: u64 = 0x10_0000;

/// `__BOOT_CS` and `__BOOT_DS`.
const BOOT_CS: u16 = 0x10;
const BOOT_DS: u16 = 0x18;
/// Flat 64-bit code and flat data, at the selectors above.
const DESCRIPTORS: [u64; 4] = [0, 0, 0x00af_9b00_0000_ffff, 0x00cf_9300_0000_ffff];

const SETUP_RNG_SEED: u32 = 9;
const E820_RAM: u32 = 1;
const E820_RESERVED: u32 = 2;

/// What of the setup header of a bzImage is needed here.
struct Header<'a> {
    /// The header as it goes into the zero page, from offset 0x1f1.
    bytes: &'a [u8],
    /// What is after the real-mode part: the protected-mode kernel.
    payload: &'a [u8],
    load: u64,
    /// How much memory from `load` the kernel uses before it knows the memory map.
    size: u64,
    initrd_max: u64,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

fn header<'a>(kernel: &'a [u8], command_line: &str) -> Result<Header<'a>, String> {
    let not = |why: &str| Err(format!("not a kernel that can be started here: {why}"));
    if kernel.len() < 0x268 || u16_at(kernel, 0x1fe) != 0xaa55 || &kernel[0x202..0x206] != b"HdrS" {
        return not("no setup header of a bzImage");
    }
    let version = u16_at(kernel, 0x206);
    let end = 0x202 + usize::from(kernel[0x201]);
    // 2.12 has `xloadflags`, and its header reaches past `init_size`.
    if version < 0x020c || end < 0x264 || end > kernel.len() {
        return not("its boot protocol is older than 2.12");
    }
    if kernel[0x211] & 1 == 0 {
        return not("it is not loaded high");
    }
    if u16_at(kernel, 0x236) & 1 == 0 {
        return not("it has no 64-bit entry");
    }
    if kernel[0x234] == 0 {
        return not("it is not relocatable");
    }
    let sectors = match kernel[0x1f1] {
        0 => 4,
        n => usize::from(n),
    };
    let payload = kernel.get((sectors + 1) * 512..).unwrap_or(&[]);
    let (load, size) = (u64_at(kernel, 0x258), u64::from(u32_at(kernel, 0x260)));
    let align = u64::from(u32_at(kernel, 0x230));
    if !align.is_power_of_two() || load % align != 0 || load % PAGE != 0 || load < HIGH {
        return not("its preferred address does not fit its alignment");
    }
    // The 64-bit entry is 0x200 bytes in.
    if payload.len() <= 0x200 || payload.len() as u64 > size {
        return not("its size does not fit what its header says");
    }
    let most = u32_at(kernel, 0x238) as usize;
    if command_line.len() > most || command_line.len() as u64 >= LOW_END - COMMAND_LINE {
        return Err(format!("the command line is longer than the {most} bytes this kernel takes"));
    }
    if command_line.contains('\0') {
        return Err("the command line holds a zero byte".into());
    }
    Ok(Header { bytes: &kernel[0x1f1..end.min(0x290)], payload, load, size, initrd_max: u32_at(kernel, 0x22c).into() })
}

/// Where the initramfs goes: page aligned, as high as RAM and the kernel allow, above the kernel.
fn place_initramfs(header: &Header, ram: u64, length: u64) -> Result<u64, String> {
    let kernel_end = header.load.checked_add(header.size).filter(|&end| end <= ram);
    let Some(kernel_end) = kernel_end else {
        return Err(format!("{} MiB of RAM are too few for this kernel", ram >> 20));
    };
    let top = ram.min(header.initrd_max.saturating_add(1));
    top.checked_sub(length)
        .map(|at| at & !(PAGE - 1))
        .filter(|&at| at >= kernel_end)
        .ok_or_else(|| format!("{} MiB of RAM are too few for this kernel and initramfs", ram >> 20))
}

fn put(ram: &mut [u8], at: u64, bytes: &[u8]) {
    ram[at as usize..][..bytes.len()].copy_from_slice(bytes);
}

/// Put a kernel, its initramfs and command line into a new machine's RAM with the ACPI tables, and the
/// processor at the kernel's entry. The kernel's random numbers are seeded from the host's.
pub fn load(machine: &mut Machine, kernel: &[u8], initramfs: &[u8], command_line: &str) -> Result<(), String> {
    let mut seed = [0; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .map_err(|e| format!("no random seed for the kernel: {e}"))?;
    load_with_seed(machine, kernel, initramfs, command_line, &seed)
}

/// [`load`] with the seed given, so that a machine does the same at every start.
pub fn load_with_seed(
    machine: &mut Machine,
    kernel: &[u8],
    initramfs: &[u8],
    command_line: &str,
    seed: &[u8; 32],
) -> Result<(), String> {
    let header = header(kernel, command_line)?;
    let ram = machine.ram_mut();
    let size = ram.len() as u64;
    let initrd = place_initramfs(&header, size, initramfs.len() as u64)?;
    // Nothing was written so far; from here on nothing fails.
    let rsdp = tables::write(ram);

    put(ram, header.load, header.payload);
    put(ram, initrd, initramfs);
    put(ram, COMMAND_LINE, command_line.as_bytes());
    put(ram, COMMAND_LINE + command_line.len() as u64, &[0]);
    for (n, descriptor) in DESCRIPTORS.iter().enumerate() {
        put(ram, GDT + 8 * n as u64, &descriptor.to_le_bytes());
    }

    // struct setup_data: the next one, the type, the length and the bytes.
    put(ram, SEED, &0u64.to_le_bytes());
    put(ram, SEED + 8, &SETUP_RNG_SEED.to_le_bytes());
    put(ram, SEED + 12, &(seed.len() as u32).to_le_bytes());
    put(ram, SEED + 16, seed);

    put(ram, PML4, &[0; 6 * PAGE as usize]);
    // Present and writable.
    put(ram, PML4, &(PDPT | 3).to_le_bytes());
    for n in 0..4 {
        put(ram, PDPT + 8 * n, &((PD + PAGE * n) | 3).to_le_bytes());
    }
    for n in 0..4 * 512u64 {
        // A page of 2 MiB.
        put(ram, PD + 8 * n, &((n << 21) | 0x83).to_le_bytes());
    }

    let zero = ZERO_PAGE;
    put(ram, zero, &[0; PAGE as usize]);
    put(ram, zero + 0x1f1, header.bytes);
    // A loader without a number of its own.
    put(ram, zero + 0x210, &[0xff]);
    put(ram, zero + 0x218, &(initrd as u32).to_le_bytes());
    put(ram, zero + 0x21c, &(initramfs.len() as u32).to_le_bytes());
    put(ram, zero + 0x228, &(COMMAND_LINE as u32).to_le_bytes());
    put(ram, zero + 0x250, &SEED.to_le_bytes());
    put(ram, zero + 0x070, &rsdp.to_le_bytes());
    let memory = [
        (0, LOW_END, E820_RAM),
        (map::TABLES, map::TABLES_END - map::TABLES, E820_RESERVED),
        (HIGH, size - HIGH, E820_RAM),
        // Linux uses the bus's configuration space in memory only if the map keeps it free.
        (map::ECAM, map::ECAM_SIZE, E820_RESERVED),
    ];
    put(ram, zero + 0x1e8, &[memory.len() as u8]);
    for (n, &(at, length, kind)) in memory.iter().enumerate() {
        let entry = zero + 0x2d0 + 20 * n as u64;
        put(ram, entry, &at.to_le_bytes());
        put(ram, entry + 8, &length.to_le_bytes());
        put(ram, entry + 16, &kind.to_le_bytes());
    }

    enter(machine, header.load + 0x200);
    Ok(())
}

/// The processor as the 64-bit boot protocol wants it: long mode on, interrupts off.
fn enter(machine: &mut Machine, entry: u64) {
    let cpu = &mut machine.cpu;
    // PE, MP, ET, NE, WP, AM and PG; PAE; LME and LMA.
    cpu.cr0 = 0x8005_0033;
    cpu.cr3 = PML4;
    cpu.cr4 = 1 << 5;
    cpu.efer = 1 << 8 | 1 << 10;
    cpu.flags = 2;
    let flat = attr::S | attr::P | attr::G;
    let data =
        Segment { selector: BOOT_DS, limit: u32::MAX, big: true, attr: flat | attr::DB | 3, ..Segment::default() };
    for n in [ES, SS, DS, FS, GS] {
        cpu.seg[n] = data;
    }
    cpu.seg[CS] =
        Segment { selector: BOOT_CS, limit: u32::MAX, long: true, attr: flat | attr::L | 0xb, ..Segment::default() };
    cpu.sys.gdtr = Table { base: GDT, limit: (8 * DESCRIPTORS.len() - 1) as u16 };
    cpu.sys.idtr = Table::default();
    cpu.gpr = [0; 16];
    cpu.gpr[RSI] = ZERO_PAGE;
    cpu.gpr[RSP] = STACK;
    cpu.rip = entry;
    machine.memory.invalidate(Invalidate::All);
}
