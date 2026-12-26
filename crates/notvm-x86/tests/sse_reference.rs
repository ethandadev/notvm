//! The SIMD instructions against an x86-64 processor, one at a time.
//!
//! `tests/x86/recorded/sse.bin` holds what Rosetta 2 gave for random cases of every form the
//! decoder has, with NaNs, denormals and the ends of the ranges in every place, and
//! `recorded_results` replays it anywhere. `scripts/x86-record-sse.sh` makes the file, and compares
//! as many more cases as asked.
//!
//! Where Rosetta 2 does not do what Intel's manual says, the manual is followed: see `expected`.
//! One more is outside what a case holds: Rosetta 2's EMMS leaves TOP where it was, where the
//! manual puts it at zero.

use std::path::PathBuf;

use notvm_x86::decode::sse::{Vector, V};
use notvm_x86::f80::F80;
use notvm_x86::flags::{CF, STATUS, ZF};
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Operand, Ports};

#[path = "sse/cases.rs"]
mod cases;
#[path = "sse/file.rs"]
mod file;

const CODE: u64 = 0x3_0000_0000;
const DATA: u64 = 0x3_0001_0000;
const WINDOW: usize = 32;
const STATE: usize = 144;
const RECORD: usize = 16 + 2 * STATE;

/// The registers of a case: XMM0, 1, 2 and 8, MM0 and 1, RAX, RCX and RDX. RBX and RDI hold the
/// address of the memory.
#[derive(Clone, PartialEq, Debug)]
struct State {
    xmm: [u128; 4],
    mm: [u64; 2],
    gpr: [u64; 3],
    mxcsr: u32,
    flags: u32,
    mem: [u8; WINDOW],
}

const XMM: [usize; 4] = [0, 1, 2, 8];

#[derive(Clone)]
struct Case {
    code: Vec<u8>,
    state: State,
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

fn interpret(case: &Case) -> Result<State, String> {
    let s = &case.state;
    let mut cpu = Cpu::long64();
    cpu.seg[1].selector = 3;
    for (i, &n) in XMM.iter().enumerate() {
        cpu.xmm[n] = s.xmm[i];
    }
    for (i, &v) in s.mm.iter().enumerate() {
        cpu.x87.registers[i] = F80::new(0xffff, v);
    }
    cpu.gpr[..3].copy_from_slice(&s.gpr);
    cpu.gpr[3] = DATA;
    cpu.gpr[7] = DATA;
    cpu.mxcsr = s.mxcsr;
    cpu.flags = u64::from(s.flags) | 0x202;
    cpu.rip = CODE;
    let mut mem = Flat { code: case.code.clone(), data: s.mem };
    step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
    if cpu.rip != CODE + case.code.len() as u64 {
        return Err(format!("RIP at {:x}", cpu.rip));
    }
    Ok(State {
        xmm: XMM.map(|n| cpu.xmm[n]),
        mm: [cpu.x87.registers[0].significand, cpu.x87.registers[1].significand],
        gpr: [cpu.gpr[0], cpu.gpr[1], cpu.gpr[2]],
        mxcsr: cpu.mxcsr,
        flags: cpu.flags as u32 & STATUS as u32,
        mem: mem.data,
    })
}

/// Rosetta's reciprocal and root of one are not ours: makers differ, within 1.5 * 2^-12 of the
/// truth. Lanes that are so near each other count as the same.
fn near(a: u128, b: u128) -> bool {
    (0..4).all(|i| {
        let (a, b) = ((a >> (32 * i)) as u32, (b >> (32 * i)) as u32);
        let (x, y) = (f32::from_bits(a), f32::from_bits(b));
        a == b || ((x - y) / y).abs() < 3.0 / 4096.0
    })
}

/// Where Rosetta 2 does otherwise than the manual, taken out of what it gave before comparing.
fn expected(v: Vector, i: &Insn, got: &State, wanted: &mut State) {
    // A NaN against a denormal in another place or this one: by the manual's order of exceptions a
    // NaN hides the denormal, as it does in arithmetic. Rosetta 2 reports the denormal from
    // comparisons with a signalling NaN, and from CMPUNORD and CMPORD with any.
    let unordered = v.op == V::Cmp && matches!(i.operands[2], Operand::Imm(n) if n & 3 == 3);
    if matches!(v.op, V::Cmp | V::Comi | V::Ucomi) && (got.mxcsr & 1 != 0 || unordered) && got.mxcsr | 2 == wanted.mxcsr
    {
        wanted.mxcsr = got.mxcsr;
    }
    // PTEST clears SF, AF, PF and OF; Rosetta 2 gives SF a value.
    if v.op == V::Ptest {
        wanted.flags &= (ZF | CF) as u32;
    }
    if matches!(v.op, V::Rcp | V::Rsqrt) {
        for n in 0..4 {
            if near(got.xmm[n], wanted.xmm[n]) {
                wanted.xmm[n] = got.xmm[n];
            }
        }
    }
}

fn check(case: &Case, wanted: &State) -> Result<(), String> {
    let insn = decode(&case.code, Mode::Long64).map_err(|_| "cut off".to_string())?;
    let v = insn.vector.ok_or("not decoded")?;
    let got = interpret(case)?;
    let mut wanted = wanted.clone();
    wanted.flags &= STATUS as u32;
    expected(v, &insn, &got, &mut wanted);
    if got == wanted {
        return Ok(());
    }
    let s = &case.state;
    let mut wrong = format!("{:02x?} mxcsr {:x}", case.code, s.mxcsr);
    for (n, &register) in XMM.iter().enumerate() {
        if got.xmm[n] != s.xmm[n] || got.xmm[n] != wanted.xmm[n] || s.xmm[n] != 0 {
            wrong +=
                &format!("\n  xmm{} {:032x} got {:032x} wanted {:032x}", register, s.xmm[n], got.xmm[n], wanted.xmm[n]);
        }
    }
    if got.mm != wanted.mm || s.mm != [0; 2] {
        wrong += &format!("\n  mm {:x?} got {:x?} wanted {:x?}", s.mm, got.mm, wanted.mm);
    }
    if got.gpr != wanted.gpr || s.gpr != [0; 3] {
        wrong += &format!("\n  gpr {:x?} got {:x?} wanted {:x?}", s.gpr, got.gpr, wanted.gpr);
    }
    if got.mem != wanted.mem || s.mem != [0; WINDOW] {
        wrong += &format!("\n  mem {:02x?}\n  got {:02x?}\n  wanted {:02x?}", s.mem, got.mem, wanted.mem);
    }
    wrong += &format!(
        "\n  mxcsr got {:x} wanted {:x}, flags got {:x} wanted {:x}",
        got.mxcsr, wanted.mxcsr, got.flags, wanted.flags
    );
    Err(wrong)
}

fn recorded() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/x86/recorded/sse.bin")
}

/// Fail with every form that differs, once each.
fn report<'a>(all: impl Iterator<Item = (&'a Case, &'a State)>) {
    let (mut total, mut failed) = (0, 0);
    let mut first = std::collections::BTreeMap::new();
    for (case, wanted) in all {
        total += 1;
        if let Err(why) = check(case, wanted) {
            failed += 1;
            let name = decode(&case.code, Mode::Long64)
                .ok()
                .and_then(|i| i.vector)
                .map(|v| format!("{}{}", v.name().0, v.name().1));
            first.entry(name).or_insert((0, why)).0 += 1;
        }
    }
    println!("{total} cases, {failed} differ");
    for (name, (count, why)) in &first {
        println!("{name:?} x{count}: {why}");
    }
    assert_eq!(failed, 0);
}

#[test]
fn recorded_results() {
    let data = std::fs::read(recorded()).expect("tests/x86/recorded/sse.bin");
    let all = file::read(&data);
    assert!(all.len() >= 10_000, "{} cases", all.len());
    report(all.iter().map(|(c, o)| (c, o)));
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("scripts/x86-record-sse.sh sets {name}"))
}

#[test]
#[ignore = "for scripts/x86-record-sse.sh"]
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
#[ignore = "for scripts/x86-record-sse.sh"]
fn compare_results() {
    let data = std::fs::read(variable("X86_RESULTS")).unwrap();
    let all: Vec<_> = data.as_chunks::<RECORD>().0.iter().map(|r| file::read_full(r)).collect();
    if std::env::var("X86_SAVE").is_ok() {
        std::fs::write(recorded(), file::write(&all)).unwrap();
    }
    report(all.iter().map(|(c, o)| (c, o)));
}
