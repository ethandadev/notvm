//! Translated code that finds the guest's memory through rows, on the Mac itself: random blocks against
//! the interpreter, with rows missing, read-only or refused at random; at every way out before an
//! instruction, the registers, memory and the rebuilt flags must be those from before it.
//!
//! `NOTVM_XLATE_BLOCKS` and `NOTVM_XLATE_SEED` set the random run.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use notvm_x86::rows::Row;
use notvm_x86::{decode, step, Access, Cpu, Fault, Insn, Memory, Mode, Ports};
use notvm_xlate::{probe_vector, translate, translate_for, Block, Code, Options, Order, Through};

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
    cpu
}

/// The interpreter before an instruction, and whether that instruction reaches across a 16-byte line.
struct State {
    cpu: Cpu,
    data: Vec<u8>,
    crossed: bool,
}

/// The interpreter over the instructions: the state before each, and after the last.
fn interpret(code: &[u8], start: &Start, count: usize) -> Vec<State> {
    let mut cpu = processor(start);
    let mut mem = Flat { code: code.to_vec(), data: start.data.clone(), crossed: false };
    let mut all = Vec::with_capacity(count + 1);
    for _ in 0..count {
        let (before, data) = (cpu.clone(), mem.data.clone());
        mem.crossed = false;
        step(&mut cpu, &mut mem, &mut NoPorts).unwrap_or_else(|e| panic!("{e:?} at {:x} of {code:02x?}", cpu.rip));
        all.push(State { cpu: before, data, crossed: mem.crossed });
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
    let mut xmm = [0u128; 16];
    for v in &mut xmm {
        *v = u128::from(random.next()) << 64 | u128::from(random.next());
    }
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
        entry.context.xmm = xmm;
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
        if context.xmm != xmm {
            return Err("an XMM register changed".into());
        }
        let left = if options.linked { 1000 - code.done as i64 } else { 1000 };
        if context.left != left {
            return Err(format!("{} instructions left, not {left}", context.left));
        }
        if context.site == 0 {
            if entry.help.refused {
                return Err("went on after a refusal".into());
            }
            let after = &states[insns.len()];
            if context.gpr != after.cpu.gpr
                || context.flags != after.cpu.flags
                || context.rip != after.cpu.rip
                || context.refused != 0
                || !host.data_is(at, &after.data)
            {
                return Err(format!(
                    "at the end: registers {:x?} not {:x?}, flags {:x} not {:x}, rip {:x} not {:x}, memory {}",
                    context.gpr,
                    after.cpu.gpr,
                    context.flags,
                    after.cpu.flags,
                    context.rip,
                    after.cpu.rip,
                    if host.data_is(at, &after.data) { "right" } else { "wrong" },
                ));
            }
            break;
        }
        let word = (context.site - start) / 4;
        let site = code.faults.iter().find(|s| u64::from(s.word) == word).ok_or("no site there")?;
        let j = i + site.insn as usize;
        let was = &states[j];
        let flags = site.flags.rebuild(context.saved, context.nzcv, context.result, context.operands);
        if context.gpr != was.cpu.gpr
            || flags != was.cpu.flags
            || site.rip != was.cpu.rip
            || !host.data_is(at, &was.data)
        {
            return Err(format!(
                "left at instruction {j}: registers {:x?} not {:x?}, flags {flags:x} not {:x}, rip {:x} not {:x}, \
                 memory {}",
                context.gpr,
                was.cpu.gpr,
                was.cpu.flags,
                site.rip,
                was.cpu.rip,
                if host.data_is(at, &was.data) { "right" } else { "wrong" },
            ));
        }
        if entry.help.refused {
            counts.refused_by_helper += 1;
        } else if was.crossed {
            counts.over_16 += 1;
        } else {
            return Err(format!("left at instruction {j} for no reason"));
        }
        *counts.left.entry(insns[j].op.name()).or_default() += 1;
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
    let [mut address, mut rows] = [Words::default(), Words::default()];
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
        let states = interpret(&code, &start, insns.len());
        let block = Block { start: CODE, mode: Mode::Long64, insns: &insns };
        address.add(&translate(&block, order));
        let mut options = Options { through: Through::Rows, ..Options::new(order) };
        #[allow(clippy::single_element_loop)]
        for (is_linked, words) in [(false, &mut rows)] {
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
        "random blocks with rows, {order:?}, seeds from {seed}: {blocks} blocks, no difference; {} lookups asked the helper, which refused {}, {} of them for an access over two \
         pages; {} left for an access across 16 bytes without asking",
        counts.asked, counts.refused_by_helper, counts.over_pages, counts.over_16
    );
    println!(
        "  arm64 words for each x86 instruction: {:.2} through addresses, {:.2} with rows",
        address.each(),
        rows.each()
    );
    println!("  left before: {:?}", counts.left);
    // Every way of leaving was taken. What is ordered is aligned, so it never reaches a second page.
    assert!(counts.refused_by_helper > counts.over_pages && counts.over_16 > 0);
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

#[test]
fn rows_against_the_interpreter() {
    let mut host = Host::new();
    vectors(&mut host);
    for order in [Order::Tso, Order::Acquire] {
        random_blocks(&mut host, order);
    }
}
