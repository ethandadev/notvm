//! The x87 by Intel's manual, for what Rosetta 2 does not do or does otherwise: unmasked
//! exceptions, #NM and #MF, the stack's faults, tags, the saved forms, the undocumented encodings
//! and results worked out exactly.

use notvm_x86::f80::F80;
use notvm_x86::{step, Access, Cpu, Fault, Memory, Ports, Stop};

/// Code at zero and data at `DATA`, in one small memory.
struct Ram([u8; 512]);

const DATA: usize = 256;
const NE: u64 = 1 << 5;

impl Memory for Ram {
    fn read(&mut self, _: &mut Cpu, at: u64, size: u8, _: Access) -> Result<u64, Fault> {
        let mut v = [0; 8];
        let at = at as usize;
        let bytes = self.0.get(at..at + usize::from(size)).ok_or(Fault::Pf { addr: at as u64, code: 0 })?;
        v[..bytes.len()].copy_from_slice(bytes);
        Ok(u64::from_le_bytes(v))
    }

    fn write(&mut self, _: &mut Cpu, at: u64, size: u8, value: u64, _: Access) -> Result<(), Fault> {
        let at = at as usize;
        let bytes = self.0.get_mut(at..at + usize::from(size)).ok_or(Fault::Pf { addr: at as u64, code: 2 })?;
        bytes.copy_from_slice(&value.to_le_bytes()[..bytes.len()]);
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

struct Machine {
    cpu: Cpu,
    ram: Ram,
}

impl Machine {
    fn new() -> Machine {
        let mut cpu = Cpu::long64();
        cpu.cr0 |= NE;
        cpu.gpr[3] = DATA as u64;
        Machine { cpu, ram: Ram([0; 512]) }
    }

    /// Run one instruction, placed at RIP = 0.
    fn run(&mut self, code: &[u8]) -> Result<(), Stop> {
        self.ram.0[..code.len()].copy_from_slice(code);
        self.cpu.rip = 0;
        step(&mut self.cpu, &mut self.ram, &mut NoPorts)
    }

    fn ok(&mut self, code: &[u8]) {
        self.run(code).unwrap_or_else(|e| panic!("{code:02x?}: {e:?}"));
    }

    /// Fill the stack: `values[0]` becomes ST0.
    fn stack(&mut self, values: &[F80]) {
        self.cpu.x87 = Default::default();
        for &v in values.iter().rev() {
            self.ram.0[DATA..DATA + 10].copy_from_slice(&v.to_bytes());
            self.ok(&[0xdb, 0x2b]);
        }
    }

    fn control(&mut self, word: u16) {
        self.cpu.x87.set_control_word(word);
    }

    fn st(&self, i: u8) -> Option<F80> {
        self.cpu.x87.st(i)
    }

    fn status(&self) -> u16 {
        self.cpu.x87.status_word()
    }

    fn data(&self, n: usize) -> &[u8] {
        &self.ram.0[DATA..DATA + n]
    }
}

fn number(v: i64) -> F80 {
    F80::from_integer(v)
}

const IE: u16 = 1;
const DE: u16 = 2;
const ZE: u16 = 4;
const OE: u16 = 8;
const UE: u16 = 0x10;
const PE: u16 = 0x20;
const SF: u16 = 0x40;
const ES: u16 = 0x80;
const C1: u16 = 0x200;
const C2: u16 = 0x400;
const BUSY: u16 = 0x8000;

const FDIVP: &[u8] = &[0xde, 0xf9];
const FADDP: &[u8] = &[0xde, 0xc1];
const FMULP: &[u8] = &[0xde, 0xc9];
const FWAIT: &[u8] = &[0x9b];

#[test]
fn an_unmasked_zero_divide_changes_nothing_and_faults_at_the_next_instruction() {
    let mut m = Machine::new();
    m.stack(&[F80::ZERO, F80::ONE]);
    m.control(0x37b);
    m.ok(FDIVP);
    assert_eq!((m.st(0), m.st(1)), (Some(F80::ZERO), Some(F80::ONE)));
    assert_eq!(m.status() & (ZE | ES | BUSY), ZE | ES | BUSY);
    // FOP is kept for it: DE F9.
    assert_eq!(m.cpu.x87.opcode, 0x6f9);
    assert_eq!(m.run(FWAIT), Err(Stop::Fault(Fault::Mf)));
    assert_eq!(m.run(FADDP), Err(Stop::Fault(Fault::Mf)));
    // FNOP waits, whatever its name says.
    assert_eq!(m.run(&[0xd9, 0xd0]), Err(Stop::Fault(Fault::Mf)));
    // The "no wait" instructions go on, the 8087's and 287's among them.
    for modrm in [0xe0, 0xe1, 0xe4] {
        m.ok(&[0xdb, modrm]);
    }
    m.ok(&[0xdf, 0xe0]);
    assert_eq!(m.cpu.gpr[0] as u16 & (ZE | ES), ZE | ES);
    m.ok(&[0xdb, 0xe2]);
    assert_eq!(m.status() & (ZE | ES | BUSY), 0);
    m.ok(FWAIT);
}

#[test]
fn without_numeric_errors_enabled_nothing_is_raised() {
    let mut m = Machine::new();
    m.cpu.cr0 &= !NE;
    m.stack(&[F80::ZERO, F80::ONE]);
    m.control(0x37b);
    m.ok(FDIVP);
    m.ok(FWAIT);
}

#[test]
fn an_unmasked_overflow_or_underflow_wraps_the_exponent() {
    let mut m = Machine::new();
    let big = F80::new(0x7ffe, 1 << 63);
    m.stack(&[big, big]);
    m.control(0x377);
    m.ok(FMULP);
    // 2^16383 squared is 2^32766, stored as 2^(32766 - 24576).
    assert_eq!(m.st(0), Some(F80::new(16383 + 32766 - 24576, 1 << 63)));
    assert_eq!(m.status() & (OE | PE | ES), OE | ES);

    let tiny = F80::new(1, 1 << 63);
    m.stack(&[tiny, tiny]);
    m.control(0x36f);
    m.ok(FMULP);
    assert_eq!(m.st(0), Some(F80::new((2 * -16382 + 24576 + 16383) as u16, 1 << 63)));
    // Unmasked, a tiny result is an underflow even when exact.
    assert_eq!(m.status() & (UE | PE | ES), UE | ES);
}

#[test]
fn a_store_that_overflows_unmasked_leaves_memory_and_stack() {
    let mut m = Machine::new();
    m.stack(&[F80::new(0x6000, 1 << 63)]);
    m.control(0x377);
    m.ram.0[DATA..DATA + 8].fill(0xaa);
    // FSTP m64.
    m.ok(&[0xdd, 0x1b]);
    assert_eq!(m.data(8), [0xaa; 8]);
    assert!(m.st(0).is_some());
    assert_eq!(m.status() & (OE | ES), OE | ES);
    // Masked, it stores infinity and pops.
    m.cpu.x87.set_status_word(0);
    m.control(0x37f);
    m.stack(&[F80::new(0x6000, 1 << 63)]);
    m.ok(&[0xdd, 0x1b]);
    assert_eq!(m.data(8), 0x7ff0_0000_0000_0000u64.to_le_bytes());
    assert_eq!(m.st(0), None);
}

#[test]
fn a_store_too_small_and_unmasked_is_an_underflow_alone() {
    let mut m = Machine::new();
    m.stack(&[F80::new(0x2000, 1 << 63)]);
    m.control(0x36f);
    m.ram.0[DATA..DATA + 4].fill(0xaa);
    // FSTP m32.
    m.ok(&[0xd9, 0x1b]);
    assert_eq!(m.data(4), [0xaa; 4]);
    assert_eq!(m.status() & (OE | UE | PE | ES), UE | ES);
}

#[test]
fn an_unmasked_stack_fault_changes_nothing() {
    let mut m = Machine::new();
    m.stack(&[F80::ONE; 8]);
    m.control(0x37e);
    // FLD1 onto a full stack.
    m.ok(&[0xd9, 0xe8]);
    assert_eq!(m.status() & (IE | SF | C1 | ES), IE | SF | C1 | ES);
    assert_eq!(m.cpu.x87.top(), 0);

    m.stack(&[]);
    m.control(0x37e);
    m.ok(FADDP);
    assert_eq!(m.status() & (IE | SF | C1 | ES), IE | SF | ES);
    assert_eq!(m.cpu.x87.empty, 0xff);
}

#[test]
fn an_unmasked_denormal_stops_before_any_rounding() {
    let denormal = F80::from_bytes([3, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let third = F80::from_bytes([0xab, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xfd, 0x3f]);
    // FADD ST0, ST1; FMUL ST0, ST1; FSIN. Rounding to nearest, then up.
    let cases: [(&[u8], F80); 3] = [(&[0xd8, 0xc1], F80::ONE), (&[0xd8, 0xc9], third), (&[0xd9, 0xfe], F80::ZERO)];
    for control in [0x37d, 0xb7d] {
        for (code, other) in cases {
            let mut m = Machine::new();
            m.stack(&[denormal, other]);
            m.control(control);
            let before = m.status();
            m.ok(code);
            assert_eq!(m.status() ^ before, DE | ES | BUSY, "{code:02x?} under {control:x}");
            assert_eq!((m.st(0), m.st(1)), (Some(denormal), Some(other)));
        }
    }
}

#[test]
fn a_masked_stack_overflow_pushes_the_default_nan() {
    let mut m = Machine::new();
    m.stack(&[F80::ONE; 8]);
    m.ok(&[0xd9, 0xe8]);
    assert_eq!(m.st(0), Some(F80::INDEFINITE));
    assert_eq!(m.status() & (IE | SF | C1), IE | SF | C1);
}

#[test]
fn task_switched_and_emulation_raise_device_not_available() {
    let mut m = Machine::new();
    for bits in [1 << 2, 1 << 3] {
        let mut cpu = Machine::new();
        cpu.cpu.cr0 |= bits;
        assert_eq!(cpu.run(&[0xd9, 0xe8]), Err(Stop::Fault(Fault::Nm)));
        assert_eq!(cpu.run(&[0xdb, 0xe3]), Err(Stop::Fault(Fault::Nm)));
        // WAIT asks for MP and TS together.
        assert_eq!(cpu.run(FWAIT), Ok(()));
    }
    m.cpu.cr0 |= 1 << 1 | 1 << 3;
    assert_eq!(m.run(FWAIT), Err(Stop::Fault(Fault::Nm)));
}

#[test]
fn a_faulting_store_leaves_the_unit_as_it_was() {
    let mut m = Machine::new();
    m.stack(&[number(7)]);
    let before = m.cpu.x87.clone();
    // FSTP m80 with its last two bytes past the end of memory.
    m.cpu.gpr[3] = 504;
    assert!(matches!(m.run(&[0xdb, 0x3b]), Err(Stop::Fault(Fault::Pf { .. }))));
    assert_eq!(m.cpu.x87, before);
    assert_eq!(m.ram.0[504..512], [0; 8]);
}

#[test]
fn tags_follow_the_contents() {
    let mut m = Machine::new();
    // ST0 to ST4: a number, zero, infinity, an unnormal, a denormal.
    m.stack(&[F80::ONE, F80::ZERO, F80::infinity(false), F80::new(0x3fff, 1), F80::new(0, 1)]);
    // Five pushes leave TOP at 3: ST0 is R3, and R0 to R2 are empty.
    assert_eq!(m.cpu.x87.tag_word(), 0b10_10_10_01_00_11_11_11);
}

/// FSTENV in its four layouts, after FLD from [RBX].
#[test]
fn the_environment_in_each_form() {
    let mut m = Machine::new();
    m.stack(&[F80::ONE]);
    let word = |m: &Machine, at: usize| u32::from_le_bytes(m.data(32)[at..at + 4].try_into().unwrap());
    // 32-bit protected form; the instruction was at 0 and its operand at DATA.
    m.ok(&[0xd9, 0x33]);
    assert_eq!(word(&m, 0), 0xffff_037f);
    assert_eq!(word(&m, 4), 0xffff_3800);
    assert_eq!((word(&m, 12), word(&m, 20)), (0, DATA as u32));
    // All exceptions are masked after it.
    m.control(0x340);
    m.ok(&[0xd9, 0x33]);
    assert_eq!(m.cpu.x87.control, 0x37f);
    // The 16-bit form is 14 bytes.
    m.ram.0[DATA..DATA + 32].fill(0xee);
    m.ok(&[0x66, 0xd9, 0x33]);
    assert_eq!(m.data(6), [0x7f, 0x03, 0x00, 0x38, 0xff, 0x3f]);
    assert_eq!(m.ram.0[DATA + 14], 0xee);
}

#[test]
fn real_mode_keeps_linear_addresses() {
    let mut m = Machine { cpu: Cpu::real16(), ram: Ram([0; 512]) };
    m.cpu.x87.instruction = 0x1234;
    m.cpu.x87.instruction_selector = 0x2000;
    m.cpu.x87.opcode = 0x5ab;
    // FSTENV [0x100].
    m.ok(&[0xd9, 0x36, 0x00, 0x01]);
    // IP is 0x21234: the low 16 bits, then bits 16 to 19 above the opcode.
    assert_eq!(m.data(10)[6..], [0x34, 0x12, 0xab, 0x25]);
    // And back.
    m.cpu.x87 = Default::default();
    m.ok(&[0xd9, 0x26, 0x00, 0x01]);
    assert_eq!((m.cpu.x87.instruction, m.cpu.x87.opcode), (0x21234, 0x5ab));
}

#[test]
fn save_and_restore() {
    let mut m = Machine::new();
    m.stack(&[number(3), number(-4), F80::infinity(true)]);
    m.control(0xf7f);
    let before = m.cpu.x87.clone();
    m.ok(&[0xdd, 0x33]);
    assert_eq!(m.cpu.x87, Default::default());
    m.ok(&[0xdd, 0x23]);
    // The last instruction and operand are restored too.
    assert_eq!(m.cpu.x87, before);
}

#[test]
fn the_undocumented_encodings_work_as_processors_do() {
    let mut m = Machine::new();
    let (a, b) = (number(5), number(9));
    // DC D1 and DE D1 compare as FCOM and FCOMP do.
    m.stack(&[a, b]);
    m.ok(&[0xdc, 0xd1]);
    assert_eq!(m.status() & 0x4500, 0x100);
    m.ok(&[0xde, 0xd1]);
    assert_eq!(m.st(0), Some(b));
    // DD C9 and DF C9 exchange.
    for first in [0xdd, 0xdf] {
        m.stack(&[a, b]);
        m.ok(&[first, 0xc9]);
        assert_eq!((m.st(0), m.st(1)), (Some(b), Some(a)));
    }
    // D9 D9, DF D1 and DF D9 store and pop.
    for code in [[0xd9, 0xd9], [0xdf, 0xd1], [0xdf, 0xd9]] {
        m.stack(&[a, b]);
        m.ok(&code);
        assert_eq!((m.st(0), m.st(1)), (Some(a), None));
    }
    // DF C1 frees ST1 and pops, which leaves both empty.
    m.stack(&[a, b]);
    m.ok(&[0xdf, 0xc1]);
    assert_eq!(m.cpu.x87.empty, 0xff);
}

#[test]
fn reserved_encodings_are_invalid() {
    let mut m = Machine::new();
    for code in [[0xd9, 0xd1], [0xd9, 0xe2], [0xda, 0xe0], [0xdb, 0xe5], [0xde, 0xd8], [0xdf, 0xe1], [0xd9, 0x0b]] {
        assert_eq!(m.run(&code), Err(Stop::Fault(Fault::Ud)), "{code:02x?}");
    }
}

/// Run a unary or two-operand instruction on a stack, to nearest.
fn result(code: &[u8], stack: &[F80]) -> F80 {
    let mut m = Machine::new();
    m.stack(stack);
    m.ok(code);
    m.st(0).unwrap()
}

/// Against values computed with 90 decimal digits.
#[test]
fn sines_and_logarithms_are_correctly_rounded() {
    let one = F80::ONE;
    let half = F80::new(0x3ffe, 1 << 63);
    assert_eq!(result(&[0xd9, 0xfe], &[one]), F80::new(0x3ffe, 0xd76a_a478_4867_7021));
    assert_eq!(result(&[0xd9, 0xff], &[one]), F80::new(0x3ffe, 0x8a51_407d_a834_5c92));
    let mut m = Machine::new();
    m.stack(&[one]);
    m.ok(&[0xd9, 0xf2]);
    assert_eq!((m.st(0), m.st(1)), (Some(one), Some(F80::new(0x3fff, 0xc759_22e5_f71d_2dc5))));
    // atan(1/3): FPATAN of (3, 1).
    assert_eq!(result(&[0xd9, 0xf3], &[number(3), one]), F80::new(0x3ffd, 0xa4bc_7d19_34f7_0924));
    assert_eq!(result(&[0xd9, 0xf0], &[half]), F80::new(0x3ffd, 0xd413_cccf_e779_9211));
    assert_eq!(result(&[0xd9, 0xf1], &[number(10), number(3)]), F80::new(0x4002, 0x9f73_da38_d9d4_a83f));
}

#[test]
fn log_of_one_plus_a_small_number() {
    let small = F80::new(0x3fff - 40, 1 << 63);
    assert_eq!(result(&[0xd9, 0xf9], &[small, F80::ONE]), F80::new(0x3fd7, 0xb8aa_3b29_5bbb_9b9e));
}

#[test]
fn a_tiny_sine_is_below_its_angle() {
    let tiny = F80::new(0x2000, 0x8000_0000_0000_1234);
    let mut m = Machine::new();
    for (control, significand) in [(0x37f, 0x8000_0000_0000_1234), (0xf7f, 0x8000_0000_0000_1233)] {
        m.stack(&[tiny]);
        m.control(control);
        m.ok(&[0xd9, 0xfe]);
        assert_eq!(m.st(0), Some(F80::new(0x2000, significand)));
    }
    // And its cosine is below one.
    m.stack(&[tiny]);
    m.control(0xf7f);
    m.ok(&[0xd9, 0xff]);
    assert_eq!(m.st(0), Some(F80::new(0x3ffe, u64::MAX)));
}

/// -3 / -(1 + 7 * 2^-63): the quotient is just above the middle of two numbers, by 7 * 7 * 2^-126.
#[test]
fn a_quotient_just_over_a_tie_rounds_up() {
    let divisor = F80::new(0xbfff, (1 << 63) + 7);
    // FDIVR ST0, ST1: ST0 = ST1 / ST0.
    let q = result(&[0xd8, 0xf9], &[divisor, number(-3)]);
    assert_eq!(q, F80::new(0x4000, 0xbfff_ffff_ffff_fff6));
}

/// 2^1000 by 3: partial reductions until C2 clears, and 4^500 leaves 1.
#[test]
fn a_remainder_of_a_large_quotient_takes_several_steps() {
    let mut m = Machine::new();
    m.stack(&[F80::new(16383 + 1000, 1 << 63), number(3)]);
    let mut steps = 0;
    loop {
        m.ok(&[0xd9, 0xf8]);
        steps += 1;
        if m.status() & C2 == 0 {
            break;
        }
    }
    assert!(steps > 10, "{steps}");
    assert_eq!(m.st(0), Some(F80::ONE));
}

#[test]
fn an_operand_past_its_segment_is_refused_whole() {
    let mut m = Machine { cpu: Cpu::prot32(), ram: Ram([0; 512]) };
    m.cpu.gpr[3] = DATA as u64;
    // The data segment ends one byte short of an 80-bit operand.
    m.cpu.seg[3].limit = DATA as u32 + 8;
    let before = m.cpu.x87.clone();
    // FLD m80, then FNSTENV, which starts inside the segment and ends outside it.
    for code in [[0xdb, 0x2b], [0xd9, 0x33]] {
        assert_eq!(m.run(&code), Err(Stop::Fault(Fault::Gp(0))));
        assert_eq!(m.cpu.x87, before);
        assert_eq!(m.ram.0[DATA..], [0; 256]);
    }
}
