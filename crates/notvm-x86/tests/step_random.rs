//! Any bytes on any processor state: `step` answers and never panics.

use notvm_x86::{step, Access, Cpu, Fault, Memory, Ports};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Every address answers: with the instruction near RIP, else with noise; some fault.
struct Noise {
    code: [u8; 16],
    start: u64,
    random: Random,
}

impl Memory for Noise {
    fn read(&mut self, _: &mut Cpu, at: u64, _: u8, why: Access) -> Result<u64, Fault> {
        if why == Access::Fetch {
            return Ok(self.code[(at.wrapping_sub(self.start) % 16) as usize].into());
        }
        let v = self.random.next();
        if v.is_multiple_of(16) {
            Err(Fault::Pf { addr: at, code: 0 })
        } else {
            Ok(v)
        }
    }

    fn write(&mut self, _: &mut Cpu, at: u64, _: u8, _: u64, _: Access) -> Result<(), Fault> {
        if self.random.next().is_multiple_of(16) {
            Err(Fault::Pf { addr: at, code: 2 })
        } else {
            Ok(())
        }
    }
}

impl Ports for Random {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        self.next() as u32
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

#[test]
fn random_instructions_never_panic() {
    let mut r = Random(0x0bad_5eed_1234_5678);
    for i in 0..600_000 {
        let mut cpu = [Cpu::long64(), Cpu::prot32(), Cpu::real16()][i % 3].clone();
        for g in &mut cpu.gpr {
            *g = if r.next().is_multiple_of(4) { r.next() % 4 } else { r.next() };
        }
        cpu.flags = r.next();
        for s in &mut cpu.seg {
            s.base = r.next() as u32 as u64;
            s.selector = r.next() as u16;
        }
        cpu.rip = r.next() >> (r.next() % 64);
        let mut code = [0; 16];
        code[..8].copy_from_slice(&r.next().to_le_bytes());
        code[8..].copy_from_slice(&r.next().to_le_bytes());
        // Where the fetch starts: RIP in 64-bit code, CS's base and 32 bits of RIP below that.
        let start = if i % 3 == 0 {
            cpu.rip
        } else {
            cpu.rip &= u64::from(u32::MAX);
            cpu.seg[notvm_x86::state::CS].base.wrapping_add(cpu.rip) & u64::from(u32::MAX)
        };
        let mut mem = Noise { code, start, random: Random(r.next() | 1) };
        let mut ports = Random(r.next() | 1);
        let _ = step(&mut cpu, &mut mem, &mut ports);
    }
}
