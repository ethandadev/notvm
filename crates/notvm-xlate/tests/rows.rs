//! Translated code that finds the guest's memory through rows, on the Mac itself: random blocks against
//! the interpreter, with rows missing, read-only or refused at random; at every way out before an
//! instruction, the registers, XMM ones too, memory and the rebuilt flags must be those from before it.
//!
//! `NOTVM_XLATE_BLOCKS` and `NOTVM_XLATE_SEED` set the random run.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::sync::atomic::Ordering;

use notvm_x86::rows::Row;
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Op, Ports, Stop};
use notvm_xlate::arm64::asm::branch_word;
use notvm_xlate::{probe_vector, translate, translate_for, Block, Code, Jump, Options, Order, Through, JUMPS};

const CODE: u64 = 0x3_0000_0000;
/// Half way into a page, so that accesses around the middle of the data reach into a second page.
const DATA: u64 = 0x3_0001_0800;
const REGION: usize = 0x1000;

#[path = "rows/host.rs"]
mod host;
#[path = "lockstep/random.rs"]
mod random;

use host::{index, Host, PAGE, PAGES};

/// The state a run starts from.
struct Start {
    gpr: [u64; 16],
    flags: u64,
    fs: u64,
    gs: u64,
    data: Vec<u8>,
    xmm: [u128; 16],
}

/// The test's own choices: what the host and its helper do.
pub struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0xd134_2543_de82_ef95) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 8) % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// The interpreter's memory: the block's code, and the data.
struct Flat {
    code: Vec<u8>,
    data: Vec<u8>,
    /// An access that reached across a 16-byte line.
    crossed: bool,
    /// The first byte written, which finds a pair of writes that is one access for translated code.
    lowest: Option<u64>,
}

impl Flat {
    fn new(code: &[u8], data: &[u8]) -> Flat {
        Flat { code: code.to_vec(), data: data.to_vec(), crossed: false, lowest: None }
    }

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
        self.lowest = Some(self.lowest.map_or(at, |lowest| lowest.min(at)));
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

fn decode_all(code: &[u8]) -> Vec<Insn> {
    let (mut at, mut all) = (0, Vec::new());
    while at < code.len() {
        let insn = decode(&code[at..], Mode::Long64).expect("an instruction");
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

/// The interpreter before an instruction, and whether that instruction reaches across a 16-byte line.
struct State {
    cpu: Cpu,
    data: Vec<u8>,
    crossed: bool,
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

/// The interpreter over the instructions: the state before each, and after the last. Where one raises #DE or
/// #GP the state before it is the last one.
fn interpret(code: &[u8], start: &Start, count: usize, order: Order) -> Vec<State> {
    let mut cpu = processor(start);
    let mut mem = Flat::new(code, &start.data);
    let mut all = Vec::with_capacity(count + 1);
    for _ in 0..count {
        let (before, data) = (cpu.clone(), mem.data.clone());
        (mem.crossed, mem.lowest) = (false, None);
        let insn = decode(&code[(cpu.rip - CODE) as usize..], Mode::Long64).expect("an instruction");
        let stop = step(&mut cpu, &mut mem, &mut NoPorts);
        // The interpreter makes two accesses of CMPXCHG8B, and translated code one if it is locked or ordered.
        if insn.op == Op::Cmpxchg8b && insn.opsize == 4 && (insn.lock || order == Order::Acquire) {
            mem.crossed = mem.lowest.is_some_and(|at| at % 16 > 8);
        }
        all.push(State { cpu: before, data, crossed: mem.crossed });
        match stop {
            Ok(()) => {}
            Err(Stop::Fault(Fault::De | Fault::Gp(0))) => return all,
            Err(e) => panic!("{e:?} at {:x} of {code:02x?}", cpu.rip),
        }
    }
    all.push(State { cpu, data: mem.data, crossed: false });
    all
}

/// Words and instructions translated, to report how many the one makes for the other.
#[derive(Default)]
struct Words {
    words: usize,
    instructions: usize,
}

impl Words {
    fn add(&mut self, code: &Code) {
        self.words += code.words.len();
        self.instructions += code.done;
    }
    fn each(&self) -> f64 {
        self.words as f64 / self.instructions as f64
    }
}

#[derive(Default)]
struct Counts {
    blocks: u64,
    asked: u64,
    refused_by_helper: u64,
    /// Over two pages, of the helper's.
    over_pages: u64,
    /// Left without asking.
    over_16: u64,
    /// Left before a division or a misaligned operand, by the code's own choice.
    refused_by_code: u64,
    /// By kind of instruction.
    left: std::collections::BTreeMap<&'static str, u64>,
}

/// Rows as they may be found: none, for reading only, whole, or another page's.
fn some_rows(host: &mut Host, at: [u64; 2], random: &mut Random) {
    for (page, place) in PAGES.into_iter().zip(at) {
        let offset = place.wrapping_sub(page);
        // Another page with the same row, whose offset leads nowhere.
        let other = page + PAGE * notvm_x86::rows::ROWS as u64;
        host.rows[index(page)] = match random.below(5) {
            0 => Row::NONE,
            1 => Row { read: page, write: Row::NO, fetch: Row::NO, offset },
            2 | 3 => Row { read: page, write: page, fetch: Row::NO, offset },
            _ => Row { read: other, write: other, fetch: other, offset: 0 },
        };
    }
}

/// One block run with rows until it is at its end, the interpreter doing what the code leaves.
fn with_rows(
    host: &mut Host,
    insns: &[Insn],
    states: &[State],
    options: &Options,
    random: &mut Random,
    counts: &mut Counts,
    words: &mut Words,
) -> Result<(), String> {
    let at = host.scatter(random);
    host.put_data(at, &states[0].data);
    some_rows(host, at, random);
    // The interpreter raised a fault at the last state.
    let faults = states.len() <= insns.len();
    let mut i = 0;
    let mut first = true;
    while i < insns.len() {
        let before = &states[i];
        let block = Block { start: before.cpu.rip, mode: Mode::Long64, insns: &insns[i..] };
        let code = translate_for(&block, options);
        if code.done != insns.len() - i {
            return Err(format!("{} of {} translated", code.done, insns.len() - i));
        }
        if first {
            words.add(&code);
            first = false;
        }
        host.clear();
        let start = host.place(&code.words);
        let mut entry = host.entry(at, random.next());
        entry.context.gpr = before.cpu.gpr;
        entry.context.flags = before.cpu.flags;
        entry.context.fs_base = before.cpu.seg[4].base;
        entry.context.gs_base = before.cpu.seg[5].base;
        entry.context.xmm = before.cpu.xmm;
        entry.context.left = 1000;
        entry.help.code = start;
        entry.help.sites = code.faults.clone();
        entry.help.refuse_one_in = 6;
        host.run(start, &mut entry);
        counts.asked += u64::from(entry.help.asked);
        counts.over_pages += u64::from(entry.help.over_pages);
        if let Some(wrong) = &entry.help.wrong {
            return Err(wrong.clone());
        }
        let context = entry.context;
        let left = if options.linked { 1000 - code.done as i64 } else { 1000 };
        if context.left != left {
            return Err(format!("{} instructions left, not {left}", context.left));
        }
        if context.site == 0 && entry.help.refused {
            return Err("went on after a refusal".into());
        }
        if context.site == 0 && context.refused == 0 {
            if faults {
                return Err("went on where the interpreter faults".into());
            }
            let after = &states[insns.len()];
            if context.gpr != after.cpu.gpr
                || context.rflags() != after.cpu.flags
                || context.rip != after.cpu.rip
                || context.xmm != after.cpu.xmm
                || !host.data_is(at, &after.data)
            {
                return Err(format!(
                    "at the end: registers {:x?} not {:x?}, flags {:x} not {:x}, rip {:x} not {:x}, XMM \
                     {}, memory {}",
                    context.gpr,
                    after.cpu.gpr,
                    context.rflags(),
                    after.cpu.flags,
                    context.rip,
                    after.cpu.rip,
                    if context.xmm == after.cpu.xmm { "right" } else { "wrong" },
                    if host.data_is(at, &after.data) { "right" } else { "wrong" },
                ));
            }
            // An exit that leads nowhere yet: its word is a branch.
            if context.link != 0 && (!options.linked || host.word(context.link) >> 26 != 0b00_0101) {
                return Err("a link that is no branch".into());
            }
            break;
        }
        let (j, flags, rip) = if context.site != 0 {
            let word = (context.site - start) / 4;
            let site = code.faults.iter().find(|s| u64::from(s.word) == word).ok_or("no site there")?;
            let flags = site.flags.rebuild(&context.left_with());
            (i + site.insn as usize, flags, site.rip)
        } else {
            (i + context.refused as usize - 1, context.rflags(), context.rip)
        };
        let was = states.get(j).ok_or("went on where the interpreter faults")?;
        let faults_here = faults && j + 1 == states.len();
        if context.gpr != was.cpu.gpr
            || flags != was.cpu.flags
            || rip != was.cpu.rip
            || context.xmm != was.cpu.xmm
            || !host.data_is(at, &was.data)
        {
            return Err(format!(
                "left at instruction {j}: registers {:x?} not {:x?}, flags {flags:x} not {:x}, rip {rip:x} not {:x}, \
                 XMM {}, memory {}",
                context.gpr,
                was.cpu.gpr,
                was.cpu.flags,
                was.cpu.rip,
                if context.xmm == was.cpu.xmm { "right" } else { "wrong" },
                if host.data_is(at, &was.data) { "right" } else { "wrong" },
            ));
        }
        if context.site == 0 {
            if !faults_here && !wide_divide(&insns[j], &was.cpu) {
                return Err(format!("refused instruction {j} for no reason"));
            }
            counts.refused_by_code += 1;
        } else if entry.help.refused {
            counts.refused_by_helper += 1;
        } else if was.crossed {
            counts.over_16 += 1;
        } else {
            return Err(format!("left at instruction {j} for no reason"));
        }
        *counts.left.entry(insns[j].op.name()).or_default() += 1;
        if faults_here {
            break;
        }
        // The interpreter does that one.
        host.put_data(at, &states[j + 1].data);
        i = j + 1;
        if i == insns.len() && !host.data_is(at, &states[i].data) {
            return Err("the data was not put".into());
        }
    }
    counts.blocks += 1;
    Ok(())
}

fn variable(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().map_or(default, |v| v.parse().expect("a number"))
}

fn random_blocks(host: &mut Host, order: Order) {
    let blocks = variable("NOTVM_XLATE_BLOCKS", if cfg!(debug_assertions) { 4_000 } else { 40_000 });
    let seed = variable("NOTVM_XLATE_SEED", 1);
    let mut counts = Counts::default();
    let [mut address, mut rows, mut linked] = [Words::default(), Words::default(), Words::default()];
    for n in 0..blocks {
        let seed = seed.wrapping_add(n);
        let (code, mut start) = random::block(seed, order);
        let mut choices = Random::new(seed);
        // Now and then the middle is skewed, so that what was aligned there reaches across 16 bytes.
        if choices.one_in(3) {
            let by = choices.below(16);
            start.gpr[5] += by;
            start.gpr[14] += by;
        }
        let insns = decode_all(&code);
        let states = interpret(&code, &start, insns.len(), order);
        let block = Block { start: CODE, mode: Mode::Long64, insns: &insns };
        address.add(&translate(&block, order));
        let mut options = Options { through: Through::Rows, ..Options::new(order) };
        for (is_linked, words) in [(false, &mut rows), (true, &mut linked)] {
            options.linked = is_linked;
            if let Err(why) = with_rows(host, &insns, &states, &options, &mut choices, &mut counts, words) {
                let names: Vec<String> = insns.iter().map(|i| format!("{} {:?}", i.op.name(), i.operands)).collect();
                panic!(
                    "seed {seed}, {order:?}, linked {is_linked}: {why}\n{:02x?}\nregisters {:x?} flags {:x}\n{}",
                    code,
                    start.gpr,
                    start.flags,
                    names.join("\n")
                );
            }
        }
    }
    println!(
        "random blocks with rows, {order:?}, seeds from {seed}: {blocks} blocks, unlinked and linked, no difference; {} lookups asked the helper, which refused {}, {} of them for an access over two \
         pages; {} left for an access across 16 bytes without asking, {} for a division or a misaligned operand",
        counts.asked, counts.refused_by_helper, counts.over_pages, counts.over_16, counts.refused_by_code
    );
    println!(
        "  arm64 words for each x86 instruction: {:.2} through addresses, {:.2} with rows, {:.2} with rows and \
         linked",
        address.each(),
        rows.each(),
        linked.each()
    );
    println!("  left before: {:?}", counts.left);
    // Every way of leaving was taken. What is ordered is aligned, so it never reaches a second page.
    assert!(counts.refused_by_helper > counts.over_pages && counts.over_16 > 0 && counts.refused_by_code > 0);
    assert!(order == Order::Acquire || counts.over_pages > 0);
}

/// One vector load and store with rows: 4, 8 and 16 bytes, found, filled, refused and over two pages.
fn vectors(host: &mut Host) {
    let (code_at, sixteen) = (PAGES[1], 16);
    let mut random = Random::new(7);
    for bytes in [4u8, 8, sixteen] {
        let (words, sites) = probe_vector(bytes, Order::Tso, Through::Rows).expect("a form");
        assert_eq!(sites.len(), 2);
        host.clear();
        let start = host.place(&words);
        let (from, to) = (DATA + 0x140, code_at + 0x200);
        let over = PAGES[1] - u64::from(bytes) / 2;
        for (from, to, refuse) in [(from, to, 0), (from, to, 1), (over, to, 0), (from, over, 0)] {
            let at = host.scatter(&mut random);
            let data: Vec<u8> = (0..REGION).map(|_| random.next() as u8).collect();
            host.put_data(at, &data);
            host.rows.fill(Row::NONE);
            let mut entry = host.entry(at, random.next());
            entry.context.gpr[1] = from;
            entry.context.gpr[2] = to;
            entry.context.flags = 0x202;
            for (n, v) in entry.context.xmm.iter_mut().enumerate() {
                *v = n as u128 * 0x0101_0101_0101_0101_0101_0101_0101_0101;
            }
            let xmm = entry.context.xmm;
            entry.help.code = start;
            entry.help.sites = sites.clone();
            entry.help.refuse_one_in = refuse;
            host.run(start, &mut entry);
            assert_eq!(entry.help.wrong, None);
            assert_eq!(entry.context.xmm[1..], xmm[1..]);
            let n = usize::from(bytes);
            let value = |at: u64| data[(at - DATA) as usize..][..n].to_vec();
            let mut wanted = data.clone();
            if refuse == 0 && from != over && to != over {
                assert_eq!(entry.context.site, 0, "{bytes} bytes");
                wanted[(to - DATA) as usize..][..n].copy_from_slice(&value(from));
                let mut full = [0; 16];
                full[..n].copy_from_slice(&value(from));
                assert_eq!(entry.context.xmm[0], u128::from_le_bytes(full), "{bytes} bytes");
            } else {
                let word = (entry.context.site - start) / 4;
                // The load's site, or the store's where only that was refused.
                assert_eq!(word, u64::from(sites[usize::from(to == over)].word), "{bytes} bytes");
            }
            assert!(host.data_is(at, &wanted), "{bytes} bytes");
        }
    }
}

/// Blocks of one page that lead to each other, placed, with their links, and run as an engine would.
struct Program {
    code: Vec<u8>,
    insns: Vec<(u64, Vec<Insn>)>,
    /// For each block: where its code is, and it.
    placed: Vec<(u64, Code)>,
}

/// Where the program's blocks are, from [`CODE`].
const A: u64 = 0;
const B: u64 = 0x40;
const C: u64 = 0x80;
const D: u64 = 0xc0;
const F: u64 = 0x100;
/// In the next page: the end.
const E: u64 = 0x1000;

const OPTIONS: Options =
    Options { order: Order::Tso, through: Through::Rows, linked: true, sse: true, keep_flags: false };

impl Program {
    /// A loop of three blocks, A, B and C, taken RCX times, with a CALL, a store and a load in it; then D,
    /// which jumps through R8 to F, which jumps to E, in another page. C goes back out of its middle.
    fn new(host: &mut Host) -> Program {
        let mut code = vec![0x90; E as usize + 1];
        let mut put = |at: u64, bytes: &[u8]| code[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
        let to = |from_end: u64, target: u64| (target.wrapping_sub(from_end) as u32).to_le_bytes();
        // A: add rax, 1; jmp B
        put(A, &[0x48, 0x83, 0xc0, 0x01, 0xe9]);
        put(A + 5, &to(A + 9, B));
        // B: add rbx, rax; mov [rsi], rbx; call C
        put(B, &[0x48, 0x01, 0xc3, 0x48, 0x89, 0x1e, 0xe8]);
        put(B + 7, &to(B + 11, C));
        // C: pop rdx; dec rcx; jnz A; and on to D
        put(C, &[0x5a, 0x48, 0xff, 0xc9, 0x0f, 0x85]);
        put(C + 6, &to(C + 10, A));
        put(C + 10, &[0xe9]);
        put(C + 11, &to(C + 15, D));
        // D: add rdx, rbx; jmp r8
        put(D, &[0x48, 0x01, 0xda, 0x41, 0xff, 0xe0]);
        // F: add rdi, [rsi]; jmp E
        put(F, &[0x48, 0x03, 0x3e, 0xe9]);
        put(F + 4, &to(F + 8, E));
        let blocks: [(u64, usize); 5] = [(A, 2), (B, 3), (C, 4), (D, 2), (F, 2)];
        host.clear();
        let (mut insns, mut placed) = (Vec::new(), Vec::new());
        for (at, count) in blocks {
            let mut all = Vec::new();
            let mut next = at as usize;
            for _ in 0..count {
                let insn = decode(&code[next..], Mode::Long64).expect("an instruction");
                next += usize::from(insn.len);
                all.push(insn);
            }
            let block = Block { start: CODE + at, mode: Mode::Long64, insns: &all };
            let translated = translate_for(&block, &OPTIONS);
            assert_eq!(translated.done, count, "block at {at:#x}");
            placed.push((host.place(&translated.words), translated));
            insns.push((CODE + at, all));
        }
        Program { code, insns, placed }
    }

    fn block(&self, rip: u64) -> Option<usize> {
        self.insns.iter().position(|&(at, _)| at == rip)
    }

    /// Every link to a block of the program made a branch to it, or (`undo`) put back as it was.
    fn link(&self, host: &mut Host, undo: bool) {
        for (start, code) in &self.placed {
            for link in &code.links {
                let Some(to) = self.block(link.to) else { continue };
                let at = start + 4 * u64::from(link.word);
                let word = if undo {
                    code.words[link.word as usize]
                } else {
                    branch_word(false, self.placed[to].0.wrapping_sub(at) as i64).expect("in reach")
                };
                host.patch(at, word);
            }
        }
    }

    fn start(&self) -> Start {
        let mut gpr = [0; 16];
        // RCX turns, RSP, RSI in the data, and F in R8.
        (gpr[1], gpr[4], gpr[6], gpr[8]) = (3, DATA + 0x400, DATA + 0x100, CODE + F);
        Start { gpr, flags: 0, fs: 0, gs: 0, data: vec![0; REGION], xmm: [0; 16] }
    }

    /// The interpreter from the start over whole blocks, while the budget `left` allows and as far as `end`.
    /// Returns the state there and what is left.
    fn interpreted(&self, left: i64, end: u64) -> (Cpu, Vec<u8>, i64) {
        let start = self.start();
        let mut cpu = processor(&start);
        let mut mem = Flat::new(&self.code, &start.data);
        let mut left = left;
        while cpu.rip != end {
            let insns = &self.insns[self.block(cpu.rip).expect("a block")].1;
            if left < insns.len() as i64 {
                break;
            }
            for insn in insns {
                let next = cpu.rip + u64::from(insn.len);
                step(&mut cpu, &mut mem, &mut NoPorts).expect("no fault");
                left -= 1;
                // What comes after a jump out of the middle was not run.
                if cpu.rip != next {
                    break;
                }
            }
        }
        (cpu, mem.data, left)
    }

    /// Enter block A from the start, with its data in place and every row there.
    fn entry(&self, host: &mut Host, at: [u64; 2], left: i64) -> Box<host::Entry> {
        let start = self.start();
        host.put_data(at, &start.data);
        for (page, place) in PAGES.into_iter().zip(at) {
            host.rows[index(page)] = Row { read: page, write: page, fetch: Row::NO, offset: place.wrapping_sub(page) };
        }
        let mut entry = host.entry(at, 1);
        entry.context.gpr = start.gpr;
        entry.context.flags = processor(&start).flags;
        entry.context.left = left;
        entry
    }

    /// Run from A and check that it left where the interpreter says, at `end` or for the budget.
    fn expect(&self, host: &mut Host, entry: &mut host::Entry, left: i64, end: u64, why: &str) {
        let at = entry.help.at;
        host.run(self.placed[0].0, entry);
        let (cpu, data, rest) = self.interpreted(left, end);
        let context = &entry.context;
        assert_eq!(context.site, 0, "{why}");
        assert_eq!(context.rip, cpu.rip, "{why}");
        assert_eq!(context.left, rest, "{why}");
        assert_eq!((context.gpr, context.rflags()), (cpu.gpr, cpu.flags), "{why}");
        assert_eq!(context.refused, 0, "{why}");
        assert!(host.data_is(at, &data), "{why}");
    }
}

/// A chain of linked blocks with a loop: every budget, a signal, links made and undone, and the table.
fn links(host: &mut Host) {
    let program = Program::new(host);
    let mut random = Random::new(3);
    let at = host.scatter(&mut random);
    host.jumps.fill(Jump::default());
    let f = program.block(CODE + F).expect("F");

    // No link made: each exit leaves and names its word.
    let word = |block: usize, link: usize| {
        let (start, code) = &program.placed[block];
        start + 4 * u64::from(code.links[link].word)
    };
    assert_eq!(program.placed[0].1.links.len(), 1);
    assert_eq!(program.placed[0].1.links[0].to, CODE + B);
    assert_eq!(program.placed[2].1.links.len(), 2);
    let mut entry = program.entry(host, at, 1000);
    host.run(program.placed[0].0, &mut entry);
    assert_eq!((entry.context.rip, entry.context.left, entry.context.link), (CODE + B, 998, word(0, 0)));

    // Linked, it runs to F, which the table does not have, and on from there when it does.
    program.link(host, false);
    let total = 1000 - program.interpreted(1000, CODE + F).2;
    assert!(total > 3 * 8);
    let mut entry = program.entry(host, at, 1000);
    program.expect(host, &mut entry, 1000, CODE + F, "linked");
    assert_eq!(entry.context.link, 0);
    assert_eq!(entry.help.asked, 0);

    // Every budget.
    for left in 0..=total + 2 {
        let mut entry = program.entry(host, at, left);
        program.expect(host, &mut entry, left, CODE + F, &format!("{left} left"));
    }

    // A signal that is waited for stops it before anything; one that is not, does not.
    host.signals.store(2, Ordering::Relaxed);
    let mut entry = program.entry(host, at, 1000);
    host.run(program.placed[0].0, &mut entry);
    assert_eq!((entry.context.rip, entry.context.left), (CODE + A, 1000));
    let mut entry = program.entry(host, at, 1000);
    entry.context.mask = 1;
    program.expect(host, &mut entry, 1000, CODE + F, "a signal that is masked");
    host.signals.store(0, Ordering::Relaxed);
    // One that arrives during B, at its store, stops at C.
    let mut entry = program.entry(host, at, 1000);
    host.rows.fill(Row::NONE);
    entry.help.sites = program.placed[1].1.faults.clone();
    entry.help.code = program.placed[1].0;
    entry.help.raise = 1;
    host.run(program.placed[0].0, &mut entry);
    assert_eq!(entry.help.wrong, None);
    assert_eq!((entry.context.rip, entry.context.left, entry.context.site), (CODE + C, 1000 - 5, 0));
    host.signals.store(0, Ordering::Relaxed);

    // Undone, the first word leads out again, and names itself.
    program.link(host, true);
    let mut entry = program.entry(host, at, 1000);
    host.run(program.placed[0].0, &mut entry);
    assert_eq!((entry.context.rip, entry.context.left, entry.context.link), (CODE + B, 998, word(0, 0)));
    program.link(host, false);

    // The table: only the right address, with a row that lets its page be fetched at the same offset.
    let (rip, code) = (CODE + F, program.placed[f].0);
    let offset = 0x1234_5000;
    let right = Jump { rip, offset, code, unused: 0 };
    let fetch = Row { read: Row::NO, write: Row::NO, fetch: CODE, offset };
    let cases = [
        ("there", right, fetch, true),
        ("no block", Jump { code: 0, ..right }, fetch, false),
        ("another address", Jump { rip: rip + 0x1000, ..right }, fetch, false),
        ("no fetching", right, Row { fetch: Row::NO, ..fetch }, false),
        ("another page", right, Row { offset: offset + 0x1000, ..fetch }, false),
    ];
    for (why, jump, row, goes) in cases {
        host.jumps[rip as usize % JUMPS] = jump;
        let mut entry = program.entry(host, at, 1000);
        host.rows[index(CODE)] = row;
        // F's exit is to another page, so it looks for E in the table, which is not there.
        let end = if goes { CODE + E } else { CODE + F };
        program.expect(host, &mut entry, 1000, end, why);
        assert_eq!(entry.context.link, 0, "{why}");
    }
    host.jumps.fill(Jump::default());
}

/// Which exits are links, and a target that is refused in a linked block.
fn exits(host: &mut Host) {
    let links = |bytes: &[u8]| {
        let insns = decode_all(bytes);
        let block = Block { start: CODE + 0x200, mode: Mode::Long64, insns: &insns };
        translate_for(&block, &OPTIONS).links.iter().map(|l| l.to - block.start).collect::<Vec<_>>()
    };
    // jz +16: on, and there.
    assert_eq!(links(&[0x74, 0x10]), [2, 18]);
    // inc eax, then a CPUID, which the block ends before: it falls through to it.
    assert_eq!(links(&[0xff, 0xc0, 0x0f, 0xa2]), [2]);
    // jmp to another page, jmp rax and ret go through the table.
    assert_eq!(links(&[0xe9, 0, 0x10, 0, 0]), []);
    assert_eq!(links(&[0xff, 0xe0]), []);
    assert_eq!(links(&[0xc3]), []);

    // inc ecx; jmp rax, to a target that is not canonical.
    let insns = decode_all(&[0xff, 0xc1, 0xff, 0xe0]);
    let code = translate_for(&Block { start: CODE, mode: Mode::Long64, insns: &insns }, &OPTIONS);
    host.clear();
    let start = host.place(&code.words);
    let at = host.scatter(&mut Random::new(5));
    let mut entry = host.entry(at, 1);
    entry.context.gpr[0] = 1 << 47;
    entry.context.flags = 0x202;
    entry.context.left = 10;
    host.run(start, &mut entry);
    let context = entry.context;
    assert_eq!((context.refused, context.rip, context.left, context.gpr[1]), (2, CODE + 2, 8, 1));
}

#[test]
fn rows_against_the_interpreter() {
    let mut host = Host::new();
    vectors(&mut host);
    links(&mut host);
    exits(&mut host);
    for order in [Order::Tso, Order::Acquire] {
        random_blocks(&mut host, order);
    }
}
