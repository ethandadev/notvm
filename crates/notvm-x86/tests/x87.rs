//! The x87 against an x86-64 processor.
//!
//! `tests/x86/recorded/x87.bin` holds what Rosetta 2 gave for a fixed set of random cases, and
//! `recorded_results` replays it anywhere. `scripts/x86-record-x87.sh` makes the file, and compares
//! as many more cases as asked. What is compared, and where the manual is followed against
//! Rosetta, is in [`allowed`] and [`check`].
//!
//! Over millions of cases a few more differ, fewer than one in 100,000, those looked at worked
//! out in exact fractions and found in our favour: FPREM1 with a large quotient, where Rosetta 2
//! rounds the quotient the other way, and a division by 1 + a few units in the last place, where it takes
//! the quotient for a tie and drops what breaks it (`a_quotient_just_over_a_tie_rounds_up`).

use std::path::PathBuf;

use notvm_x86::decode::x87::{x87, Function, Place, X87Op};
use notvm_x86::f80::{from_double, from_single, Class, F80};
use notvm_x86::{decode, step, Access, Cpu, Fault, Memory, Mode, Operand, Ports};

const CODE: u64 = 0x3_0000_0000;
const DATA: u64 = 0x3_0001_0000;

/// The unit as FSAVE shows it: registers in stack order, and which are empty by register number.
#[derive(Clone, Debug, PartialEq)]
struct Unit {
    control: u16,
    status: u16,
    empty: u8,
    st: [[u8; 10]; 8],
}

impl Unit {
    fn top(&self) -> usize {
        usize::from(self.status >> 11 & 7)
    }

    fn full(&self, i: usize) -> bool {
        self.empty & 1 << ((self.top() + i) & 7) == 0
    }

    fn load(&self, cpu: &mut Cpu) {
        let x = &mut cpu.x87;
        x.set_control_word(self.control);
        x.set_status_word(self.status);
        x.empty = self.empty;
        for i in 0..8 {
            let n = x.physical(i);
            x.registers[n] = F80::from_bytes(self.st[usize::from(i)]);
        }
    }

    fn of(cpu: &Cpu) -> Unit {
        let x = &cpu.x87;
        Unit {
            control: x.control,
            status: x.status_word(),
            empty: x.empty,
            st: std::array::from_fn(|i| x.registers[x.physical(i as u8)].to_bytes()),
        }
    }
}

#[derive(Clone)]
struct Case {
    code: Vec<u8>,
    flags: u16,
    unit: Unit,
    mem: Vec<u8>,
}

#[derive(Clone)]
struct Outcome {
    unit: Unit,
    mem: Vec<u8>,
    flags: u16,
    ax: u16,
}

/// The instruction at RIP and the memory operand at RBX.
struct Flat {
    code: Vec<u8>,
    data: Vec<u8>,
}

impl Flat {
    fn byte(&mut self, at: u64) -> Result<&mut u8, Fault> {
        let fault = Fault::Pf { addr: at, code: 0 };
        if at >= DATA {
            self.data.get_mut((at - DATA) as usize).ok_or(fault)
        } else {
            self.code.get_mut(at.wrapping_sub(CODE) as usize).ok_or(fault)
        }
    }
}

impl Memory for Flat {
    fn read(&mut self, _: &mut Cpu, at: u64, size: u8, _: Access) -> Result<u64, Fault> {
        let mut v = 0;
        for i in 0..u64::from(size) {
            v |= u64::from(*self.byte(at + i)?) << (8 * i);
        }
        Ok(v)
    }

    fn write(&mut self, _: &mut Cpu, at: u64, size: u8, value: u64, _: Access) -> Result<(), Fault> {
        self.byte(at + u64::from(size) - 1)?;
        for i in 0..u64::from(size) {
            *self.byte(at + i)? = (value >> (8 * i)) as u8;
        }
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

fn instruction(code: &[u8]) -> Option<X87Op> {
    match decode(code, Mode::Long64).ok()?.operands[1] {
        Operand::Imm(fop) => x87(fop as u16),
        _ => None,
    }
}

fn memory_size(code: &[u8]) -> usize {
    match decode(code, Mode::Long64).map(|i| i.operands[0]) {
        Ok(Operand::Mem { size, .. }) => size.into(),
        _ => 0,
    }
}

fn interpret(case: &Case) -> Result<Outcome, String> {
    let mut cpu = Cpu::long64();
    cpu.gpr[3] = DATA;
    cpu.flags = u64::from(case.flags) | 0x202;
    cpu.rip = CODE;
    case.unit.load(&mut cpu);
    let mut mem = Flat { code: case.code.clone(), data: case.mem.clone() };
    step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
    Ok(Outcome { unit: Unit::of(&cpu), mem: mem.data, flags: cpu.flags as u16 & 0x8d5, ax: cpu.gpr[0] as u16 })
}

/// The instructions whose last bit Intel's processors do not promise.
fn transcendental(op: X87Op) -> bool {
    use Function::*;
    matches!(op, X87Op::Apply(Exp2Minus1 | Sine | Cosine | SineCosine | Tangent | Arctangent | YLog2X | YLog2XPlus1))
}

/// The status bits the manual defines after this instruction.
fn defined(op: X87Op) -> u16 {
    use Function::*;
    const ALWAYS: u16 = 0x3f | 0x40 | 7 << 11;
    const C1: u16 = 0x200;
    const C2: u16 = 0x400;
    const CODES: u16 = 0x4700;
    ALWAYS
        | match op {
            X87Op::Compare { .. } | X87Op::Test | X87Op::Examine => CODES,
            X87Op::Apply(Remainder | RemainderNearest) => CODES,
            X87Op::Apply(Sine | Cosine | SineCosine | Tangent) => C1 | C2,
            X87Op::LoadEnvironment | X87Op::Restore | X87Op::Initialize => CODES,
            _ => C1,
        }
}

/// The operand an empty register or a denormal would make of the case.
fn operands(case: &Case, op: X87Op) -> Vec<Option<F80>> {
    let st = |i: u8| case.unit.full(i.into()).then(|| F80::from_bytes(case.unit.st[usize::from(i)]));
    match op {
        X87Op::Arithmetic(_, Place::St(i)) => vec![st(0), st(i)],
        X87Op::Arithmetic(_, place) => vec![st(0), in_memory(case, place)],
        X87Op::ArithmeticTo { i, .. } => vec![st(0), st(i)],
        X87Op::Apply(
            Function::Scale
            | Function::Remainder
            | Function::RemainderNearest
            | Function::Arctangent
            | Function::YLog2X
            | Function::YLog2XPlus1,
        ) => {
            vec![st(0), st(1)]
        }
        _ => Vec::new(),
    }
}

/// A floating memory operand, extended.
fn in_memory(case: &Case, place: Place) -> Option<F80> {
    let mut b = [0; 8];
    b[..case.mem.len().min(8)].copy_from_slice(&case.mem[..case.mem.len().min(8)]);
    Some(match place {
        Place::Single => from_single(u64::from_le_bytes(b) as u32).value,
        Place::Double => from_double(u64::from_le_bytes(b)).value,
        _ => F80::ZERO,
    })
}

/// Where Rosetta 2 leaves the manual by so much that the case is not compared.
fn allowed(case: &Case, op: X87Op) -> bool {
    let operands = operands(case, op);
    // Arithmetic on an empty register: the manual gives the default NaN; Rosetta 2 passes on the
    // other operand when that is a NaN.
    let empty_and_nan =
        operands.contains(&None) && operands.iter().flatten().any(|v| matches!(v.class(), Class::Nan { .. }));
    // F2XM1 is undefined outside -1 to 1.
    let undefined = op == X87Op::Apply(Function::Exp2Minus1)
        && case.unit.full(0)
        && matches!(F80::from_bytes(case.unit.st[0]).class(), Class::Finite { exponent: 0.., significand }
            if significand != 1 << 63 || F80::from_bytes(case.unit.st[0]).absolute() != F80::ONE);
    // FYL2XP1: Rosetta 2 adds 1 to x first, which for a small x loses half of it or all.
    let small = op == X87Op::Apply(Function::YLog2XPlus1)
        && case.unit.full(0)
        && matches!(F80::from_bytes(case.unit.st[0]).class(), Class::Finite { exponent: ..-32, .. });
    // FBLD onto a full stack: Rosetta 2 loads where the manual has a stack overflow.
    let overflow = op == X87Op::Load(Place::Bcd) && case.unit.full(7);
    // FYL2XP1 of -1 or less has no logarithm: invalid here, a number from Rosetta 2.
    let below = op == X87Op::Apply(Function::YLog2XPlus1)
        && case.unit.full(0)
        && F80::from_bytes(case.unit.st[0]).negative()
        && matches!(F80::from_bytes(case.unit.st[0]).class(), Class::Finite { exponent: 0.., .. } | Class::Infinity);
    // F2XM1 of an infinity: -1 and plus infinity here; Rosetta 2 gives -0.5 and 0.
    let infinite = op == X87Op::Apply(Function::Exp2Minus1)
        && case.unit.full(0)
        && F80::from_bytes(case.unit.st[0]).class() == Class::Infinity;
    // FPTAN, FSINCOS and FXTRACT with no room to push: the stack fault is all that happens here;
    // Rosetta 2 also looks at the operand.
    let no_room =
        matches!(op, X87Op::Apply(Function::Tangent | Function::SineCosine | Function::Extract)) && case.unit.full(7);
    empty_and_nan || undefined || small || overflow || below || infinite || no_room
}

/// Units in the last place a transcendental result may be from Rosetta 2's. Ours is rounded from
/// far more bits and Rosetta 2's is up to 2 from it (`sines_and_logarithms_are_correctly_rounded`).
fn tolerance(case: &Case, op: X87Op) -> u128 {
    // In FYL2XP1 it also loses a bit of a small x for each bit of its exponent.
    match F80::from_bytes(case.unit.st[0]).class() {
        Class::Finite { exponent, .. } if exponent < 0 && op == X87Op::Apply(Function::YLog2XPlus1) => {
            2 + (2 << (-exponent).min(64))
        }
        _ => 2,
    }
}

/// Units in the last place between two numbers of the same sign.
fn distance(a: [u8; 10], b: [u8; 10]) -> u128 {
    // The exponent and significand without the integer bit, as one number that steps by one.
    let ordinal = |v: [u8; 10]| {
        let v = F80::from_bytes(v);
        u128::from(v.sign_exponent) << 63 | u128::from(v.significand & !(1 << 63))
    };
    ordinal(a).abs_diff(ordinal(b))
}

/// Which registers a stored tag word calls empty. Rosetta 2 keeps what FRSTOR was given for the
/// others, where the manual says the tag follows the contents (`tags_follow_the_contents`).
fn empties(image: &[u8]) -> u8 {
    let word = u16::from_le_bytes([image[8], image[9]]);
    (0..8).filter(|n| word >> (2 * n) & 3 == 3).fold(0, |m, n| m | 1 << n)
}

/// Compare one case. `Ok(true)` is a transcendental result a little away.
fn check(case: &Case, wanted: &Outcome) -> Result<bool, String> {
    let op = instruction(&case.code).ok_or("not an instruction")?;
    let got = interpret(case)?;
    let mut wrong = String::new();
    let mut near = false;
    let (g, w) = (&got.unit, &wanted.unit);
    let mut status = defined(op);
    let stack_fault = g.status & 0x40 != 0 && case.unit.status & 0x40 == 0;
    let overflow = stack_fault && g.status & 0x200 != 0;
    // Rosetta 2 keeps C1 over a load without an overflow, which the manual clears it on, and does
    // not give it the direction of a sine's rounding.
    if (matches!(op, X87Op::Load(_) | X87Op::Push(_)) && !overflow) || transcendental(op) {
        status &= !0x200;
    }
    // The manual leaves FPREM's codes open after a stack fault.
    if matches!(op, X87Op::Apply(Function::Remainder | Function::RemainderNearest)) && stack_fault {
        status &= !0x4500;
    }
    // A denormal divided by zero: the zero divide comes first (manual, "Priority among
    // simultaneous exceptions"); Rosetta 2 flags both when the denormal is in memory.
    if g.status & 4 != 0 {
        status &= !2;
    }
    // Precision: Rosetta 2 leaves it clear for some results of transcendentals that are not exact
    // (tiny or huge operands), and sets it beside a stack fault in FPTAN.
    if (transcendental(op) && g.status & 0x20 != 0) || stack_fault {
        status &= !0x20;
    }
    // Or a denormal operand of a logarithm whose other operand is zero or infinity.
    if matches!(op, X87Op::Apply(Function::YLog2X | Function::YLog2XPlus1)) && g.status & 2 != 0 {
        status &= !2;
    }
    // Nor does it report the underflow of a denormal one.
    if transcendental(op) && (g.status ^ w.status) & 0x10 != 0 {
        status &= !0x10;
    }
    if g.status & status != w.status & status {
        wrong += &format!(" status {:04x} not {:04x}", g.status & status, w.status & status);
    }
    if g.control != w.control {
        wrong += &format!(" control {:04x} not {:04x}", g.control, w.control);
    }
    if g.empty != w.empty {
        wrong += &format!(" empty {:02x} not {:02x}", g.empty, w.empty);
    }
    for i in 0..8 {
        if w.full(i) && g.st[i] != w.st[i] {
            if transcendental(op) && distance(g.st[i], w.st[i]) <= tolerance(case, op) {
                near = true;
            } else {
                wrong += &format!(" st{i} {:?} not {:?}", F80::from_bytes(g.st[i]), F80::from_bytes(w.st[i]));
            }
        }
    }
    // FSTENV and FSAVE: the words, without where the last instruction was, which Rosetta 2 leaves
    // zero, and without the unused halves.
    let same_memory = if matches!(op, X87Op::StoreEnvironment | X87Op::Save) {
        let words = got.mem[..2] == wanted.mem[..2] && got.mem[4..6] == wanted.mem[4..6];
        let registers = op != X87Op::Save
            || (0..8).all(|i| !case.unit.full(i) || got.mem[28 + 10 * i..][..10] == wanted.mem[28 + 10 * i..][..10]);
        words && registers && empties(&got.mem) == empties(&wanted.mem)
    } else {
        got.mem == wanted.mem
    };
    if !same_memory {
        wrong += &format!(" memory {:02x?} not {:02x?}", got.mem, wanted.mem);
    }
    if got.flags != wanted.flags {
        wrong += &format!(" flags {:x} not {:x}", got.flags, wanted.flags);
    }
    if matches!(op, X87Op::StoreStatus { ax: true }) && got.ax & status != wanted.ax & status {
        wrong += &format!(" ax {:x} not {:x}", got.ax, wanted.ax);
    }
    if wrong.is_empty() {
        return Ok(near);
    }
    let stack: Vec<String> = (0..8)
        .filter(|&i| case.unit.full(i))
        .map(|i| {
            let v = F80::from_bytes(case.unit.st[i]);
            format!("{i}={:04x}:{:016x}", v.sign_exponent, v.significand)
        })
        .collect();
    Err(format!(
        "{:02x?} control {:04x} status {:04x} mem {:02x?} stack [{}]:{wrong}",
        case.code,
        case.unit.control,
        case.unit.status,
        &case.mem[..case.mem.len().min(12)],
        stack.join(" ")
    ))
}

#[path = "x87/cases.rs"]
mod cases;
#[path = "x87/file.rs"]
mod file;

fn recorded() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/x86/recorded/x87.bin")
}

/// Fail with every kind of instruction that differs, once each.
fn report<'a>(all: impl Iterator<Item = (&'a Case, &'a Outcome)>) {
    let (mut total, mut failed, mut near, mut left_out) = (0, 0, 0, 0);
    let mut first = std::collections::BTreeMap::new();
    for (case, wanted) in all {
        total += 1;
        let op = instruction(&case.code);
        if op.is_some_and(|op| allowed(case, op)) {
            left_out += 1;
            continue;
        }
        match check(case, wanted) {
            Ok(one_off) => near += usize::from(one_off),
            Err(why) => {
                failed += 1;
                let entry = first.entry(format!("{op:?}")).or_insert((0, why));
                entry.0 += 1;
            }
        }
    }
    println!("{total} cases: {failed} differ, {near} a little off in a sine or logarithm, {left_out} left out");
    for (op, (count, why)) in &first {
        println!("{count} {op}: {why}");
    }
    assert_eq!(failed, 0);
}

#[test]
fn recorded_results() {
    let data = std::fs::read(recorded()).expect("tests/x86/recorded/x87.bin");
    let all = file::read(&data);
    assert!(all.len() >= 40_000, "{} cases", all.len());
    report(all.iter().map(|(c, o)| (c, o)));
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("scripts/x86-record-x87.sh sets {name}"))
}

#[test]
#[ignore = "for scripts/x86-record-x87.sh"]
fn write_inputs() {
    let count = variable("X87_CASES").parse().unwrap();
    let seed = variable("X87_SEED").parse().unwrap();
    let mut out = Vec::new();
    for case in cases::generate(seed, count) {
        file::write_full(&mut out, &case);
    }
    std::fs::write(variable("X87_INPUTS"), out).unwrap();
}

#[test]
#[ignore = "for scripts/x86-record-x87.sh"]
fn compare_results() {
    let data = std::fs::read(variable("X87_RESULTS")).unwrap();
    let all: Vec<_> = data.as_chunks::<{ file::RECORD }>().0.iter().map(|r| file::read_full(r)).collect();
    if std::env::var("X87_SAVE").is_ok() {
        std::fs::write(recorded(), file::write(&all)).unwrap();
    }
    report(all.iter().map(|(c, o)| (c, o)));
}
