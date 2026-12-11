//! For MMIO the CPU does not describe. A data abort normally says which register and how many bytes (ESR.ISV);
//! for load and store pairs and for forms that also move the base register it does not, and the instruction has
//! to be fetched through the guest's own page tables and decoded.

/// The registers that say how the guest translates addresses.
pub struct Translation {
    pub sctlr: u64,
    pub tcr: u64,
    pub ttbr0: u64,
    pub ttbr1: u64,
}

impl Translation {
    /// Guest virtual to guest physical, as stage 1 of the MMU does it. `read` reads a descriptor from RAM.
    pub fn physical(&self, va: u64, read: impl Fn(u64) -> Option<u64>) -> Option<u64> {
        const ADDRESS: u64 = 0x0000_ffff_ffff_f000;
        if self.sctlr & 1 == 0 {
            return Some(va);
        }
        let high = va & (1 << 55) != 0;
        let (ttbr, size_offset, granule) = if high {
            let page = match (self.tcr >> 30) & 3 {
                1 => 14,
                3 => 16,
                _ => 12,
            };
            (self.ttbr1, (self.tcr >> 16) & 0x3f, page)
        } else {
            let page = match (self.tcr >> 14) & 3 {
                1 => 16,
                2 => 14,
                _ => 12,
            };
            (self.ttbr0, self.tcr & 0x3f, page)
        };
        let input = 64u32.checked_sub(size_offset as u32)?;
        if !(granule + 1..=48).contains(&input) {
            return None;
        }
        let stride = granule - 3;
        let start = 4 - (input - granule).div_ceil(stride);
        // The top table can be smaller than a page and aligned only to its size.
        let mut table = ttbr & 0x0000_ffff_ffff_fffe;
        for level in start..4 {
            let shift = granule + (3 - level) * stride;
            let index = (va >> shift) & ((1 << stride.min(input - shift)) - 1);
            let descriptor = read(table + index * 8)?;
            let offset = va & ((1u64 << shift) - 1);
            match (level, descriptor & 3) {
                (3, 3) => return Some((descriptor & ADDRESS & !((1 << shift) - 1)) | offset),
                (1 | 2, 1) => return Some((descriptor & ADDRESS & !((1 << shift) - 1)) | offset),
                (0..=2, 3) => table = descriptor & ADDRESS & !((1 << granule) - 1),
                _ => return None,
            }
        }
        None
    }
}

/// A load or store of one or two general registers.
#[derive(Debug, PartialEq)]
pub struct Access {
    pub load: bool,
    /// Bytes per register.
    pub size: usize,
    /// The second is there for pairs, and lies `size` bytes further on.
    pub regs: [Option<u32>; 2],
    /// A load that sign-extends, to 64 bits or (`false`) to 32.
    pub signed: Option<bool>,
    /// The base register and what is added to it afterwards.
    pub writeback: Option<(u32, i64)>,
}

fn signed_field(insn: u32, low: u32, bits: u32) -> i64 {
    ((insn >> low) as i64) << (64 - bits) >> (64 - bits)
}

/// Decode the forms a CPU reports no syndrome for. None for anything else, including a base register moved
/// through SP, which does not point at device registers.
pub fn decode(insn: u32) -> Option<Access> {
    let rt = insn & 0x1f;
    let rn = (insn >> 5) & 0x1f;
    let top = insn >> 30;
    // Load/store pair: x x 1 0 1 V=0 mode L imm7 Rt2 Rn Rt
    if insn & 0x3c00_0000 == 0x2800_0000 {
        let load = insn & (1 << 22) != 0;
        let (size, signed) = match (top, load) {
            (0, _) => (4, None),
            (1, true) => (4, Some(true)),
            (2, _) => (8, None),
            _ => return None,
        };
        let writeback = match (insn >> 23) & 7 {
            1 | 3 if rn != 31 => Some((rn, signed_field(insn, 15, 7) * size as i64)),
            0 | 2 => None,
            _ => return None,
        };
        return Some(Access { load, size, regs: [Some(rt), Some((insn >> 10) & 0x1f)], signed, writeback });
    }
    // Load/store register with a 9-bit immediate: size 1 1 1 V=0 0 0 opc 0 imm9 mode Rn Rt
    if insn & 0x3f20_0000 == 0x3800_0000 {
        let size = 1usize << top;
        let (load, signed) = match ((insn >> 22) & 3, top) {
            (0, _) => (false, None),
            (1, _) => (true, None),
            (2, 0..=2) => (true, Some(true)),
            (3, 0..=1) => (true, Some(false)),
            _ => return None,
        };
        let writeback = match (insn >> 10) & 3 {
            1 | 3 if rn != 31 => Some((rn, signed_field(insn, 12, 9))),
            0 => None,
            _ => return None,
        };
        return Some(Access { load, size, regs: [Some(rt), None], signed, writeback });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn pair(load: bool, size: usize, rt: u32, rt2: u32, writeback: Option<(u32, i64)>) -> Option<Access> {
        Some(Access { load, size, regs: [Some(rt), Some(rt2)], signed: None, writeback })
    }

    fn single(load: bool, size: usize, rt: u32, writeback: Option<(u32, i64)>) -> Option<Access> {
        Some(Access { load, size, regs: [Some(rt), None], signed: None, writeback })
    }

    // Encodings from `clang -c` + `objdump -d`.
    #[test]
    fn pairs() {
        assert_eq!(decode(0x2940_2548), pair(true, 4, 8, 9, None)); // ldp w8, w9, [x10]
        assert_eq!(decode(0xa901_0440), pair(false, 8, 0, 1, None)); // stp x0, x1, [x2, #16]
        assert_eq!(decode(0xa8c1_0861), pair(true, 8, 1, 2, Some((3, 16)))); // ldp x1, x2, [x3], #16
        assert_eq!(decode(0x29bf_0861), pair(false, 4, 1, 2, Some((3, -8)))); // stp w1, w2, [x3, #-8]!
    }

    #[test]
    fn writeback_singles() {
        assert_eq!(decode(0xb840_4528), single(true, 4, 8, Some((9, 4)))); // ldr w8, [x9], #4
        assert_eq!(decode(0x3800_1c41), single(false, 1, 1, Some((2, 1)))); // strb w1, [x2, #1]!
        assert_eq!(decode(0xf85f_8483), single(true, 8, 3, Some((4, -8)))); // ldr x3, [x4], #-8
        let sxtw = Access { signed: Some(true), ..single(true, 4, 1, Some((2, 4))).unwrap() };
        assert_eq!(decode(0xb880_4441), Some(sxtw)); // ldrsw x1, [x2], #4
    }

    #[test]
    fn other_instructions_are_refused() {
        assert_eq!(decode(0xd503_201f), None); // nop
        assert_eq!(decode(0x3dc0_0020), None); // ldr q0, [x1]
        assert_eq!(decode(0xb940_0128), None); // ldr w8, [x9]: has a syndrome
        assert_eq!(decode(0xb840_47e8), None); // ldr w8, [sp], #4
    }

    #[test]
    fn walks_four_kilobyte_tables() {
        // 48-bit addresses in both halves, 4 KiB pages.
        let t = Translation { sctlr: 1, tcr: 16 | (16 << 16) | (2 << 30), ttbr0: 0x1000, ttbr1: 0x1_0000 };
        let va = 0xffff_f801_d6c2_7520u64;
        let mut ram = HashMap::new();
        ram.insert(0x1_0000 + ((va >> 39) & 0x1ff) * 8, 0x2000u64 | 3);
        ram.insert(0x2000 + ((va >> 30) & 0x1ff) * 8, 0x3000 | 3);
        ram.insert(0x3000 + ((va >> 21) & 0x1ff) * 8, 0x4000 | 3);
        ram.insert(0x4000 + ((va >> 12) & 0x1ff) * 8, 0x0040_0000_8765_4000 | 3);
        let read = |a| ram.get(&a).copied();
        assert_eq!(t.physical(va, read), Some(0x8765_4520));
        assert_eq!(t.physical(0x1234, read), None);
        // A 2 MiB block one level up.
        let mut ram = ram.clone();
        ram.insert(0x3000 + ((va >> 21) & 0x1ff) * 8, 0x8020_0000 | 1);
        assert_eq!(t.physical(va, |a| ram.get(&a).copied()), Some(0x8020_0000 | (va & 0x1f_ffff)));
    }

    #[test]
    fn a_root_table_may_be_smaller_than_a_page() {
        // 47-bit addresses, as Windows uses: 256 entries at the top, 2 KiB aligned, with an ASID in TTBR.
        let t = Translation { sctlr: 1, tcr: 17 | (17 << 16) | (2 << 30), ttbr0: 0, ttbr1: 0x0040_0000_0000_1800 };
        let va = 0xffff_f802_1d92_7520u64;
        let mut ram = HashMap::new();
        ram.insert(0x1800 + ((va >> 39) & 0xff) * 8, 0x3000u64 | 3);
        ram.insert(0x3000 + ((va >> 30) & 0x1ff) * 8, 0x4000_0000 | 1);
        assert_eq!(t.physical(va, |a| ram.get(&a).copied()), Some(0x4000_0000 | (va & 0x3fff_ffff)));
    }

    #[test]
    fn addresses_are_physical_while_the_mmu_is_off() {
        let t = Translation { sctlr: 0, tcr: 0, ttbr0: 0, ttbr1: 0 };
        assert_eq!(t.physical(0x9004_0058, |_| None), Some(0x9004_0058));
    }
}
