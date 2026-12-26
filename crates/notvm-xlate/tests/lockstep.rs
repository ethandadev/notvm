//! Translated code against the interpreter: over the cases recorded for it, and over random
//! blocks. Every register, all of memory and all six flags must agree after each block, also the
//! flags the manuals leave undefined. Each word that may fault is checked too: the code is cut
//! there, and the registers, memory and the flags rebuilt from the fault table must be those of
//! before its instruction.
//!
//! `NOTVM_XLATE_BLOCKS` and `NOTVM_XLATE_SEED` set the random run.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::collections::BTreeMap;

use notvm_x86::flags::{AF, CF, DF, OF, PF, SF, STATUS, ZF};
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Op, Operand, Ports};
use notvm_xlate::{translate, translate_with, Block, Code, Order};

const CODE: u64 = 0x3_0000_0000;
const DATA: u64 = 0x3_0001_0000;
/// How much of the data is mapped and compared.
const REGION: usize = 0x1000;
const WINDOW: usize = 64;
const RECORD: usize = 448;

/// What notvm-x86's reference test keeps in its file: instructions and the state they start from.
struct Case {
    code: Vec<u8>,
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

struct Outcome {
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

#[path = "../../notvm-x86/tests/reference/file.rs"]
#[allow(dead_code)]
mod file;
#[path = "lockstep/host.rs"]
mod host;
#[path = "lockstep/random.rs"]
mod random;

use host::{Entry, Host};

/// The interpreter's memory: the block's code, and the data.
struct Flat {
    code: Vec<u8>,
    data: Vec<u8>,
    /// An access that LDAPR, STLR or LSE would refuse: across a 16-byte line.
    crossed: bool,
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
    fn read(&mut self, _: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        self.crossed |= why != Access::Fetch && at % 16 + u64::from(size) > 16;
        let mut v = 0;
        for i in 0..u64::from(size) {
            v |= u64::from(*self.byte(at.wrapping_add(i))?) << (8 * i);
        }
        Ok(v)
    }

    fn write(&mut self, _: &mut Cpu, at: u64, size: u8, value: u64, _: Access) -> Result<(), Fault> {
        self.crossed |= at % 16 + u64::from(size) > 16;
        self.byte(at.wrapping_add(u64::from(size) - 1))?;
        for i in 0..u64::from(size) {
            *self.byte(at.wrapping_add(i))? = (value >> (8 * i)) as u8;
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

/// The state a run starts from.
#[derive(Clone)]
struct Start {
    gpr: [u64; 16],
    flags: u64,
    fs: u64,
    gs: u64,
    data: Vec<u8>,
}

/// Instructions decoded from `code` from `at` on, up to the end or one that does not decode.
fn decode_from(code: &[u8], mut at: usize) -> Vec<Insn> {
    let mut all = Vec::new();
    while at < code.len() {
        let Ok(insn) = decode(&code[at..], Mode::Long64) else { break };
        at += usize::from(insn.len);
        all.push(insn);
    }
    all
}

fn processor(start: &Start) -> Cpu {
    let mut cpu = Cpu::long64();
    cpu.seg[1].selector = 3;
    cpu.gpr = start.gpr;
    cpu.flags = start.flags | 0x202;
    cpu.rip = CODE;
    cpu.seg[4].base = start.fs;
    cpu.seg[5].base = start.gs;
    cpu
}

/// What the run of a block found.
struct Ran {
    cpu: Cpu,
    mem: Flat,
    /// Instructions translated, words made for them, and sites checked.
    words: usize,
    done: usize,
    sites: usize,
}

/// Why a block was not compared.
#[derive(Debug)]
enum Skipped {
    /// Nothing of it was translated.
    NotTranslated,
    /// Ordered instructions cannot make one of its accesses, which crosses 16 bytes.
    Crosses16,
}

/// What may be left to the interpreter in the recorded cases.
const INTERPRETED: [&str; 16] = [
    "cmps",
    "cmpxchg8b",
    "div",
    "idiv",
    "enter",
    "jcxz",
    "lods",
    "loop",
    "loope",
    "loopne",
    "movs",
    "popf",
    "pushf",
    "scas",
    "stos",
    "xlatb",
];

/// The interpreter and translated code over one block that starts at `at`, compared.
fn lockstep(
    host: &mut Host,
    cpu: &Cpu,
    data: &[u8],
    code: &[u8],
    order: Order,
    check_sites: bool,
) -> Result<Result<Ran, String>, Skipped> {
    let at = (cpu.rip - CODE) as usize;
    let insns = decode_from(code, at);
    let block = Block { start: cpu.rip, mode: Mode::Long64, insns: &insns };
    let translated: Code = translate(&block, order);
    if translated.done == 0 {
        return Err(Skipped::NotTranslated);
    }
    let mut reference = cpu.clone();
    let mut mem = Flat { code: code.to_vec(), data: data.to_vec(), crossed: false };
    // The interpreter's state before each instruction.
    let mut before = Vec::new();
    let mut locked_crossing = false;
    for insn in &insns[..translated.done] {
        if check_sites {
            before.push((reference.gpr, reference.flags, mem.data.clone()));
        }
        mem.crossed = false;
        if let Err(stop) = step(&mut reference, &mut mem, &mut NoPorts) {
            return Ok(Err(format!("the interpreter stopped: {stop:?} at {:x}", reference.rip)));
        }
        let locked = insn.lock || insn.op == Op::Xchg;
        locked_crossing |= mem.crossed && (locked || order == Order::Acquire);
    }
    if locked_crossing {
        return Err(Skipped::Crosses16);
    }
    let entry = |host: &mut Host| {
        host.data.copy_from_slice(data);
        let mut e = Entry::default();
        e.context.gpr = cpu.gpr;
        e.context.flags = cpu.flags;
        e.context.fs_base = cpu.seg[4].base;
        e.context.gs_base = cpu.seg[5].base;
        e
    };
    let mut wrong = String::new();
    let mut e = entry(host);
    host.run(&translated.words, &mut e);
    let context = e.context;
    for n in 0..16 {
        if context.gpr[n] != reference.gpr[n] {
            wrong += &format!(" r{n} {:x} not {:x}", context.gpr[n], reference.gpr[n]);
        }
    }
    if context.flags != reference.flags {
        wrong += &format!(" flags {:x} not {:x}", context.flags, reference.flags);
    }
    if context.refused != 0 {
        wrong += " refused";
    }
    if context.rip != reference.rip {
        wrong += &format!(" rip {:x} not {:x}", context.rip, reference.rip);
    }
    if host.data != mem.data {
        let at = host.data.iter().zip(&mem.data).position(|(a, b)| a != b).unwrap();
        wrong += &format!(" memory at {at:#x}: {:02x} not {:02x}", host.data[at], mem.data[at]);
    }
    if check_sites && wrong.is_empty() {
        for site in &translated.faults {
            let (gpr, flags, memory) = &before[site.insn as usize];
            let mut e = entry(host);
            host.run_to(&translated.words, site, &mut e);
            let rebuilt = site.flags.rebuild(e.saved, e.nzcv, e.result, e.operands);
            let rip = cpu.rip + insns[..site.insn as usize].iter().map(|i| u64::from(i.len)).sum::<u64>();
            if e.context.gpr != *gpr || rebuilt != *flags || site.rip != rip || host.data != &memory[..] {
                wrong += &format!(
                    " at the site of word {} (instruction {}): flags {rebuilt:x} not {flags:x}, rip {:x} not {rip:x}, \
                     registers {}, memory {}",
                    site.word,
                    site.insn,
                    site.rip,
                    if e.context.gpr == *gpr { "right" } else { "wrong" },
                    if host.data == &memory[..] { "right" } else { "wrong" },
                );
                break;
            }
        }
    }
    if !wrong.is_empty() {
        let names: Vec<String> =
            insns[..translated.done].iter().map(|i| format!("{} {:?}", i.op.name(), i.operands)).collect();
        return Ok(Err(format!(
            "{order:?}: {:02x?} regs {:x?} flags {:x}:{wrong}\n{}",
            &code[at..],
            cpu.gpr,
            cpu.flags,
            names.join("\n")
        )));
    }
    let sites = if check_sites { translated.faults.len() } else { 0 };
    Ok(Ok(Ran { cpu: reference, mem, words: translated.words.len(), done: translated.done, sites }))
}

/// The flags this instruction leaves undefined, from the state before it, and whether it defines the
/// others it names. As notvm-x86's reference test has it.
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
        // Rosetta 2 gives these the other way round, so only ZF is compared.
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

/// One recorded case, block after block; what the interpreter alone does is stepped over. Returns
/// how many instructions were translated and how many were left.
fn replay(
    host: &mut Host,
    case: &Case,
    wanted: &Outcome,
    order: Order,
) -> Result<Option<(usize, usize, usize)>, String> {
    let mut data = vec![0; REGION];
    data[..WINDOW].copy_from_slice(&case.mem);
    let start = Start { gpr: case.gpr, flags: case.flags, fs: 0, gs: 0, data };
    let mut cpu = processor(&start);
    let mut data = start.data;
    let end = CODE + case.code.len() as u64;
    let (mut translated, mut left, mut words, mut undefined) = (0, 0, 0, 0);
    let mut note = |cpu: &Cpu| {
        let insn = decode(&case.code[(cpu.rip - CODE) as usize..], Mode::Long64).expect("an instruction");
        let (now_left, defined) = flags_left(&insn, cpu);
        undefined = undefined & !defined | now_left;
        insn
    };
    for _ in 0..1000 {
        if cpu.rip == end {
            break;
        }
        let ran = lockstep(host, &cpu, &data, &case.code, order, true);
        let mut mem = Flat { code: case.code.clone(), data: data.clone(), crossed: false };
        match ran {
            Ok(ran) => {
                let ran = ran?;
                // The counts that leave flags undefined come from the state on the way.
                for _ in 0..ran.done {
                    note(&cpu);
                    step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
                }
                assert_eq!(cpu, ran.cpu);
                data = ran.mem.data;
                translated += ran.done;
                words += ran.words;
            }
            Err(why) => {
                let insn = note(&cpu);
                step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
                // XCHG with memory is locked without the prefix.
                let locked = insn.lock || insn.op == Op::Xchg;
                if matches!(why, Skipped::Crosses16) || mem.crossed && (locked || order == Order::Acquire) {
                    return Ok(None);
                }
                if !INTERPRETED.contains(&insn.op.name()) {
                    return Err(format!("{:02x?}: {} was not translated", case.code, insn.op.name()));
                }
                data = mem.data;
                left += 1;
            }
        }
    }
    let compared = (STATUS | DF) & !undefined;
    let found =
        decode(&case.code, Mode::Long64).is_ok_and(|i| i.op == Op::Cmpxchg && i.opsize == 4) && wanted.flags & ZF != 0;
    for n in 0..16 {
        let part = if found && n == 0 { u64::from(u32::MAX) } else { u64::MAX };
        if cpu.gpr[n] & part != wanted.gpr[n] & part {
            return Err(format!("{:02x?}: r{n} {:x}, recorded {:x}", case.code, cpu.gpr[n], wanted.gpr[n]));
        }
    }
    if cpu.flags & compared != wanted.flags & compared || data[..WINDOW] != wanted.mem {
        return Err(format!("{:02x?}: flags or memory differ from the recorded", case.code));
    }
    Ok(Some((translated, left, words)))
}

fn recorded(host: &mut Host, order: Order) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/x86/recorded/integer.bin");
    let cases = file::read(&std::fs::read(path).unwrap());
    assert!(cases.len() >= 10_000);
    // For each kind: cases all translated, cases with something left to the interpreter.
    let mut table: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let (mut translated, mut left, mut words, mut unordered) = (0, 0, 0, 0);
    let mut wrong: BTreeMap<String, String> = BTreeMap::new();
    for (case, wanted) in &cases {
        let name = decode(&case.code, Mode::Long64).map_or("?", |i| i.op.name());
        match replay(host, case, wanted, order) {
            Ok(Some((done, rest, made))) => {
                let row = table.entry(name).or_default();
                if rest == 0 {
                    row.0 += 1;
                } else {
                    row.1 += 1;
                }
                translated += done;
                left += rest;
                words += made;
            }
            Ok(None) => unordered += 1,
            Err(why) => {
                wrong.entry(name.to_string()).or_insert(why);
            }
        }
    }
    println!("recorded cases, {order:?}: kind, all translated, with some left to the interpreter");
    for (name, (all, some)) in &table {
        println!("  {name:8} {all:6} {some:6}");
    }
    println!(
        "  {translated} instructions translated, {left} left, {:.2} words for each; {unordered} cases left out \
         for an access across 16 bytes that ordered instructions refuse",
        words as f64 / translated as f64
    );
    for (name, why) in &wrong {
        println!("{name}: {why}");
    }
    assert!(wrong.is_empty(), "{} kinds differ", wrong.len());
}

fn variable(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().map_or(default, |v| v.parse().expect("a number"))
}

fn random_blocks(host: &mut Host, order: Order) {
    let blocks = variable("NOTVM_XLATE_BLOCKS", if cfg!(debug_assertions) { 4_000 } else { 40_000 });
    let seed = variable("NOTVM_XLATE_SEED", 1);
    let (mut run, mut instructions, mut words, mut kept, mut sites, mut skipped) = (0u64, 0, 0, 0, 0, 0u64);
    // How many instructions of each kind ran.
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    for n in 0..blocks {
        let (code, start) = random::block(seed.wrapping_add(n), order);
        let cpu = processor(&start);
        let insns = decode_from(&code, 0);
        // The fault table is read and tried on one block in sixteen.
        match lockstep(host, &cpu, &start.data, &code, order, n % 16 == 0) {
            Err(Skipped::Crosses16) => skipped += 1,
            // Every kind that is generated is translated.
            Err(Skipped::NotTranslated) => panic!("seed {}: nothing translated of {insns:?}", seed.wrapping_add(n)),
            Ok(Ok(ran)) => {
                assert_eq!(ran.done, insns.len(), "seed {}: left {:?}", seed.wrapping_add(n), insns[ran.done]);
                run += 1;
                instructions += ran.done;
                words += ran.words;
                sites += ran.sites;
                for i in &insns {
                    let memory = i.operands.iter().any(|o| matches!(o, Operand::Mem { .. }));
                    let kind = format!(
                        "{}{}{}",
                        if i.lock { "lock " } else { "" },
                        i.op.name(),
                        if memory && i.op != Op::Lea { " mem" } else { "" }
                    );
                    *kinds.entry(kind).or_default() += 1;
                }
                let block = Block { start: CODE, mode: Mode::Long64, insns: &insns };
                kept += translate_with(&block, order, true).words.len();
                // With every flag kept it must still agree.
                if n % 64 == 1 {
                    let all = translate_with(&block, order, true);
                    host.data.copy_from_slice(&start.data);
                    let mut e = Entry::default();
                    e.context.gpr = cpu.gpr;
                    e.context.flags = cpu.flags;
                    e.context.fs_base = start.fs;
                    e.context.gs_base = start.gs;
                    host.run(&all.words, &mut e);
                    assert!(
                        e.context.gpr == ran.cpu.gpr && e.context.flags == ran.cpu.flags && host.data == ran.mem.data,
                        "seed {} with flags kept",
                        seed.wrapping_add(n)
                    );
                }
            }
            Ok(Err(why)) => panic!("seed {}: {why}", seed.wrapping_add(n)),
        }
    }
    println!(
        "random blocks, {order:?}, seeds from {seed}: {run} blocks, {instructions} instructions, no difference; \
         {skipped} left out for an access across 16 bytes; {sites} fault sites tried; arm64 words for each x86 instruction: {:.2} with lazy flags, \
         {:.2} with all kept",
        words as f64 / instructions as f64,
        kept as f64 / instructions as f64
    );
    let kinds: Vec<String> = kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
    println!("  {}", kinds.join(", "));
}

/// CALL, JMP and RET to a target that is not canonical: the code leaves before them, with all as the
/// interpreter has it where it raises #GP(0).
fn refused_targets(host: &mut Host, order: Order) {
    const FAR: u64 = 0x8000_0000_0000;
    let ways: [&[u8]; 6] = [
        &[0xff, 0xd0],       // call rax
        &[0xff, 0xe0],       // jmp rax
        &[0xc3],             // ret
        &[0xc2, 0x10, 0x00], // ret 16
        &[0xff, 0x13],       // call [rbx]
        &[0xff, 0x23],       // jmp [rbx]
    ];
    for way in ways {
        // add rcx, rdx first, so that flags and a register are there to be kept.
        let code = [&[0x48, 0x01, 0xd1][..], way].concat();
        let mut data = vec![0; REGION];
        data[..8].copy_from_slice(&FAR.to_le_bytes());
        data[0x800..0x808].copy_from_slice(&FAR.to_le_bytes());
        let mut gpr = [0; 16];
        (gpr[0], gpr[1], gpr[2], gpr[3], gpr[4]) = (FAR, u64::MAX, 1, DATA, DATA + 0x800);
        let cpu = processor(&Start { gpr, flags: 0, fs: 0, gs: 0, data: data.clone() });
        let insns = decode_from(&code, 0);
        let translated = translate(&Block { start: CODE, mode: Mode::Long64, insns: &insns }, order);
        assert_eq!(translated.done, 2, "{way:02x?}");
        let mut reference = cpu.clone();
        let mut mem = Flat { code: code.clone(), data: data.clone(), crossed: false };
        step(&mut reference, &mut mem, &mut NoPorts).expect("the add");
        let stop = step(&mut reference, &mut mem, &mut NoPorts);
        assert!(format!("{stop:?}").contains("Gp(0)"), "{way:02x?}: {stop:?}");
        host.data.copy_from_slice(&data);
        let mut e = Entry::default();
        e.context.gpr = cpu.gpr;
        e.context.flags = cpu.flags;
        host.run(&translated.words, &mut e);
        assert_eq!(e.context.refused, 2, "{way:02x?}");
        assert_eq!(e.context.rip, CODE + 3, "{way:02x?}");
        assert_eq!((e.context.gpr, e.context.flags), (reference.gpr, reference.flags), "{way:02x?}");
        assert_eq!(host.data, &mem.data[..], "{way:02x?}");
    }
}

#[test]
fn lockstep_with_the_interpreter() {
    // One test, since the data must be at one fixed address.
    let mut host = Host::new();
    for order in [Order::Tso, Order::Acquire] {
        refused_targets(&mut host, order);
        recorded(&mut host, order);
        random_blocks(&mut host, order);
    }
}
