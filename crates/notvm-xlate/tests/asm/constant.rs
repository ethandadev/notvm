//! Constants: the moves against clang, and what `mov_imm` writes against what it was asked for.

use notvm_xlate::arm64::asm::*;

use crate::*;

#[test]
fn wide_moves() {
    let mut t = Table::new("wide");
    for size in [Size::W, Size::X] {
        for &op in Wide::ALL {
            let form = format!("{}.{size:?}", lower(op));
            let write = |a: &mut Asm, d: u8, part, shift| zr!(d, d => a.wide(op, size, d, part, shift));
            let text = |d, part: u32, shift: u32| format!("{} {}, #{part}, lsl #{shift}", lower(op), zr_name(size, d));
            for d in 0..32 {
                t.case(&form, text(d, 0x1234, 16), |a| write(a, d, 0x1234, 16));
            }
            for shift in (0..size.bits()).step_by(16) {
                for part in [0, 1, 0x8000, 0xffff] {
                    t.case(&form, text(1, part, shift), |a| write(a, 1, part, shift));
                }
            }
            for (part, shift) in [(0x10000, 0), (1, 8), (1, size.bits())] {
                t.refuse(text(1, part, shift), |a| write(a, 1, part, shift));
            }
        }
    }
    t.finish();
}

fn element(word: u32) -> u64 {
    let (n, immr, imms) = (word >> 22 & 1, word >> 16 & 63, word >> 10 & 63);
    let width = if n == 1 { 64 } else { 1 << (31 - (!imms & 63).leading_zeros()) };
    let ones = (imms & (width - 1)) + 1;
    let turn = immr & (width - 1);
    let run = (1u128 << ones) - 1;
    let turned = ((run >> turn | run << (width - turn)) & ((1u128 << width) - 1)) as u64;
    (0..64).step_by(width as usize).fold(0, |value, at| value | turned << at)
}

/// Runs the few instructions `mov_imm` writes on a register that starts with rubbish in it.
fn run(words: &[u32], register: u32) -> u64 {
    let mut x = 0xdead_beef_dead_beef_u64;
    for &word in words {
        assert_eq!(word & 31, register);
        let wide = word >> 31 == 1;
        let cut = |value: u64| if wide { value } else { u64::from(value as u32) };
        let source = |x: u64| {
            let number = word >> 5 & 31;
            assert!(number == 31 || number == register);
            if number == 31 {
                0
            } else {
                x
            }
        };
        let part = u64::from(word >> 5 & 0xffff) << (16 * (word >> 21 & 3));
        x = cut(match word & 0x7f80_0000 {
            0x1280_0000 => !part,
            0x5280_0000 => part,
            0x7280_0000 => x & !(0xffff << (16 * (word >> 21 & 3))) | part,
            0x1200_0000 => source(x) & element(word),
            0x3200_0000 => source(x) | element(word),
            0x5200_0000 => source(x) ^ element(word),
            _ => {
                // ORR Xd, Xd, Xd, LSL #32
                assert_eq!(word, 0xaa00_8000 | (register * 0x1_0021));
                x | x << 32
            }
        });
    }
    x
}

fn load(size: Size, value: u64) -> usize {
    let mut a = Asm::new();
    a.mov_imm(size, X5, value).unwrap();
    assert_eq!(run(a.words(), 5), value, "{value:#x} by {:08x?}", a.words());
    a.words().len()
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A logical immediate.
    fn logical(&mut self) -> u64 {
        let width = 2u32 << (self.next() % 6);
        let ones = 1 + self.next() as u32 % (width - 1);
        let turn = self.next() as u32 % width;
        let run = (1u128 << ones) - 1;
        let turned = ((run >> turn | run << (width - turn)) & ((1u128 << width) - 1)) as u64;
        (0..64).step_by(width as usize).fold(0, |value, at| value | turned << at)
    }

    /// Chunks of which many are all zeros or all ones, as addresses and masks have.
    fn chunky(&mut self) -> u64 {
        (0..4).fold(0, |value, at| {
            let chunk = match self.next() % 4 {
                0 => 0,
                1 => 0xffff,
                _ => self.next() & 0xffff,
            };
            value | chunk << (16 * at)
        })
    }
}

#[test]
fn constants_are_what_was_asked() {
    let mut random = Random(0x0123_4567_89ab_cdef);
    for value in [0, 1, 0xffff, 0x10000, u64::from(u32::MAX), u64::MAX, 1 << 63, !0x10000] {
        assert_eq!(load(Size::X, value), 1, "{value:#x}");
    }
    for _ in 0..3000 {
        for value in [random.next(), random.chunky(), random.logical()] {
            assert!(load(Size::X, value) <= 4);
            assert!(load(Size::W, u64::from(value as u32)) <= 2);
        }
    }
    let mut a = Asm::new();
    assert_eq!(a.mov_imm(Size::W, X1, 1 << 32), Err(Error::Immediate));
    assert!(a.words().is_empty());
}

#[test]
fn constants_take_no_more_than_they_need() {
    let mut random = Random(0xfeed_f00d_1234_5678);
    for _ in 0..2000 {
        let logical = random.logical();
        assert_eq!(load(Size::X, logical), 1, "{logical:#x}");

        // Every shape of two instructions, and of three, is found again.
        let at = 16 * (random.next() % 4);
        let patched = logical & !(0xffff << at) | (random.next() & 0xffff) << at;
        assert!(load(Size::X, patched) <= 2, "{patched:#x}");
        let other = random.logical();
        for value in [logical | other, logical & other, logical ^ other] {
            assert!(load(Size::X, value) <= 2, "{value:#x} of {logical:#x} and {other:#x}");
        }
        let moved = (random.next() & 0xffff) << at;
        for value in [moved ^ logical, !moved ^ logical] {
            assert!(load(Size::X, value) <= 2, "{value:#x}");
        }
        let half = u64::from(random.next() as u32 & 0xffff) << 8;
        let other_at = 16 * (random.next() % 4);
        let twice = patched & !(0xffff << other_at) | (random.next() & 0xffff) << other_at;
        assert!(load(Size::X, twice) <= 3, "{twice:#x}");
        let doubled = u64::from(random.next() as u32) * 0x1_0000_0001;
        assert!(load(Size::X, doubled) <= 3, "{doubled:#x}");
        assert!(load(Size::X, half * 0x1_0000_0001) <= 3);
    }
}
