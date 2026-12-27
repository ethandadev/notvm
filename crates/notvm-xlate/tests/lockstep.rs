//! Translated code against the interpreter: over the cases recorded for it, and over random
//! blocks. Every register, XMM ones too, all of memory and all six flags must agree after each block, also the
//! flags the manuals leave undefined. Each word that may fault is checked too: the code is cut
//! there, and the registers, memory and the flags rebuilt from the fault table must be those of
//! before its instruction. An instruction that translated code refuses (#DE, a misaligned operand,
//! a 128-bit dividend) must leave all as before it.
//!
//! `NOTVM_XLATE_BLOCKS` and `NOTVM_XLATE_SEED` set the random run.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::collections::BTreeMap;

use notvm_x86::flags::{AF, CF, DF, OF, PF, SF, STATUS, ZF};
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Op, Operand, Ports, Stop};
use notvm_xlate::{translate, translate_with, Block, Code, Left, Order};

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
#[path = "lockstep/sse.rs"]
mod sse;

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
    xmm: [u128; 16],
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
    cpu.xmm = start.xmm;
    // OSFXSR: the guest may use SSE.
    cpu.cr4 |= 1 << 9;
    cpu
}

/// What the run of a block found.
struct Ran {
    cpu: Cpu,
    mem: Flat,
    /// Words made, instructions translated, those the code did, and sites checked.
    words: usize,
    translated: usize,
    done: usize,
    /// The code left before the instruction after those, for the interpreter.
    refused: bool,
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
fn interpreted(insn: &Insn) -> bool {
    match insn.op {
        Op::Movs | Op::Cmps | Op::Stos | Op::Lods | Op::Scas => insn.rep.is_some(),
        Op::Enter => insn.opsize != 8 || !matches!(insn.operands[1], Operand::Imm(n) if n % 32 == 0),
        op => op == Op::Popf,
    }
}

/// A 64-bit division whose dividend does not fit in 64 bits: translated code refuses it, though the
/// interpreter may manage.
fn wide_divide(insn: &Insn, cpu: &Cpu) -> bool {
    let (low, high) = (cpu.gpr[0], cpu.gpr[2]);
    insn.opsize == 8
        && match insn.op {
            Op::Div => high != 0,
            Op::Idiv => high != ((low as i64) >> 63) as u64,
            _ => false,
        }
}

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
    let mut done = translated.done;
    for (i, insn) in insns[..translated.done].iter().enumerate() {
        if check_sites {
            before.push((reference.gpr, reference.flags, mem.data.clone(), reference.xmm));
        }
        mem.crossed = false;
        if wide_divide(insn, &reference) {
            // The divisor is read all the same.
            let mut memory = Flat { code: code.to_vec(), data: mem.data.clone(), crossed: false };
            let _ = step(&mut reference.clone(), &mut memory, &mut NoPorts);
            locked_crossing |= memory.crossed && order == Order::Acquire;
            done = i;
            break;
        }
        match step(&mut reference, &mut mem, &mut NoPorts) {
            Ok(()) => {}
            // #DE and a misaligned operand: the code is to refuse there.
            Err(Stop::Fault(Fault::De | Fault::Gp(0))) => {
                // A divisor is read before it is found to be wrong.
                locked_crossing |= mem.crossed && order == Order::Acquire;
                done = i;
                break;
            }
            Err(stop) => return Ok(Err(format!("the interpreter stopped: {stop:?} at {:x}", reference.rip))),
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
        e.context.xmm = cpu.xmm;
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
    if context.rflags() != reference.flags {
        wrong += &format!(" flags {:x} not {:x}", context.rflags(), reference.flags);
    }
    let refused = done != translated.done;
    let expected = if refused { done as u64 + 1 } else { 0 };
    if context.refused != expected {
        wrong += &format!(" refused {} not {expected}", context.refused);
    }
    for n in 0..16 {
        if context.xmm[n] != reference.xmm[n] {
            wrong += &format!(" xmm{n} {:x} not {:x}", context.xmm[n], reference.xmm[n]);
        }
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
            // Past a refusal nothing runs; only a divisor is read before one.
            let at = site.insn as usize;
            if at > done || at == done && refused && !matches!(insns[at].op, Op::Div | Op::Idiv) {
                continue;
            }
            let (gpr, flags, memory, xmm) = &before[at];
            let mut e = entry(host);
            host.run_to(&translated.words, site, &mut e);
            let rebuilt = site.flags.rebuild(&Left {
                flags: e.context.flags,
                status: e.context.status,
                nzcv: e.nzcv,
                first: e.context.first,
                second: e.context.second,
                gpr: &e.context.gpr,
            });
            let rip = cpu.rip + insns[..site.insn as usize].iter().map(|i| u64::from(i.len)).sum::<u64>();
            if e.context.gpr != *gpr
                || e.context.xmm != *xmm
                || rebuilt != *flags
                || site.rip != rip
                || host.data != &memory[..]
            {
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
    let words = translated.words.len();
    Ok(Ok(Ran { cpu: reference, mem, words, translated: translated.done, done, refused, sites }))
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
    let start = Start { gpr: case.gpr, flags: case.flags, fs: 0, gs: 0, data, xmm: [0; 16] };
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
                if ran.refused {
                    note(&cpu);
                    let mut mem = Flat { code: case.code.clone(), data: data.clone(), crossed: false };
                    step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
                    data = mem.data;
                    left += 1;
                }
            }
            Err(why) => {
                let insn = note(&cpu);
                step(&mut cpu, &mut mem, &mut NoPorts).map_err(|e| format!("{e:?}"))?;
                // XCHG with memory is locked without the prefix.
                let locked = insn.lock || insn.op == Op::Xchg;
                if matches!(why, Skipped::Crosses16) || mem.crossed && (locked || order == Order::Acquire) {
                    return Ok(None);
                }
                if !interpreted(&insn) {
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
    let mut refusals: BTreeMap<&str, u64> = BTreeMap::new();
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
                let left = insns.get(ran.translated);
                assert_eq!(ran.translated, insns.len(), "seed {}: left {left:?}", seed.wrapping_add(n));
                run += 1;
                if ran.refused {
                    let insn = &insns[ran.done];
                    let why = if matches!(insn.op, Op::Div | Op::Idiv) { insn.op.name() } else { "misaligned" };
                    *refusals.entry(why).or_default() += 1;
                }
                instructions += ran.done;
                words += ran.words;
                sites += ran.sites;
                for i in &insns[..ran.done] {
                    let memory = i.operands.iter().any(|o| matches!(o, Operand::Mem { .. }));
                    let kind = format!(
                        "{}{}{}{}",
                        if i.lock { "lock " } else { "" },
                        i.vector.map_or(i.op.name().to_string(), |v| format!("{}{}", v.name().0, v.name().1)),
                        match i.op {
                            Op::Div
                            | Op::Idiv
                            | Op::Movs
                            | Op::Cmps
                            | Op::Stos
                            | Op::Lods
                            | Op::Scas
                            | Op::Cmpxchg8b => format!(" {}", 8 * u32::from(i.opsize)),
                            _ => String::new(),
                        },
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
                    e.context.xmm = start.xmm;
                    host.run(&all.words, &mut e);
                    assert!(
                        e.context.gpr == ran.cpu.gpr
                            && e.context.xmm == ran.cpu.xmm
                            && e.context.rflags() == ran.cpu.flags
                            && host.data == ran.mem.data,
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
    println!("  refused: {refusals:?}");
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
        let cpu = processor(&Start { gpr, flags: 0, fs: 0, gs: 0, data: data.clone(), xmm: [0; 16] });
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
        assert_eq!((e.context.gpr, e.context.rflags()), (reference.gpr, reference.flags), "{way:02x?}");
        assert_eq!(host.data, &mem.data[..], "{way:02x?}");
    }
}

/// DIV and IDIV that would raise #DE or have a 128-bit dividend, and operands off their 16 bytes:
/// the code leaves before them, with all as it was.
fn refused_instructions(host: &mut Host, order: Order) {
    const MIN: u64 = 1 << 63;
    // RAX, RCX, RDX, the instruction.
    let ways: [(u64, u64, u64, &[u8]); 15] = [
        (100, 0, 0, &[0xf6, 0xf1]),                             // div cl
        (0x200, 2, 0, &[0xf6, 0xf1]),                           // div cl, a quotient of 256
        (0xff80, 0xff, 0, &[0xf6, 0xf9]),                       // idiv cl: -128 by -1
        (1, 0, 0, &[0x66, 0xf7, 0xf1]),                         // div cx
        (0, 5, 5, &[0xf7, 0xf1]),                               // div ecx
        (0x8000_0000, 0xffff_ffff, 0xffff_ffff, &[0xf7, 0xf9]), // idiv ecx
        (7, 0, 0, &[0x48, 0xf7, 0xf1]),                         // div rcx
        (7, 0, 0, &[0x48, 0xf7, 0xf9]),                         // idiv rcx
        (MIN, u64::MAX, u64::MAX, &[0x48, 0xf7, 0xf9]),         // idiv rcx
        (7, 9, 1, &[0x48, 0xf7, 0xf1]),                         // div rcx, 128 bits
        (7, 9, u64::MAX, &[0x48, 0xf7, 0xf9]),                  // idiv rcx, 128 bits
        (0, 0, 0, &[0x48, 0xf7, 0x73, 0x10]),                   // div qword [rbx+16]
        (0, 0, 0, &[0x66, 0x0f, 0x6f, 0x43, 0x08]),             // movdqa xmm0, [rbx+8]
        (0, 0, 0, &[0x0f, 0x29, 0x4b, 0x04]),                   // movaps [rbx+4], xmm1
        (0, 0, 0, &[0x48, 0x0f, 0xc7, 0x4b, 0x08]),             // cmpxchg16b [rbx+8]
    ];
    for (rax, rcx, rdx, way) in ways {
        // add rsi, rbp first, so that flags and a register are there to be kept.
        let code = [&[0x48, 0x01, 0xee][..], way].concat();
        let mut gpr = [0; 16];
        (gpr[0], gpr[1], gpr[2], gpr[3], gpr[5], gpr[6]) = (rax, rcx, rdx, DATA, 1, u64::MAX);
        let start = Start { gpr, flags: 0, fs: 0, gs: 0, data: vec![0; REGION], xmm: [7; 16] };
        let ran = lockstep(host, &processor(&start), &start.data, &code, order, true);
        // With ordered stores, 16 bytes are not stored by translated code at all.
        if order == Order::Acquire && way == [0x0f, 0x29, 0x4b, 0x04] {
            assert_eq!(ran.expect("the add").expect("the add").translated, 1);
            continue;
        }
        let ran = ran.expect("translated").unwrap_or_else(|why| panic!("{why}"));
        assert!(ran.refused && ran.done == 1 && ran.translated == 2, "{way:02x?}");
    }
}

/// 32-bit addresses reach only below 4 GiB, where this process has nothing: LODS and XLAT get to the
/// data through a segment's base.
fn short_addresses(host: &mut Host, order: Order) {
    for code in [&[0x64u8, 0x67, 0xad][..], &[0x64, 0x67, 0x48, 0xad], &[0x65, 0x67, 0xac], &[0x64, 0x67, 0xd7]] {
        for flags in [0, DF] {
            let mut gpr = [0; 16];
            (gpr[0], gpr[3], gpr[6]) = (0x1122_3344_5566_7788, 0xdead_0000_0100, 0xbeef_0000_0040);
            let data = (0..REGION).map(|n| (n * 7) as u8).collect();
            let start = Start { gpr, flags, fs: DATA, gs: DATA + 8, data, xmm: [0; 16] };
            let ran = lockstep(host, &processor(&start), &start.data, code, order, true);
            let ran = ran.expect("translated").unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(ran.done, 1);
        }
    }
    // movdqu xmm0, fs:[esi], whose upper eight bytes lie past 4 GiB: only the address of the first is
    // cut to 32 bits.
    let mut gpr = [0; 16];
    gpr[6] = 0xffff_fff8;
    let data: Vec<u8> = (0..REGION).map(|n| (n * 7) as u8).collect();
    let fs = DATA + 0x100 - gpr[6];
    let start = Start { gpr, flags: 0, fs, gs: DATA, data, xmm: [0; 16] };
    let code = [0x64, 0x67, 0xf3, 0x0f, 0x6f, 0x06];
    let ran = lockstep(host, &processor(&start), &start.data, &code, order, true);
    let ran = ran.expect("translated").unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(ran.done, 1);
}

/// An instruction that writes what older flags are of, while the condition it takes itself is of a value that
/// was put away and that nobody asks about after it.
fn a_condition_and_older_flags(host: &mut Host, order: Order) {
    for way in [&[0x41u8, 0x0f, 0x91, 0xc1][..], &[0x45, 0x0f, 0x41, 0xcb]] {
        // test r9b, r15b; imul r10b; setno r9b or cmovno r9d, r11d; imul esi, r8d, 3
        let code = [&[0x45, 0x84, 0xf9, 0x41, 0xf6, 0xea][..], way, &[0x41, 0x6b, 0xf0, 3]].concat();
        for rax in [0xff, 0x7f] {
            let mut gpr = [0; 16];
            (gpr[0], gpr[8], gpr[9], gpr[10], gpr[11], gpr[15]) = (rax, 5, 0x6c, 0x4d, 0x1234, 0xff);
            let start = Start { gpr, flags: 0, fs: 0, gs: 0, data: vec![0; REGION], xmm: [0; 16] };
            let ran = lockstep(host, &processor(&start), &start.data, &code, order, true);
            let ran = ran.expect("translated").unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(ran.done, 4);
        }
    }
}

#[test]
fn lockstep_with_the_interpreter() {
    // One test, since the data must be at one fixed address.
    let mut host = Host::new();
    for order in [Order::Tso, Order::Acquire] {
        refused_targets(&mut host, order);
        refused_instructions(&mut host, order);
        short_addresses(&mut host, order);
        a_condition_and_older_flags(&mut host, order);
        recorded(&mut host, order);
        sse::recorded(&mut host, order);
        random_blocks(&mut host, order);
    }
}
