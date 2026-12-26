//! What the recorded cases of the SIMD instructions cannot hold: faults, unmasked exceptions, the
//! x87 side of MMX, FXSAVE, and 32-bit code. Written from Intel's manual (volumes 1 and 2).

use notvm_x86::f80::F80;
use notvm_x86::state::{DS, RAX, RBP, RBX, RDI};
use notvm_x86::{step, Access, Cpu, Fault, Memory, Ports, Stop};

/// 64 KiB from address 0. Code goes at 0x1000, data at 0x2000.
struct Ram(Vec<u8>);

const AT: u64 = 0x1000;
const DATA: u64 = 0x2000;
const END: u64 = 0x1_0000;

impl Ram {
    fn at(&mut self, at: u64, size: u8) -> Result<&mut [u8], Fault> {
        let fault = Fault::Pf { addr: at, code: 0 };
        let from = usize::try_from(at).map_err(|_| fault)?;
        self.0.get_mut(from..from.saturating_add(size.into())).ok_or(fault)
    }

    fn wide(&self, at: u64) -> u128 {
        u128::from_le_bytes(self.0[at as usize..][..16].try_into().unwrap())
    }

    fn put(&mut self, at: u64, bytes: &[u8]) {
        self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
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

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

fn machine(mut cpu: Cpu, code: &[u8]) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; END as usize]);
    ram.put(AT, code);
    cpu.rip = AT;
    cpu.gpr[RBX] = DATA;
    (cpu, ram)
}

fn run(cpu: &mut Cpu, ram: &mut Ram, code: &[u8]) -> Result<(), Stop> {
    ram.put(AT, code);
    cpu.rip = AT;
    step(cpu, ram, &mut NoPorts)
}

fn ok(cpu: &mut Cpu, ram: &mut Ram, code: &[u8]) {
    assert_eq!(run(cpu, ram, code), Ok(()), "{code:02x?}");
}

/// Run one instruction that must fault, leaving everything as it was.
fn faults(cpu: &mut Cpu, ram: &mut Ram, code: &[u8], fault: Fault) {
    ram.put(AT, code);
    cpu.rip = AT;
    let before = (cpu.clone(), ram.0.clone());
    assert_eq!(run(cpu, ram, code), Err(Stop::Fault(fault)), "{code:02x?}");
    assert!((cpu.clone(), ram.0.clone()) == before, "{code:02x?} changed something");
}

/// Four singles.
fn singles(v: [f32; 4]) -> u128 {
    v.iter().rev().fold(0, |r, x| r << 32 | u128::from(x.to_bits()))
}

const ADDPS: &[u8] = &[0x0f, 0x58, 0xc1];
const DIVPS: &[u8] = &[0x0f, 0x5e, 0xc1];
const MULSS: &[u8] = &[0xf3, 0x0f, 0x59, 0xc1];

#[test]
fn an_unmasked_exception_leaves_the_target_and_sets_its_flag() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), DIVPS);
    cpu.xmm[0] = singles([1.0, 1.0, 1.0, 1.0]);
    // One lane divides by zero, another cannot be exact.
    cpu.xmm[1] = singles([0.0, 3.0, 1.0, 1.0]);
    let target = cpu.xmm[0];
    // ZM clear: the divide is taken, and the inexactness of the other lane is not reported.
    cpu.mxcsr = 0x1f80 & !(1 << 9);
    assert_eq!(run(&mut cpu, &mut ram, DIVPS), Err(Stop::Fault(Fault::Xm)));
    assert_eq!((cpu.xmm[0], cpu.mxcsr & 0x3f, cpu.rip), (target, 4, AT));
    // PM clear: both are reported, and nothing is written.
    cpu.mxcsr = 0x1f80 & !(1 << 12);
    assert_eq!(run(&mut cpu, &mut ram, DIVPS), Err(Stop::Fault(Fault::Xm)));
    assert_eq!((cpu.xmm[0], cpu.mxcsr & 0x3f), (target, 0x24));
}

#[test]
fn underflow_unmasked_needs_no_loss_and_ignores_flush_to_zero() {
    // The smallest normal halved: exact, and tiny.
    let (mut cpu, mut ram) = machine(Cpu::long64(), MULSS);
    cpu.xmm[0] = u128::from(f32::MIN_POSITIVE.to_bits());
    cpu.xmm[1] = u128::from(0.5f32.to_bits());
    let mut masked = cpu.clone();
    ok(&mut masked, &mut ram, MULSS);
    assert_eq!((masked.xmm[0], masked.mxcsr & 0x3f), (0x0040_0000, 0));
    cpu.mxcsr = 0x9f80 & !(1 << 11);
    assert_eq!(run(&mut cpu, &mut ram, MULSS), Err(Stop::Fault(Fault::Xm)));
    assert_eq!(cpu.mxcsr & 0x3f, 0x10);
}

#[test]
fn a_predicate_has_three_bits() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.xmm[0] = singles([1.0, 2.0, 3.0, f32::NAN]);
    cpu.xmm[1] = singles([1.0, 1.0, 4.0, 0.0]);
    // CMPPS xmm0, xmm1, 0xfc: predicate 4, not equal, which is true when unordered.
    ok(&mut cpu, &mut ram, &[0x0f, 0xc2, 0xc1, 0xfc]);
    assert_eq!(cpu.xmm[0], 0xffff_ffff_ffff_ffff_ffff_ffff_0000_0000);
}

#[test]
fn alignment_is_asked_of_sixteen_bytes() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.gpr[RBX] = DATA + 4;
    // MOVAPS, ADDPS and MOVNTPS of 16 bytes fault; MOVUPS and ADDSS do not.
    faults(&mut cpu, &mut ram, &[0x0f, 0x28, 0x03], Fault::Gp(0));
    faults(&mut cpu, &mut ram, &[0x0f, 0x58, 0x03], Fault::Gp(0));
    faults(&mut cpu, &mut ram, &[0x0f, 0x2b, 0x03], Fault::Gp(0));
    ok(&mut cpu, &mut ram, &[0x0f, 0x10, 0x03]);
    ok(&mut cpu, &mut ram, &[0xf3, 0x0f, 0x58, 0x03]);
}

#[test]
fn a_store_that_cannot_finish_writes_nothing() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.xmm[0] = u128::MAX;
    cpu.mxcsr = 0x1f80;
    cpu.gpr[RBX] = END - 8;
    // MOVUPS [rbx], xmm0.
    faults(&mut cpu, &mut ram, &[0x0f, 0x11, 0x03], Fault::Pf { addr: END, code: 0 });
    // MASKMOVDQU xmm0, xmm0 at DS:RDI.
    cpu.gpr[RDI] = END - 8;
    faults(&mut cpu, &mut ram, &[0x66, 0x0f, 0xf7, 0xc0], Fault::Pf { addr: END, code: 0 });
    // With nothing there at all, the fault names the operand's own address: MOVUPS and MOVAPS.
    cpu.gpr[RBX] = END + 0x100;
    for code in [[0x0f, 0x11, 0x03], [0x0f, 0x29, 0x03]] {
        faults(&mut cpu, &mut ram, &code, Fault::Pf { addr: END + 0x100, code: 0 });
    }
}

#[test]
fn what_cr0_and_the_x87_forbid() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.cr0 |= 1 << 2;
    faults(&mut cpu, &mut ram, ADDPS, Fault::Ud);
    faults(&mut cpu, &mut ram, &[0x0f, 0x77], Fault::Ud);
    cpu.cr0 = 1 | 1 << 3;
    faults(&mut cpu, &mut ram, ADDPS, Fault::Nm);
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x03], Fault::Nm);
    // CRC32 uses no register of the unit.
    ok(&mut cpu, &mut ram, &[0xf2, 0x0f, 0x38, 0xf0, 0xc1]);
    // An invalid operation flagged and not masked, with CR0.NE set.
    cpu.cr0 = 1 | 1 << 5;
    cpu.x87.set_control_word(0x37e);
    cpu.x87.set_status_word(1);
    faults(&mut cpu, &mut ram, &[0x0f, 0xfc, 0xc1], Fault::Mf);
    // CVTPI2PS from memory.
    faults(&mut cpu, &mut ram, &[0x0f, 0x2a, 0x03], Fault::Mf);
    ok(&mut cpu, &mut ram, ADDPS);
}

#[test]
fn what_does_not_exist_is_undefined() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    for code in [
        &[0x0f, 0x38, 0xc9, 0xc1][..], // SHA1MSG1
        &[0xf3, 0x0f, 0x74, 0xc1],     // PCMPEQB has no F3 form
        &[0x0f, 0x2b, 0xc1],           // MOVNTPS between registers
        &[0x66, 0x0f, 0xd7, 0x03],     // PMOVMSKB from memory
        &[0x0f, 0x6c, 0xc1],           // PUNPCKLQDQ has no MMX form
        &[0xf0, 0x0f, 0x58, 0x03],     // LOCK
    ] {
        faults(&mut cpu, &mut ram, code, Fault::Ud);
    }
}

#[test]
fn mxcsr_has_sixteen_bits() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    ram.put(DATA, &0x0001_1f80u32.to_le_bytes());
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x13], Fault::Gp(0));
    ram.put(DATA, &0xffffu32.to_le_bytes());
    ok(&mut cpu, &mut ram, &[0x0f, 0xae, 0x13]);
    assert_eq!(cpu.mxcsr, 0xffff);
    ok(&mut cpu, &mut ram, &[0x0f, 0xae, 0x5b, 0x04]);
    assert_eq!(ram.wide(DATA + 4) as u32, 0xffff);
}

#[test]
fn mmx_takes_the_x87_registers() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.x87.set_status_word(5 << 11);
    cpu.gpr[RAX] = 0x1122_3344;
    // MOVD mm1, eax.
    ok(&mut cpu, &mut ram, &[0x0f, 0x6e, 0xc8]);
    assert_eq!(cpu.x87.registers[1], F80::new(0xffff, 0x1122_3344));
    assert_eq!((cpu.x87.status_word(), cpu.x87.empty), (0, 0));
    // EMMS empties the registers, puts TOP at zero and keeps what is in them.
    cpu.x87.set_status_word(5 << 11);
    ok(&mut cpu, &mut ram, &[0x0f, 0x77]);
    let kept = cpu.x87.registers[1].significand;
    assert_eq!((cpu.x87.status_word(), cpu.x87.empty, kept), (0, 0xff, 0x1122_3344));
    // CVTPI2PD from memory touches no MMX register; CVTPI2PS does the change all the same.
    cpu.x87.set_status_word(5 << 11);
    ok(&mut cpu, &mut ram, &[0x66, 0x0f, 0x2a, 0x03]);
    assert_eq!((cpu.x87.status_word(), cpu.x87.empty), (5 << 11, 0xff));
    ok(&mut cpu, &mut ram, &[0x0f, 0x2a, 0x03]);
    assert_eq!((cpu.x87.status_word(), cpu.x87.empty), (0, 0));
}

#[test]
fn fxsave_lays_the_state_out_and_fxrstor_takes_it_back() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.x87.set_control_word(0x27f);
    cpu.x87.set_status_word(3 << 11);
    cpu.x87.empty = !0x18;
    cpu.x87.registers = core::array::from_fn(|n| F80::new(0x4000, n as u64));
    cpu.x87.instruction = 0x1234_5678_9abc;
    cpu.x87.opcode = 0x5d9;
    cpu.xmm = core::array::from_fn(|n| n as u128 + 100);
    cpu.mxcsr = 0x3f80;
    ram.put(DATA, &[0xaa; 512]);
    // REX.W FXSAVE [rbx].
    let fxsave = [0x48, 0x0f, 0xae, 0x03];
    ok(&mut cpu, &mut ram, &fxsave);
    assert_eq!(ram.wide(DATA), 0x0000_1234_5678_9abc_05d9_0018_1800_027f);
    assert_eq!(ram.wide(DATA + 16) >> 64, 0x0000_ffff_0000_3f80);
    // ST0 is the register TOP names.
    assert_eq!(ram.wide(DATA + 32), 0x4000_0000_0000_0000_0003);
    assert_eq!(ram.wide(DATA + 32 + 16 * 5), 0x4000_0000_0000_0000_0000);
    assert_eq!(ram.wide(DATA + 160 + 16 * 15), 115);
    // The last 96 bytes are not written.
    assert_eq!(ram.0[(DATA + 416) as usize..(DATA + 512) as usize], [0xaa; 96]);

    let saved = cpu.clone();
    let mut other = Cpu::long64();
    other.gpr[RBX] = DATA;
    ok(&mut other, &mut ram, &[0x48, 0x0f, 0xae, 0x0b]);
    assert_eq!((other.x87, other.xmm, other.mxcsr), (saved.x87, saved.xmm, saved.mxcsr));

    // A reserved bit of MXCSR: nothing is loaded.
    ram.put(DATA + 26, &[1]);
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x0b], Fault::Gp(0));
    cpu.gpr[RBX] = DATA + 8;
    faults(&mut cpu, &mut ram, &fxsave, Fault::Gp(0));
    cpu.gpr[RBX] = END - 256;
    faults(&mut cpu, &mut ram, &fxsave, Fault::Pf { addr: END, code: 0 });
    cpu.gpr[RBX] = END + 0x100;
    faults(&mut cpu, &mut ram, &fxsave, Fault::Pf { addr: END + 0x100, code: 0 });
}

#[test]
fn thirty_two_bit_code_has_eight_registers() {
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[]);
    cpu.xmm = core::array::from_fn(|n| n as u128 + 1);
    ram.put(DATA, &[0xaa; 512]);
    ok(&mut cpu, &mut ram, &[0x0f, 0xae, 0x03]);
    assert_eq!(ram.wide(DATA + 160 + 16 * 7), 8);
    assert_eq!(ram.0[(DATA + 288) as usize], 0xaa);
    // ADDPS with a 32-bit address.
    cpu.xmm[0] = singles([1.0, 2.0, 3.0, 4.0]);
    ram.put(DATA, &singles([4.0, 3.0, 2.0, 1.0]).to_le_bytes());
    ok(&mut cpu, &mut ram, &[0x0f, 0x58, 0x03]);
    assert_eq!(cpu.xmm[0], singles([5.0; 4]));
}

#[test]
fn hints_touch_nothing_and_clflush_reads() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.gpr[RBX] = END + 64;
    for code in [&[0x0f, 0x18, 0x03][..], &[0x0f, 0x18, 0x0b], &[0x0f, 0xae, 0xe8], &[0x0f, 0xae, 0xf8]] {
        ok(&mut cpu, &mut ram, code);
    }
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x3b], Fault::Pf { addr: END + 64, code: 0 });
}

#[test]
fn a_segment_is_asked_about_every_byte() {
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[]);
    cpu.seg[DS].limit = DATA as u32 + 511 - 8;
    // MOVUPS to the last bytes inside the limit, then one past it.
    cpu.gpr[RBX] = DATA + 512 - 8 - 16;
    ok(&mut cpu, &mut ram, &[0x0f, 0x11, 0x03]);
    cpu.gpr[RBX] += 1;
    faults(&mut cpu, &mut ram, &[0x0f, 0x11, 0x03], Fault::Gp(0));
    faults(&mut cpu, &mut ram, &[0x0f, 0x10, 0x03], Fault::Gp(0));
    // FXSAVE uses 288 bytes in 32-bit code.
    cpu.gpr[RBX] = DATA + 512 - 288;
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x03], Fault::Gp(0));
    // MASKMOVQ mm0, mm0 with its second byte past the limit.
    cpu.x87.registers[0] = F80::new(0, 0x8080);
    cpu.gpr[RDI] = u64::from(cpu.seg[DS].limit);
    faults(&mut cpu, &mut ram, &[0x0f, 0xf7, 0xc0], Fault::Gp(0));

    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    cpu.gpr[RBX] = 0x7fff_ffff_fff0 + 8;
    faults(&mut cpu, &mut ram, &[0x0f, 0x10, 0x03], Fault::Gp(0));
    // MOVUPS xmm0, [rbp] goes through the stack segment.
    cpu.gpr[RBP] = 1 << 63;
    faults(&mut cpu, &mut ram, &[0x0f, 0x10, 0x45, 0x00], Fault::Ss(0));
}

#[test]
fn what_cr4_has_not_switched_on_is_undefined() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[]);
    // Without OSXMMEXCPT an unmasked exception is #UD; the flag is set all the same.
    cpu.cr4 &= !(1 << 10);
    cpu.mxcsr = 0x1f80 & !(1 << 9);
    cpu.xmm[0] = singles([1.0; 4]);
    assert_eq!(run(&mut cpu, &mut ram, DIVPS), Err(Stop::Fault(Fault::Ud)));
    assert_eq!(cpu.mxcsr & 0x3f, 4);
    // Without OSFXSR: ADDPS and STMXCSR are undefined; PADDB of MMX is not.
    cpu.cr4 = 0;
    faults(&mut cpu, &mut ram, ADDPS, Fault::Ud);
    faults(&mut cpu, &mut ram, &[0x0f, 0xae, 0x1b], Fault::Ud);
    ok(&mut cpu, &mut ram, &[0x0f, 0xfc, 0xc1]);
}

/// Any SIMD bytes on any registers: `step` answers and never panics.
#[test]
fn random_simd_never_panics() {
    let mut state = 0x0bad_5eed_1234_5678u64;
    let mut random = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_f491_4f6c_dd1d)
    };
    let mut ram = Ram(vec![0; END as usize]);
    for i in 0..400_000 {
        let mut cpu = [Cpu::long64(), Cpu::prot32(), Cpu::real16()][i % 3].clone();
        for g in &mut cpu.gpr {
            *g = random() % END;
        }
        for x in &mut cpu.xmm {
            *x = u128::from(random()) << 64 | u128::from(random());
        }
        cpu.mxcsr = random() as u32 & 0xffff;
        cpu.x87.set_status_word(random() as u16);
        let mut code = Vec::new();
        if random() % 2 == 0 {
            code.push([0x66, 0xf2, 0xf3, 0x67][(random() % 4) as usize]);
        }
        if i % 3 == 0 && random() % 2 == 0 {
            code.push(0x40 | (random() % 16) as u8);
        }
        code.push(0x0f);
        if random() % 3 == 0 {
            code.push([0x38, 0x3a][(random() % 2) as usize]);
        }
        code.extend(random().to_le_bytes());
        let _ = run(&mut cpu, &mut ram, &code);
    }
}
