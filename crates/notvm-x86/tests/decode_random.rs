//! The decoder takes any bytes: it must answer, never panic, and never claim more than it was given.

use notvm_x86::{decode, Mode};

/// xorshift64*: the same bytes on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Prefixes and escapes, so that random strings reach the longer encodings often.
const COMMON: [u8; 16] =
    [0x66, 0x67, 0xf0, 0xf2, 0xf3, 0x2e, 0x64, 0x40, 0x48, 0x4f, 0x0f, 0x0f, 0x38, 0x3a, 0xc4, 0x62];

#[test]
fn random_bytes_never_panic() {
    let mut random = Random(0x1234_5678_9abc_def1);
    for _ in 0..1_000_000 {
        let mut bytes = [0u8; 24];
        for chunk in bytes.chunks_mut(8) {
            chunk.copy_from_slice(&random.next().to_le_bytes());
        }
        let prefixes = random.next() % 18;
        for b in bytes.iter_mut().take(prefixes as usize) {
            if random.next().is_multiple_of(2) {
                *b = COMMON[(random.next() % 16) as usize];
            }
        }
        let given = (random.next() % 25) as usize;
        for mode in [Mode::Real16, Mode::Prot16, Mode::Prot32, Mode::Long64] {
            match decode(&bytes[..given], mode) {
                Ok(i) => {
                    assert!((1..=15).contains(&i.len), "{bytes:02x?}");
                    assert!(usize::from(i.len) <= given || i.op == notvm_x86::Op::TooLong, "{bytes:02x?}");
                    // The same bytes, cut to the instruction, decode to the same thing.
                    if i.op != notvm_x86::Op::TooLong {
                        assert_eq!(decode(&bytes[..usize::from(i.len)], mode), Ok(i), "{bytes:02x?}");
                        assert!(decode(&bytes[..usize::from(i.len) - 1], mode).is_err(), "{bytes:02x?}");
                    }
                }
                Err(_) => assert!(given < 15, "{bytes:02x?}"),
            }
        }
    }
}
