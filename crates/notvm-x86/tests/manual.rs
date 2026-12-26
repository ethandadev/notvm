//! What no reference on a Mac covers: 16 and 32-bit code, faults and privilege. These vectors are
//! written from the rules in Intel's manual (volume 2), not recorded from a processor.

use notvm_x86::flags::{AF, CF, DF, IF, IOPL, OF, PF, SF, STATUS, ZF};
use notvm_x86::state::{CS, DS, ES, GS, RAX, RBP, RBX, RCX, RDI, RDX, RSI, RSP, SS};
use notvm_x86::{step, Access, Cpu, Fault, Memory, Op, Ports, Stop};

/// 64 KiB from address 0. Code goes at 0x1000.
struct Ram(Vec<u8>);

impl Ram {
    fn at(&mut self, at: u64, size: u8) -> Result<&mut [u8], Fault> {
        let fault = Fault::Pf { addr: at, code: 0 };
        let from = usize::try_from(at).map_err(|_| fault)?;
        self.0.get_mut(from..from.saturating_add(size.into())).ok_or(fault)
    }

    fn bytes(&mut self, at: u64, bytes: &[u8]) {
        self.at(at, bytes.len() as u8).unwrap().copy_from_slice(bytes);
    }
}

impl Memory for Ram {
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

#[derive(Default)]
struct Wires {
    wrote: Vec<(u16, u8, u32)>,
}

impl Ports for Wires {
    fn input(&mut self, port: u16, _: u8) -> u32 {
        0x1100 | u32::from(port)
    }
    fn output(&mut self, port: u16, size: u8, value: u32) {
        self.wrote.push((port, size, value));
    }
}

const AT: u64 = 0x1000;

fn machine(mut cpu: Cpu, code: &[u8]) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; 0x1_0000]);
    ram.bytes(AT, code);
    cpu.rip = AT;
    cpu.gpr[RSP] = 0x8000;
    (cpu, ram)
}

fn one(cpu: &mut Cpu, ram: &mut Ram) -> Result<(), Stop> {
    step(cpu, ram, &mut Wires::default())
}

/// Run one instruction that must succeed.
fn run(cpu: Cpu, code: &[u8], set: impl FnOnce(&mut Cpu, &mut Ram)) -> (Cpu, Ram) {
    let (mut cpu, mut ram) = machine(cpu, code);
    set(&mut cpu, &mut ram);
    assert_eq!(one(&mut cpu, &mut ram), Ok(()), "{code:02x?}");
    (cpu, ram)
}

/// Run one instruction that must fault, leaving the processor as it was.
fn faults(cpu: Cpu, code: &[u8], fault: Fault, set: impl FnOnce(&mut Cpu, &mut Ram)) {
    let (mut cpu, mut ram) = machine(cpu, code);
    set(&mut cpu, &mut ram);
    let before = (cpu.clone(), ram.0.clone());
    assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Fault(fault)), "{code:02x?}");
    assert_eq!((cpu, ram.0), before, "{code:02x?}");
}

#[test]
fn divide_errors() {
    // div ecx by zero.
    faults(Cpu::prot32(), &[0xf7, 0xf1], Fault::De, |c, _| c.gpr[RAX] = 5);
    // div cl: 0x1000 / 1 does not fit AL.
    faults(Cpu::prot32(), &[0xf6, 0xf1], Fault::De, |c, _| {
        c.gpr[RAX] = 0x1000;
        c.gpr[RCX] = 1;
    });
    // idiv cl: -128 is a quotient, 128 is not.
    let (c, _) = run(Cpu::prot32(), &[0xf6, 0xf9], |c, _| {
        c.gpr[RAX] = 0xff80;
        c.gpr[RCX] = 1;
    });
    assert_eq!(c.gpr[RAX] & 0xffff, 0x0080);
    faults(Cpu::prot32(), &[0xf6, 0xf9], Fault::De, |c, _| {
        c.gpr[RAX] = 0x0080;
        c.gpr[RCX] = 1;
    });
    // idiv rcx: the most negative number by -1.
    faults(Cpu::long64(), &[0x48, 0xf7, 0xf9], Fault::De, |c, _| {
        c.gpr[RDX] = u64::MAX;
        c.gpr[RAX] = 1 << 63;
        c.gpr[RCX] = u64::MAX;
    });
    faults(Cpu::long64(), &[0x48, 0xf7, 0xf9], Fault::De, |c, _| {
        c.gpr[RDX] = 1 << 63;
        c.gpr[RCX] = u64::MAX;
    });
}

#[test]
fn invalid_and_too_long_instructions() {
    faults(Cpu::long64(), &[0x0f, 0x0b], Fault::Ud, |_, _| {});
    // PUSH ES is gone from 64-bit code; LOCK on a register is invalid everywhere.
    faults(Cpu::long64(), &[0x06], Fault::Ud, |_, _| {});
    faults(Cpu::prot32(), &[0xf0, 0x01, 0xc0], Fault::Ud, |_, _| {});
    // MOV to CS.
    faults(Cpu::real16(), &[0x8e, 0xc8], Fault::Ud, |_, _| {});
    faults(Cpu::prot32(), &[0x66; 16], Fault::Gp(0), |_, _| {});
}

#[test]
fn what_is_not_done_yet_says_so_and_changes_nothing() {
    for (code, op) in [
        (&[0xd8, 0xc0][..], Op::X87),
        (&[0x0f, 0x58, 0xc1], Op::Simd),
        (&[0x0f, 0xa2], Op::Cpuid),
        (&[0xcf], Op::Iret),
        // MOV DS, AX needs a descriptor in protected mode.
        (&[0x8e, 0xd8], Op::Mov),
    ] {
        let (mut cpu, mut ram) = machine(Cpu::prot32(), code);
        let before = cpu.clone();
        assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Unsupported(op)));
        assert_eq!(cpu, before);
    }
}

#[test]
fn an_instruction_ending_on_the_last_byte_fetches_nothing_after_it() {
    let mut ram = Ram(vec![0; 0x1_0000]);
    ram.bytes(0xffff, &[0x90]);
    let mut cpu = Cpu::prot32();
    cpu.rip = 0xffff;
    assert_eq!(one(&mut cpu, &mut ram), Ok(()));
    assert_eq!(cpu.rip, 0x1_0000);
    assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Fault(Fault::Pf { addr: 0x1_0000, code: 0 })));
}

#[test]
fn a_fault_in_a_write_leaves_the_flags_and_registers() {
    // add [ebx], eax / xchg [ebx], eax / push eax, all outside the memory.
    for code in [&[0x01, 0x03][..], &[0x87, 0x03]] {
        faults(Cpu::prot32(), code, Fault::Pf { addr: 0x2_0000, code: 0 }, |c, _| {
            c.gpr[RBX] = 0x2_0000;
            c.gpr[RAX] = 7;
            c.flags |= CF;
        });
    }
    faults(Cpu::prot32(), &[0x50], Fault::Pf { addr: 0x2_fffc, code: 0 }, |c, _| c.gpr[RSP] = 0x3_0000);
    // pusha that runs out of stack part way gives ESP back.
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[0x60]);
    cpu.gpr[RSP] = 8;
    assert!(matches!(one(&mut cpu, &mut ram), Err(Stop::Fault(Fault::Pf { .. }))));
    assert_eq!((cpu.gpr[RSP], cpu.rip), (8, AT));
}

#[test]
fn a_repeated_string_keeps_its_progress_across_a_fault() {
    // rep stosb over the end of memory.
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[0xf3, 0xaa]);
    cpu.gpr[RDI] = 0xfffd;
    cpu.gpr[RCX] = 10;
    cpu.gpr[RAX] = 0x55;
    for _ in 0..3 {
        assert_eq!(one(&mut cpu, &mut ram), Ok(()));
        assert_eq!(cpu.rip, AT);
    }
    assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Fault(Fault::Pf { addr: 0x1_0000, code: 0 })));
    assert_eq!((cpu.gpr[RCX], cpu.gpr[RDI], cpu.rip), (7, 0x1_0000, AT));
}

#[test]
fn real_mode() {
    // mov ds, ax moves the base; then a 16-bit address with BX+SI and a displacement.
    let (mut cpu, mut ram) = run(Cpu::real16(), &[0x8e, 0xd8, 0x8b, 0x40, 0x02], |c, r| {
        c.gpr[RAX] = 0x0200;
        r.bytes(0x2000 + 0x30 + 2, &[0xcd, 0xab]);
    });
    assert_eq!(cpu.seg[DS].base, 0x2000);
    cpu.gpr[RBX] = 0x10;
    cpu.gpr[RSI] = 0x20;
    assert_eq!(one(&mut cpu, &mut ram), Ok(()));
    assert_eq!(cpu.gpr[RAX], 0xabcd);
    // 16-bit addresses wrap: [bx+si] with both high.
    let (c, _) = run(Cpu::real16(), &[0x8d, 0x00], |c, _| {
        c.gpr[RBX] = 0xfff0;
        c.gpr[RSI] = 0x0020;
    });
    assert_eq!(c.gpr[RAX], 0x10);
    // [bp] is in the stack segment.
    let (c, _) = run(Cpu::real16(), &[0x8a, 0x46, 0x00], |c, r| {
        c.seg[SS].base = 0x3000;
        c.gpr[RBP] = 4;
        r.bytes(0x3004, &[0x7e]);
    });
    assert_eq!(c.gpr[RAX], 0x7e);
    // push ax moves SP alone, leaving the top of ESP.
    let (c, mut r) = run(Cpu::real16(), &[0x50], |c, _| {
        c.gpr[RSP] = 0x0005_0000 | 0x100;
        c.gpr[RAX] = 0x1234;
    });
    assert_eq!(c.gpr[RSP], 0x0005_00fe);
    assert_eq!(r.at(0xfe, 2).unwrap(), [0x34, 0x12]);
    // 66 gives 32-bit operands in 16-bit code.
    let (c, _) = run(Cpu::real16(), &[0x66, 0xb8, 1, 2, 3, 4], |_, _| {});
    assert_eq!((c.gpr[RAX], c.rip), (0x0403_0201, AT + 6));
    // A call with a 16-bit operand wraps IP.
    let (c, _) = run(Cpu::real16(), &[0xe9, 0x00, 0xf0], |_, _| {});
    assert_eq!(c.rip, 0x0003);
}

#[test]
fn thirty_two_bit_code() {
    // inc eax is one byte and keeps CF.
    let (c, _) = run(Cpu::prot32(), &[0x40], |c, _| {
        c.gpr[RAX] = 0x7fff_ffff;
        c.flags |= CF;
    });
    assert_eq!(c.flags & STATUS, CF | OF | SF | AF | PF);
    // lea eax, [ebx + ecx*4 - 8] wraps at 32 bits.
    let (c, _) = run(Cpu::prot32(), &[0x8d, 0x44, 0x8b, 0xf8], |c, _| c.gpr[RCX] = 1);
    assert_eq!(c.gpr[RAX], 0xffff_fffc);
    // An override moves a load to FS; a string's source moves too, its destination never does.
    let (c, _) = run(Cpu::prot32(), &[0x64, 0xa1, 4, 0, 0, 0], |c, r| {
        c.seg[notvm_x86::state::FS].base = 0x2000;
        r.bytes(0x2004, &[9, 0, 0, 0]);
    });
    assert_eq!(c.gpr[RAX], 9);
    let (_, mut r) = run(Cpu::prot32(), &[0x2e, 0xa4], |c, r| {
        c.seg[CS].base = 0;
        c.seg[ES].base = 0x3000;
        c.gpr[RSI] = 0x2000;
        r.bytes(0x2000, &[0x42]);
    });
    assert_eq!(r.at(0x3000, 1).unwrap(), [0x42]);
    // pusha stores the stack pointer from before; popa drops it.
    let (mut c, mut r) = run(Cpu::prot32(), &[0x60, 0x61], |c, _| c.gpr[RDI] = 11);
    assert_eq!(c.gpr[RSP], 0x8000 - 32);
    assert_eq!(r.at(0x8000 - 20, 4).unwrap(), 0x8000u32.to_le_bytes());
    c.gpr[RDI] = 0;
    assert_eq!(one(&mut c, &mut r), Ok(()));
    assert_eq!((c.gpr[RSP], c.gpr[RDI]), (0x8000, 11));
    // jmp ebx.
    let (c, _) = run(Cpu::prot32(), &[0xff, 0xe3], |c, _| c.gpr[RBX] = 0x4444);
    assert_eq!(c.rip, 0x4444);
}

#[test]
fn what_the_manual_says_and_rosetta_does_otherwise() {
    // cmpxchg ebx, ecx with EAX 3 and EBX 5: flags of 3 - 5.
    let (c, _) = run(Cpu::long64(), &[0x0f, 0xb1, 0xcb], |c, _| {
        c.gpr[RAX] = 3;
        c.gpr[RBX] = 5;
    });
    assert_eq!(c.flags & STATUS, CF | SF | AF);
    // Found: the accumulator is not written, so its top stays.
    let (c, _) = run(Cpu::long64(), &[0x0f, 0xb1, 0xcb], |c, _| {
        c.gpr[RAX] = 0x1_0000_0005;
        c.gpr[RBX] = 5;
        c.gpr[RCX] = 9;
    });
    assert_eq!((c.gpr[RAX], c.gpr[RBX], c.flags & STATUS), (0x1_0000_0005, 9, ZF | PF));
    // MOVSXD without REX.W is a 32-bit move.
    let (c, _) = run(Cpu::long64(), &[0x63, 0xc3], |c, _| c.gpr[RBX] = 0x8000_0000);
    assert_eq!(c.gpr[RAX], 0x8000_0000);
    // A CS, SS, DS or ES prefix after GS is ignored in 64-bit code (Rosetta lets it cancel GS).
    for over in [0x26, 0x2e, 0x36, 0x3e] {
        // mov rax, gs:[0] and gs lodsb.
        for code in [&[0x65, over, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0][..], &[0x65, over, 0xac]] {
            let (c, _) = run(Cpu::long64(), code, |c, r| {
                c.seg[GS].base = 0x2000;
                r.bytes(0, &[0x11]);
                r.bytes(0x2000, &[0x99]);
            });
            assert_eq!(c.gpr[RAX], 0x99);
        }
    }
}

#[test]
fn cmpxchg16b_must_be_aligned() {
    faults(Cpu::long64(), &[0x48, 0x0f, 0xc7, 0x0b], Fault::Gp(0), |c, _| c.gpr[RBX] = 0x2008);
}

#[test]
fn a_bit_number_in_a_register_reaches_beyond_the_operand() {
    // bts [ebx], eax with bit -1 is the top bit of the word below.
    let (c, mut r) = run(Cpu::prot32(), &[0x0f, 0xab, 0x03], |c, _| {
        c.gpr[RBX] = 0x2004;
        c.gpr[RAX] = u64::from(u32::MAX);
    });
    assert_eq!(r.at(0x2000, 4).unwrap(), 0x8000_0000u32.to_le_bytes());
    assert_eq!(c.flags & CF, 0);
}

/// A processor at privilege level 3 with IOPL 0.
fn user() -> Cpu {
    let mut cpu = Cpu::prot32();
    cpu.seg[CS].selector = 3;
    cpu
}

#[test]
fn privilege() {
    for code in [&[0xf4][..], &[0xfa], &[0xfb], &[0xe4, 0x60], &[0xee], &[0x6c]] {
        faults(user(), code, Fault::Gp(0), |_, _| {});
    }
    // POPF at level 3 quietly keeps IF and IOPL.
    let (c, _) = run(user(), &[0x9d], |c, r| {
        c.flags |= IF;
        r.bytes(0x8000, &(IOPL | DF | ZF).to_le_bytes()[..4]);
    });
    assert_eq!(c.flags, 2 | IF | DF | ZF);
    // At level 0 both change.
    let (c, _) = run(Cpu::prot32(), &[0x9d], |c, r| {
        c.flags |= IF;
        r.bytes(0x8000, &IOPL.to_le_bytes()[..4]);
    });
    assert_eq!(c.flags, 2 | IOPL);
    assert_eq!(one(&mut machine(Cpu::prot32(), &[0xf4]).0, &mut machine(Cpu::prot32(), &[0xf4]).1), Err(Stop::Halt));
}

#[test]
fn traps() {
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[0xcd, 0x80]);
    assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Interrupt(0x80)));
    assert_eq!(cpu.rip, AT + 2);
    // INT3, with and without a prefix, INTO and INT1 save the address of what follows.
    for (code, fault) in
        [(&[0xcc][..], Fault::Bp), (&[0x66, 0xcc], Fault::Bp), (&[0xce], Fault::Of), (&[0xf1], Fault::Db)]
    {
        let (mut cpu, mut ram) = machine(Cpu::prot32(), code);
        cpu.flags |= OF;
        assert_eq!(one(&mut cpu, &mut ram), Err(Stop::Fault(fault)));
        assert_eq!(cpu.rip, AT + code.len() as u64);
    }
}

#[test]
fn ports() {
    let (mut cpu, mut ram) = machine(Cpu::real16(), &[0xe4, 0x60, 0xef, 0x6e]);
    let mut wires = Wires::default();
    assert_eq!(step(&mut cpu, &mut ram, &mut wires), Ok(()));
    assert_eq!(cpu.gpr[RAX], 0x60);
    cpu.gpr[RAX] = 0xbeef;
    cpu.gpr[RDX] = 0x3f8;
    cpu.gpr[RSI] = 0x2000;
    ram.bytes(0x2000, &[0x21]);
    assert_eq!(step(&mut cpu, &mut ram, &mut wires), Ok(()));
    assert_eq!(step(&mut cpu, &mut ram, &mut wires), Ok(()));
    assert_eq!(wires.wrote, [(0x3f8, 2, 0xbeef), (0x3f8, 1, 0x21)]);
}
