//! The interpreter against an x86-64 processor, in 64-bit user code.
//!
//! `tests/x86/recorded/integer.bin` holds what Rosetta 2 gave for a fixed set of random cases, and
//! `recorded_results` replays it anywhere. `scripts/x86-record.sh` makes the file, and compares as
//! many more cases as asked. Flags the manuals leave undefined are not compared.

use std::path::PathBuf;

use notvm_x86::flags::{AF, CF, DF, OF, PF, SF, STATUS, ZF};
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Op, Operand, Ports};

const CODE: u64 = 0x3_0000_0000;
const DATA: u64 = 0x3_0001_0000;
const WINDOW: usize = 64;
const RECORD: usize = 448;

/// Instructions and the state they start from, then the state they left.
#[derive(Clone, PartialEq)]
struct Case {
    code: Vec<u8>,
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

#[derive(Clone)]
struct Outcome {
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

struct Flat {
    code: Vec<u8>,
    data: [u8; WINDOW],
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

/// The flags this instruction leaves undefined, from the state before it, and whether it defines the
/// others it names.
fn flags_left(i: &Insn, cpu: &Cpu) -> (u64, u64) {
    use Op::*;
    let bits = 8 * u64::from(i.opsize);
    let count = |o: Operand| {
        let raw = match o {
            Operand::Imm(n) => n,
            _ => cpu.gpr[1],
        };
        raw & if i.opsize == 8 { 63 } else { 31 }
    };
    let many = |n: u64| if n > 1 { OF } else { 0 };
    match i.op {
        And | Or | Xor | Test => (AF, STATUS),
        Add | Adc | Sub | Sbb | Cmp | Neg | Popcnt | Xadd => (0, STATUS),
        // Not undefined: Rosetta 2 gives these as of destination less accumulator, the reverse of
        // the manual, so only ZF is compared. tests/manual.rs holds the manual's rule.
        Cmpxchg => (STATUS & !ZF, STATUS),
        Shl | Shr | Sar => match count(i.operands[1]) {
            0 => (0, 0),
            n => {
                let cf = if i.op != Sar && n >= bits { CF } else { 0 };
                (AF | many(n) | cf, STATUS)
            }
        },
        Rol | Ror | Rcl | Rcr => match count(i.operands[1]) {
            0 => (0, 0),
            n => (many(n), CF | OF),
        },
        Shld | Shrd => match count(i.operands[2]) {
            0 => (0, 0),
            n => (AF | many(n), STATUS),
        },
        Mul | Imul => (SF | ZF | AF | PF, STATUS),
        Div | Idiv => (STATUS, STATUS),
        Bt | Bts | Btr | Btc => (OF | SF | AF | PF, CF | OF | SF | AF | PF),
        Bsf | Bsr | Tzcnt | Lzcnt => (CF | OF | SF | AF | PF, STATUS),
        _ => (0, 0),
    }
}

/// Run a case on our processor: the outcome, and the flags not to compare.
fn interpret(case: &Case) -> Result<(Outcome, u64), String> {
    let mut cpu = Cpu::long64();
    cpu.seg[1].selector = 3;
    cpu.gpr = case.gpr;
    cpu.flags = case.flags | 0x202;
    cpu.rip = CODE;
    let mut mem = Flat { code: case.code.clone(), data: case.mem };
    let end = CODE + case.code.len() as u64;
    let mut undefined = 0;
    for _ in 0..1000 {
        if cpu.rip == end {
            let outcome = Outcome { gpr: cpu.gpr, flags: cpu.flags, mem: mem.data };
            return Ok((outcome, undefined));
        }
        let insn = decode(&case.code[(cpu.rip - CODE) as usize..], Mode::Long64).map_err(|_| "cut off".to_string())?;
        let (left, defined) = flags_left(&insn, &cpu);
        undefined = undefined & !defined | left;
        step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?} at {:x}", cpu.rip))?;
    }
    Err("did not end".to_string())
}

fn check(case: &Case, wanted: &Outcome) -> Result<(), String> {
    let (got, undefined) = interpret(case)?;
    let compared = (STATUS | DF) & !undefined;
    let mut wrong = String::new();
    // After a 32-bit CMPXCHG that found its value, Rosetta 2 clears the top of RAX; by the manual
    // the accumulator is not written at all.
    let found =
        decode(&case.code, Mode::Long64).is_ok_and(|i| i.op == Op::Cmpxchg && i.opsize == 4 && wanted.flags & ZF != 0);
    for n in 0..16 {
        let part = if found && n == 0 { u64::from(u32::MAX) } else { u64::MAX };
        if got.gpr[n] & part != wanted.gpr[n] & part {
            wrong += &format!(" r{n} {:x} not {:x}", got.gpr[n], wanted.gpr[n]);
        }
    }
    if got.flags & compared != wanted.flags & compared {
        wrong += &format!(" flags {:x} not {:x}", got.flags & compared, wanted.flags & compared);
    }
    if got.mem != wanted.mem {
        wrong += &format!(" memory {:02x?} not {:02x?}", got.mem, wanted.mem);
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        let used: Vec<String> = (0..16).map(|n| format!("{:x}", case.gpr[n])).collect();
        Err(format!("{:02x?} flags {:x} regs {}:{wrong}", case.code, case.flags, used.join(" ")))
    }
}

#[path = "reference/cases.rs"]
mod cases;
#[path = "reference/file.rs"]
mod file;

fn recorded() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/x86/recorded/integer.bin")
}

/// Fail with every kind of instruction that differs, once each.
fn report<'a>(all: impl Iterator<Item = (&'a Case, &'a Outcome)>) {
    let (mut total, mut failed) = (0, 0);
    let mut first = std::collections::BTreeMap::new();
    for (case, wanted) in all {
        total += 1;
        if let Err(why) = check(case, wanted) {
            failed += 1;
            let op = decode(&case.code, Mode::Long64).map(|i| (i.op.name(), i.opsize));
            first.entry(format!("{op:?}")).or_insert(why);
        }
    }
    println!("{total} cases, {failed} differ");
    for (op, why) in &first {
        println!("{op}: {why}");
    }
    assert_eq!(failed, 0);
}

#[test]
fn recorded_results() {
    let data = std::fs::read(recorded()).expect("tests/x86/recorded/integer.bin");
    let all = file::read(&data);
    assert!(all.len() >= 10_000, "{} cases", all.len());
    report(all.iter().map(|(c, o)| (c, o)));
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("scripts/x86-record.sh sets {name}"))
}

#[test]
#[ignore = "for scripts/x86-record.sh"]
fn write_inputs() {
    let count = variable("X86_CASES").parse().unwrap();
    let seed = variable("X86_SEED").parse().unwrap();
    let mut out = Vec::new();
    for case in cases::generate(seed, count) {
        file::write_full(&mut out, &case);
    }
    std::fs::write(variable("X86_INPUTS"), out).unwrap();
}

#[test]
#[ignore = "for scripts/x86-record.sh"]
fn compare_results() {
    let data = std::fs::read(variable("X86_RESULTS")).unwrap();
    let all: Vec<_> = data.as_chunks::<RECORD>().0.iter().map(|r| file::read_full(r)).collect();
    if std::env::var("X86_SAVE").is_ok() {
        std::fs::write(recorded(), file::write(&all)).unwrap();
    }
    report(all.iter().map(|(c, o)| (c, o)));
}
