//! What CPUID answers: x86-64-v2, an Intel processor with no AVX.

use crate::mmu::PHYSICAL_BITS;
use crate::state::{Cpu, Mode};
use crate::sys::TSC_HZ;

const fn bits(of: &[u32]) -> u32 {
    let (mut v, mut i) = (0, 0);
    while i < of.len() {
        v |= 1 << of[i];
        i += 1;
    }
    v
}

/// Leaf 1, ECX: SSE3, PCLMULQDQ, SSSE3, CMPXCHG16B, PCID, SSE4.1, SSE4.2, POPCNT, AES.
const FEATURES_C: u32 = bits(&[0, 1, 9, 13, 17, 19, 20, 23, 25]);
/// Leaf 1, EDX: FPU, DE, PSE, TSC, MSR, PAE, MCE, CX8, SEP, PGE, MCA, CMOV, PAT, PSE36, CLFSH, MMX,
/// FXSR, SSE, SSE2.
const FEATURES_D: u32 = bits(&[0, 2, 3, 4, 5, 6, 7, 8, 11, 13, 14, 15, 16, 17, 19, 23, 24, 25, 26]);
const APIC: u32 = 1 << 9;
/// Leaf 1, ECX: the local APIC's timer can wait for a value of the time-stamp counter.
const TSC_DEADLINE: u32 = 1 << 24;

/// Twelve bytes of text in three registers.
fn text(s: &[u8; 16], at: usize) -> u32 {
    u32::from_le_bytes([s[at], s[at + 1], s[at + 2], s[at + 3]])
}

/// EAX, EBX, ECX and EDX for a leaf and subleaf.
pub(crate) fn cpuid(cpu: &Cpu, leaf: u32, sub: u32) -> [u32; 4] {
    const EXTENDED: u32 = 0x8000_0008;
    // With a local APIC come its timer and the clock's rate, so that nobody needs an older timer chip to
    // measure them.
    let has_apic = cpu.sys.apic_base & (1 << 11) != 0;
    let (apic, deadline) = if has_apic { (APIC, TSC_DEADLINE) } else { (0, 0) };
    let basic = if has_apic { 0x16 } else { 7 };
    let brand = [b"notvm x86-64 pro", b"cessor\0\0\0\0\0\0\0\0\0\0", &[0; 16]];
    match leaf {
        0 => [basic, u32::from_le_bytes(*b"Genu"), u32::from_le_bytes(*b"ntel"), u32::from_le_bytes(*b"ineI")],
        // Family 6, model 3: below model 3 SEP does not promise SYSENTER (SDM, SYSENTER). A CLFLUSH line of
        // 64 bytes, one logical processor.
        1 => [0x0000_0630, 0x0001_0800, FEATURES_C | deadline, FEATURES_D | apic],
        // SMEP, INVPCID and SMAP.
        7 if sub == 0 => [0, bits(&[7, 10, 20]), 0, 0],
        // The local APIC's timer runs on while the processor sleeps.
        6 if has_apic => [1 << 2, 0, 0, 0],
        // The time-stamp counter is the crystal's rate times 1 over 1.
        0x15 if has_apic => [1, 1, TSC_HZ, 0],
        // The base, highest and bus frequencies in MHz.
        0x16 if has_apic => [TSC_HZ / 1_000_000, TSC_HZ / 1_000_000, 100, 0],
        2..=7 => [0; 4],
        8..=0x16 if has_apic => [0; 4],
        0x8000_0000 => [EXTENDED, 0, 0, 0],
        0x8000_0001 => {
            // LAHF in 64-bit code; SYSCALL shows only there; NX, 1 GiB pages, RDTSCP, long mode.
            let syscall = if cpu.mode() == Mode::Long64 { 1 << 11 } else { 0 };
            [0, 0, 1, syscall | bits(&[20, 26, 27, 29])]
        }
        0x8000_0002..=0x8000_0004 => {
            let s = brand[(leaf - 0x8000_0002) as usize];
            [text(s, 0), text(s, 4), text(s, 8), text(s, 12)]
        }
        // 256 KiB of second-level cache in 64-byte lines.
        0x8000_0006 => [0, 0, 0x0100_6040, 0],
        // The time-stamp counter runs at one rate.
        0x8000_0007 => [0, 0, 0, 1 << 8],
        EXTENDED => [PHYSICAL_BITS | 48 << 8, 0, 0, 0],
        0x8000_0005 => [0; 4],
        // Past the last leaf an Intel processor answers as for the highest basic one.
        _ => cpuid(cpu, basic, sub),
    }
}
