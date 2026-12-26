//! DAA, DAS, AAA, AAS, AAM and AAD. No processor on a Mac runs them (they are gone from 64-bit
//! code), so they are held to what they are for: decimal arithmetic, over every pair of digits.

mod common;

use common::Ram;
use notvm_x86::flags::{AF, CF, ZF};
use notvm_x86::state::RAX;
use notvm_x86::{step, Cpu, Fault, Ports, Stop};

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

/// Run some 32-bit instructions with AX and flags given, and return AX and the flags.
fn run(code: &[u8], ax: u64, flags: u64) -> (u64, u64) {
    let mut ram = Ram(vec![0; 0x100]);
    ram.put(0, code);
    let mut cpu = Cpu::prot32();
    cpu.gpr[RAX] = ax;
    cpu.flags |= flags;
    while cpu.rip < code.len() as u64 {
        assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Ok(()));
    }
    (cpu.gpr[RAX] & 0xffff, cpu.flags)
}

/// Two decimal digits in a byte.
fn packed(n: u64) -> u64 {
    n / 10 * 16 + n % 10
}

#[test]
fn packed_decimal_adds_and_subtracts() {
    for a in 0..100 {
        for b in 0..100 {
            for c in 0..2 {
                // mov bl, imm8; adc al, bl; daa
                let (al, f) = run(&[0xb3, packed(b) as u8, 0x10, 0xd8, 0x27], packed(a), c * CF);
                let sum = a + b + c;
                assert_eq!((al & 0xff, f & CF != 0), (packed(sum % 100), sum > 99), "{a} + {b} + {c}");
                assert_eq!(f & ZF != 0, sum % 100 == 0);
                // sbb al, bl; das
                let (al, f) = run(&[0xb3, packed(b) as u8, 0x18, 0xd8, 0x2f], packed(a), c * CF);
                let (difference, borrow) = ((100 + a - b - c) % 100, a < b + c);
                assert_eq!((al & 0xff, f & CF != 0), (packed(difference), borrow), "{a} - {b} - {c}");
            }
        }
    }
}

#[test]
fn unpacked_decimal_adds_subtracts_multiplies_and_divides() {
    for a in 0..10 {
        for b in 0..10 {
            // add al, bl; aaa: a carry goes into AH.
            let (ax, f) = run(&[0xb3, b as u8, 0x00, 0xd8, 0x37], 0x0100 | a, 0);
            assert_eq!((ax >> 8, ax & 0xff), (1 + (a + b) / 10, (a + b) % 10), "{a} + {b}");
            assert_eq!(f & (CF | AF) == CF | AF, a + b > 9);
            // sub al, bl; aas: a borrow comes out of AH.
            let (ax, f) = run(&[0xb3, b as u8, 0x28, 0xd8, 0x3f], 0x0500 | a, 0);
            assert_eq!((ax >> 8, ax & 0xff), (5 - u64::from(a < b), (10 + a - b) % 10), "{a} - {b}");
            assert_eq!(f & CF != 0, a < b);
            // mul bl; aam, then aad puts the number together again.
            let (ax, _) = run(&[0xb3, b as u8, 0xf6, 0xe3, 0xd4, 0x0a], a, 0);
            assert_eq!(ax, (a * b / 10) << 8 | (a * b % 10), "{a} * {b}");
            let (ax, f) = run(&[0xd5, 0x0a], ax, 0);
            assert_eq!((ax, f & ZF != 0), (a * b, a * b == 0));
        }
    }
    // AAM's base is its immediate; zero divides by zero.
    assert_eq!(run(&[0xd4, 0x10], 0xab, 0).0, 0x0a0b);
    let mut ram = Ram(vec![0; 0x100]);
    ram.put(0, &[0xd4, 0x00]);
    assert_eq!(step(&mut Cpu::prot32(), &mut ram, &mut NoPorts), Err(Stop::Fault(Fault::De)));
}
