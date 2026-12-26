//! A static 64-bit program, run from its first instruction to its exit with stand-ins for the two
//! system calls it makes. The same C built for the Mac printed tests/x86/recorded/program.txt.

use notvm_x86::state::{RAX, RCX, RDI, RDX, RSI, RSP};
use notvm_x86::{step, Access, Cpu, Fault, Memory, Ports};

const CODE: u64 = 0x1_0000_0000;
const RAM: u64 = 0x2_0000_0000;
const SYSTEM: u64 = 0x3_0000_0000;

struct Flat {
    code: Vec<u8>,
    ram: Vec<u8>,
}

impl Flat {
    fn at(&mut self, at: u64, size: u8) -> Result<&mut [u8], Fault> {
        let (bytes, from) = if at >= RAM { (&mut self.ram, at - RAM) } else { (&mut self.code, at.wrapping_sub(CODE)) };
        usize::try_from(from)
            .ok()
            .and_then(|from| bytes.get_mut(from..from.checked_add(size.into())?))
            .ok_or(Fault::Pf { addr: at, code: 0 })
    }
}

impl Memory for Flat {
    fn read(&mut self, _: &mut Cpu, at: u64, size: u8, _: Access) -> Result<u64, Fault> {
        let mut v = [0; 8];
        v[..usize::from(size)].copy_from_slice(self.at(at, size)?);
        Ok(u64::from_le_bytes(v))
    }

    fn write(&mut self, _: &mut Cpu, at: u64, size: u8, value: u64, _: Access) -> Result<(), Fault> {
        self.at(at, size)?.copy_from_slice(&value.to_le_bytes()[..usize::from(size)]);
        Ok(())
    }
}

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

#[test]
fn a_static_program_runs_to_its_exit() {
    let code = include_bytes!("../../../tests/x86/recorded/program.bin").to_vec();
    let expected = include_str!("../../../tests/x86/recorded/program.txt");
    // 64 KiB of scratch memory, then 64 KiB of stack.
    let mut mem = Flat { code, ram: vec![0; 0x2_0000] };
    let mut cpu = Cpu::long64();
    cpu.seg[1].selector = 3;
    // SYSCALL goes to an address that is only looked for, and the system call is done here.
    cpu.efer |= 1;
    cpu.sys.lstar = SYSTEM;
    cpu.rip = CODE;
    cpu.gpr[RDI] = RAM;
    cpu.gpr[RSP] = RAM + 0x2_0000 - 8;
    let mut printed = Vec::new();
    for _ in 0..50_000_000u32 {
        if let Err(stop) = step(&mut cpu, &mut mem, &mut NoPorts) {
            panic!("{stop:?} at {:#x}", cpu.rip);
        }
        if cpu.rip == SYSTEM {
            match cpu.gpr[RAX] {
                1 => {
                    let (from, length) = (cpu.gpr[RSI], cpu.gpr[RDX]);
                    for at in from..from + length {
                        printed.push(mem.read(&mut cpu, at, 1, Access::Read).unwrap() as u8);
                    }
                }
                60 => {
                    assert_eq!(String::from_utf8_lossy(&printed), expected);
                    return;
                }
                other => panic!("system call {other}"),
            }
            // Return as SYSRET would, staying at the program's level.
            (cpu.rip, cpu.flags) = (cpu.gpr[RCX], cpu.gpr[11]);
            cpu.seg = Cpu::long64().seg;
            cpu.seg[1].selector = 3;
        }
    }
    panic!("no exit");
}
