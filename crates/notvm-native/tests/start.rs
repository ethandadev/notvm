//! Two engines over the same start, compared as they go: the whole Linux start, the login, the commands of
//! `notvm-pc`'s login test and power off. After each slice of guest time all of the processor, the time,
//! how much of it was slept, why the machine stopped and the console; all of RAM at a wider spacing and at
//! the end. On a difference the two are started again, as often as it takes to name the first instruction
//! after which they differ, or, for an engine that differs only when it is given several at once, the
//! shortest run of them that shows it.
//!
//! ```text
//! scripts/fetch-x86-linux.sh ~/notvm-lab/x86-linux
//! cargo test --release -p notvm-native --test start -- --ignored --nocapture two_engines
//! NOTVM_X86_ENGINES=blocks,native cargo test --release -p notvm-native --test start -- --ignored --nocapture two_engines
//! cargo test --release -p notvm-native --test start -- --ignored --nocapture how_long
//! ```
//!
//! The last runs each engine alone and says how long it takes to the login.
//!
//! The first engine of `NOTVM_X86_ENGINES` is the reference (`stepper,blocks`); each is `stepper`,
//! `blocks` or `native`. As in `notvm-pc/tests/linux.rs`: `NOTVM_X86_LINUX` (the directory),
//! `NOTVM_X86_SECONDS` (how long one start of the two may take, 3600), `NOTVM_X86_RAM` (MiB, 256) and
//! `NOTVM_X86_CMDLINE`. And `NOTVM_X86_SLICE` (guest nanoseconds, 1000000), `NOTVM_X86_RAM_EVERY` (guest
//! nanoseconds between comparisons of RAM, 100000000) and `NOTVM_X86_FROM` (the guest time to start
//! comparing from, 0).
//!
//! `NOTVM_X86_DISK` gives the machines an NVMe drive: a raw disk image, of which each gets a copy, for a kernel
//! and an initramfs that have a driver and a `NOTVM_X86_CMDLINE` that names the root. The copies of two engines
//! are compared at the end. With `NOTVM_X86_NETWORK` set they have a network card too, on a network where nobody
//! answers, as an answer would come at another time in each.
//!
//! What is not compared: the chips, but for what they show the processor and the console, and the TLB. A
//! difference that is gone again by the next comparison is not seen.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notvm_native::{Counts, Native};
use notvm_pc::linux::load_with_seed;
use notvm_pc::{Machine, PcMemory, Stopped};
use notvm_x86::state::CS;
use notvm_x86::{decode, Blocks, Cpu, Engine, Exit, Mmu, Mode, Ports, Signals, Stepper};

const MIB: usize = 1 << 20;

type Boxed = Box<dyn Engine<PcMemory> + Send>;

fn engine(name: &str) -> Boxed {
    match name {
        "stepper" => Box::new(Stepper),
        "blocks" => Box::new(Blocks::new()),
        "native" => Box::new(Native::new()),
        other => panic!("no engine {other}: stepper, blocks or native"),
    }
}

/// What is typed and waited for, in order. After the last of them the machines run until they stop.
#[derive(Clone, Copy)]
enum Step {
    /// Until the console shows this, after what the step before found.
    Wait(&'static str),
    Type(&'static str),
}

/// The login test of `notvm-pc`. The words are cut in two so that the echo of what is typed does not match.
const LOGIN: &[Step] = &[
    Step::Wait("login:"),
    Step::Type("root\n"),
    Step::Wait("# "),
    Step::Type("uname -m; echo su''m $(seq 1 1000 >/tmp/n; md5sum </tmp/n)\n"),
    Step::Wait("x86_64\r\n"),
    // `seq 1 1000 | md5sum`.
    Step::Wait("sum 53d025127ae99ab79e8502aae2d9bea6"),
    Step::Type("poweroff -f\n"),
    Step::Wait("Power down"),
];

/// Two machines made the same way but for their engines.
struct Pair {
    machines: [Machine; 2],
    consoles: [Vec<u8>; 2],
    stops: [Stopped; 2],
    typed: [usize; 2],
}

impl Pair {
    fn new(machines: [Machine; 2]) -> Pair {
        Pair { machines, consoles: Default::default(), stops: [Stopped::Time; 2], typed: [0; 2] }
    }

    /// The reference's time, which the other's is the same as while they agree.
    fn time(&self) -> u64 {
        self.machines[0].time()
    }

    fn run(&mut self, until: u64) {
        for n in 0..2 {
            self.stops[n] = self.machines[n].run(until);
            let new = self.machines[n].printed();
            self.consoles[n].extend(new);
        }
    }

    /// Whether anything differs; RAM is looked at only if `ram`.
    fn differ(&mut self, ram: bool) -> bool {
        let [a, b] = &mut self.machines;
        a.cpu != b.cpu
            || (a.time(), a.slept()) != (b.time(), b.slept())
            || self.stops[0] != self.stops[1]
            || self.typed[0] != self.typed[1]
            || self.consoles[0] != self.consoles[1]
            || ram && a.ram_mut() != b.ram_mut()
    }

    /// Each thing that differs, a line each.
    fn differences(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let [a, b] = &mut self.machines;
        processor(&a.cpu, &b.cpu, &mut out);
        value("time", &a.time(), &b.time(), &mut out);
        value("slept", &a.slept(), &b.slept(), &mut out);
        value("stop", &self.stops[0], &self.stops[1], &mut out);
        value("bytes typed", &self.typed[0], &self.typed[1], &mut out);
        let [x, y] = &self.consoles;
        if x != y {
            let at = x.iter().zip(y).take_while(|(x, y)| x == y).count();
            let rest = |c: &[u8]| String::from_utf8_lossy(&c[at..c.len().min(at + 80)]).into_owned();
            out.push(format!("console from byte {at}: {:?} against {:?}", rest(x), rest(y)));
        }
        let (x, y) = (a.ram_mut(), b.ram_mut());
        if x != y {
            let mut count = 0;
            for (at, (x, y)) in x.iter().zip(y.iter()).enumerate().filter(|(_, (x, y))| x != y) {
                if count < 32 {
                    out.push(format!("memory {at:#x}: {x:#04x} against {y:#04x}"));
                }
                count += 1;
            }
            out.push(format!("memory: {count} bytes differ"));
        }
        out
    }
}

fn value<T: PartialEq + Debug>(name: &str, a: &T, b: &T, out: &mut Vec<String>) {
    if a != b {
        out.push(format!("{name}: {a:x?} against {b:x?}"));
    }
}

/// The lines in which the two differ, for what is too large to print whole.
fn lines<T: PartialEq + Debug>(name: &str, a: &T, b: &T, out: &mut Vec<String>) {
    if a != b {
        let (a, b) = (format!("{a:#x?}"), format!("{b:#x?}"));
        for (n, (x, y)) in a.lines().zip(b.lines()).enumerate().filter(|(_, (x, y))| x != y) {
            out.push(format!("{name}, line {n}: {} against {}", x.trim(), y.trim()));
        }
    }
}

fn processor(a: &Cpu, b: &Cpu, out: &mut Vec<String>) {
    // Named one by one, so that a new field cannot be left out.
    let Cpu { gpr, rip, flags, seg, cr0, cr2, cr3, cr4, xmm, mxcsr, x87, efer, sys } = a;
    const GPR: [&str; 16] =
        ["RAX", "RCX", "RDX", "RBX", "RSP", "RBP", "RSI", "RDI", "R8", "R9", "R10", "R11", "R12", "R13", "R14", "R15"];
    for n in 0..16 {
        value(GPR[n], &gpr[n], &b.gpr[n], out);
        value(&format!("XMM{n}"), &xmm[n], &b.xmm[n], out);
    }
    value("RIP", rip, &b.rip, out);
    value("RFLAGS", flags, &b.flags, out);
    for (n, name) in ["ES", "CS", "SS", "DS", "FS", "GS"].into_iter().enumerate() {
        value(name, &seg[n], &b.seg[n], out);
    }
    value("CR0", cr0, &b.cr0, out);
    value("CR2", cr2, &b.cr2, out);
    value("CR3", cr3, &b.cr3, out);
    value("CR4", cr4, &b.cr4, out);
    value("MXCSR", mxcsr, &b.mxcsr, out);
    value("EFER", efer, &b.efer, out);
    lines("x87", x87, &b.x87, out);
    lines("system", sys, &b.sys, out);
}

struct Settings {
    slice: u64,
    ram_every: u64,
    from: u64,
    /// How long one start may take.
    limit: Duration,
}

/// Two points of guest time: at the first all was the same, at the second something differs.
#[derive(Clone, Copy, Debug)]
struct Window {
    from: u64,
    to: u64,
}

/// An instruction the reference ran.
#[derive(Debug)]
struct Instruction {
    /// The guest time it starts at: one for each instruction run before it, and the time slept.
    number: u64,
    rip: u64,
    bytes: Vec<u8>,
    decoded: String,
}

/// Where the two first differ.
#[derive(Debug)]
struct Finding {
    /// The instruction after which they differ; if `at_once`, the run of them that shows it, any of which
    /// may be the one.
    instructions: Vec<Instruction>,
    /// Whether one instruction at a time they agree, and the engine differs only when given these at once.
    at_once: bool,
    /// The time slept before the first of them.
    slept: u64,
    differences: Vec<String>,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let first = &self.instructions[0];
        if self.at_once {
            writeln!(
                f,
                "the first difference is in one of these {} instructions, run at once",
                self.instructions.len()
            )?;
            writeln!(f, "(one instruction at a time they agree; {} slept before them):", self.slept)?;
            for Instruction { number, rip, bytes, decoded } in &self.instructions {
                writeln!(f, "guest time {number}: RIP {rip:#x}, bytes {bytes:02x?}, {decoded}")?;
            }
        } else {
            writeln!(f, "the first difference is after the instruction at guest time {}", first.number)?;
            writeln!(f, "(instruction number {}, and {} slept before it)", first.number - self.slept, self.slept)?;
            writeln!(f, "RIP {:#x}, bytes {:02x?}", first.rip, first.bytes)?;
            writeln!(f, "{}", first.decoded)?;
        }
        self.differences.iter().try_for_each(|line| writeln!(f, "  {line}"))
    }
}

/// How two starts of the same machines are compared.
struct Compare<'a> {
    boot: &'a dyn Fn() -> Pair,
    script: &'a [Step],
    settings: Settings,
}

impl Compare<'_> {
    /// Start the two and follow the script. `slice` is given the pair and the time the slice ends at, and
    /// runs it; what it answers ends the run. `None` if the machines stopped first.
    fn drive<T>(&self, mut slice: impl FnMut(&mut Pair, u64) -> Option<T>) -> (Pair, Option<T>) {
        let mut pair = (self.boot)();
        let started = Instant::now();
        let (mut step, mut from, mut typed) = (0, 0, 0);
        loop {
            while let Some(Step::Wait(what)) = self.script.get(step) {
                let found = pair.consoles[0][from..].windows(what.len()).position(|w| w == what.as_bytes());
                let Some(at) = found else { break };
                from += at + what.len();
                step += 1;
            }
            let mut left = 0;
            if let Some(Step::Type(line)) = self.script.get(step) {
                let rest = &line.as_bytes()[typed..];
                pair.typed = [0, 1].map(|n| pair.machines[n].type_in(rest));
                typed += pair.typed[0];
                left = rest.len() - pair.typed[0];
                if left == 0 {
                    (step, typed) = (step + 1, 0);
                }
            }
            let end = pair.time() + self.settings.slice;
            if let Some(found) = slice(&mut pair, end) {
                return (pair, Some(found));
            }
            // Asleep with nothing to wake it, unless what is left to type does.
            let typing = pair.stops[0] == Stopped::Idle && left != 0 && pair.typed[0] != 0;
            if pair.stops[0] != Stopped::Time && !typing {
                return (pair, None);
            }
            assert!(started.elapsed() < self.settings.limit, "time is up at {} of guest time", pair.time());
        }
    }

    /// The whole run at the wide spacing: the window of the first difference seen, or the pair at its end.
    fn whole(&self) -> Result<Pair, Window> {
        let Settings { ram_every, from, .. } = self.settings;
        let (mut agreed, mut next_ram, mut shown) = (0, from, 0);
        let (mut slices, mut rams) = (0u64, 0u64);
        let (mut pair, window) = self.drive(|pair, end| {
            pair.run(end);
            print!("{}", String::from_utf8_lossy(&pair.consoles[0][shown..]));
            shown = pair.consoles[0].len();
            let now = pair.time();
            if now < from {
                return None;
            }
            let ram = now >= next_ram || pair.stops[0] != Stopped::Time;
            if pair.differ(ram) {
                return Some(Window { from: agreed, to: now });
            }
            slices += 1;
            if ram {
                rams += 1;
                (agreed, next_ram) = (now, now + ram_every);
            }
            None
        });
        if let Some(window) = window {
            return Err(window);
        }
        // The end, however it was reached.
        if pair.differ(true) {
            return Err(Window { from: agreed, to: pair.time() });
        }
        println!(
            "\n--- compared {slices} times, RAM {} times: {} of guest time, {} slept",
            rams + 1,
            pair.time(),
            pair.machines[0].slept()
        );
        Ok(pair)
    }

    /// Start again and compare all, RAM too, every `piece` of guest time within `window`.
    fn narrow(&self, window: Window, piece: u64) -> Option<Window> {
        let mut agreed = window.from;
        let (_, found) = self.drive(|pair, end| {
            if end <= window.from {
                pair.run(end);
                return None;
            }
            if pair.time() < window.from {
                pair.run(window.from);
            }
            loop {
                pair.run(end.min(pair.time() + piece));
                let now = pair.time();
                if pair.differ(true) {
                    return Some(Some(Window { from: agreed, to: now }));
                }
                agreed = now;
                if now >= window.to {
                    return Some(None);
                }
                if now >= end || pair.stops[0] != Stopped::Time {
                    return None;
                }
            }
        });
        found.flatten()
    }

    /// Start again and run to `time`, where an interrupt that waits has been delivered.
    fn replay(&self, time: u64) -> Pair {
        let (mut pair, reached) = self.drive(|pair, end| {
            if end <= time {
                pair.run(end);
                return None;
            }
            if pair.time() < time {
                pair.run(time);
            }
            pair.run(time);
            Some(())
        });
        assert!(reached.is_some() && pair.time() == time, "not the same run again: {} for {time}", pair.time());
        assert!(!pair.differ(false), "they differ already at {time} when run another way");
        pair
    }

    /// The instruction the reference is at: its bytes and what they decode to. Fetching them is what
    /// running it does first.
    fn instruction(pair: &mut Pair) -> Instruction {
        let mut bytes = Vec::new();
        let mut decoded = String::from("it cannot be fetched");
        for (n, machine) in pair.machines.iter_mut().enumerate() {
            let cpu = machine.cpu.clone();
            let mode = cpu.mode();
            let mut got = Vec::new();
            for i in 0..15 {
                let linear = match mode {
                    Mode::Long64 => cpu.rip.wrapping_add(i),
                    _ => cpu.seg[CS].base.wrapping_add(cpu.rip + i) & u64::from(u32::MAX),
                };
                // Walks the tables only for the first byte and for one on a page not fetched from yet.
                let Some(at) = machine.memory.fetch_address(&cpu, linear) else { break };
                got.push(machine.ram_mut().get(at as usize).copied().unwrap_or(0xff));
                if let Ok(insn) = decode(&got, mode) {
                    decoded = format!("{} in {mode:?}: {insn:?}", insn.op.name());
                    break;
                }
            }
            if n == 0 {
                bytes = got;
            }
        }
        Instruction { number: pair.time(), rip: pair.machines[0].cpu.rip, bytes, decoded }
    }

    /// The pair run to `from`, and from there to `to` with all of that time given at once.
    fn at_once(&self, agreed: u64, from: u64, to: u64) -> Pair {
        let mut pair = self.replay(agreed);
        pair.run(from);
        pair.run(to);
        pair
    }

    /// The shortest run of instructions within `window`, given at once, after which the two differ: the
    /// first end that shows it, then the last start that still does. A translator that enters a block only
    /// when all of it fits the budget shows its fault at the block's end, so the end alone does not say
    /// which instruction it is.
    fn shortest(&self, window: Window) -> (u64, u64) {
        let differs = |from: u64, to: u64| self.at_once(window.from, from, to).differ(true);
        assert!(differs(window.from, window.to), "run whole, the window shows no difference: it cannot be narrowed");
        let (mut same, mut to) = (window.from, window.to);
        while to - same > 1 {
            let middle = same + (to - same) / 2;
            if differs(window.from, middle) {
                to = middle;
            } else {
                same = middle;
            }
        }
        // Started at the end there is nothing to run at once.
        let (mut from, mut late) = (window.from, to);
        while late - from > 1 {
            let middle = from + (late - from) / 2;
            if differs(middle, to) {
                from = middle;
            } else {
                late = middle;
            }
        }
        (from, to)
    }

    /// Where within `window` the two first differ.
    fn first(&self, mut window: Window) -> Finding {
        println!("\n--- a difference between {} and {} of guest time", window.from, window.to);
        let mut at_once = false;
        for piece in [self.settings.slice, 1000, 1] {
            let Some(narrower) = self.narrow(window, piece) else {
                at_once = true;
                break;
            };
            window = narrower;
            println!("--- between {} and {}", window.from, window.to);
        }
        let (from, to) = if at_once { self.shortest(window) } else { (window.from, window.from + 1) };
        let mut pair = self.replay(window.from);
        pair.run(from);
        let slept = pair.machines[0].slept();
        let mut instructions = vec![Self::instruction(&mut pair)];
        loop {
            let next = pair.time() + 1;
            if next >= to {
                break;
            }
            pair.run(next);
            // Again, so that an interrupt that waits is delivered before the instruction is read.
            pair.run(next);
            instructions.push(Self::instruction(&mut pair));
        }
        // The state after them, as it was found.
        let differences = self.at_once(window.from, from, to).differences();
        assert!(!differences.is_empty(), "the difference between {from} and {to} did not come again");
        Finding { instructions, at_once, slept, differences }
    }

    /// The pair at the end of a run without a difference, or the first instruction that made one.
    fn run(&self) -> Result<Pair, Finding> {
        self.whole().map_err(|window| self.first(window))
    }
}

fn setting(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.into())
}

fn number(name: &str, or: u64) -> u64 {
    setting(name, &or.to_string()).parse().unwrap_or_else(|_| panic!("{name}: a number"))
}

/// What a machine starts from.
struct Files {
    kernel: Vec<u8>,
    initramfs: Vec<u8>,
    disk: Option<PathBuf>,
}

fn files() -> Files {
    let directory = std::env::var_os("NOTVM_X86_LINUX").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").expect("HOME")).join("notvm-lab/x86-linux"),
        PathBuf::from,
    );
    let read = |name: &str| {
        std::fs::read(directory.join(name)).unwrap_or_else(|e| {
            panic!("{}: {e}; scripts/fetch-x86-linux.sh fetches it", directory.join(name).display())
        })
    };
    let (kernel, initramfs) = (read("vmlinuz"), read("initramfs"));
    Files { kernel, initramfs, disk: std::env::var_os("NOTVM_X86_DISK").map(PathBuf::from) }
}

/// Where the machine in this place has its copy of the disk.
fn copy_of_disk(place: usize) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("start-{place}.disk"))
}

/// A machine with `engine` and the kernel, the same each time. Its copy of the disk goes by its engine's place.
fn linux(files: &Files, engine: Boxed, place: usize) -> Machine {
    let ram = number("NOTVM_X86_RAM", 256) as usize * MIB;
    let command_line = setting("NOTVM_X86_CMDLINE", "console=ttyS0 earlycon=uart8250,io,0x3f8 nokaslr");
    let mut machine = Machine::new(ram, engine, 1_798_000_000);
    if let Some(disk) = &files.disk {
        let copy = copy_of_disk(place);
        let _ = std::fs::remove_file(&copy);
        std::fs::copy(disk, &copy).unwrap_or_else(|e| panic!("{}: {e}", disk.display()));
        let copy = std::fs::File::options().read(true).write(true).open(copy).unwrap();
        machine.attach_disk(copy, "PC1").unwrap();
    }
    if std::env::var_os("NOTVM_X86_NETWORK").is_some() {
        machine.attach_network([2, 0, 0, 0, 0, 1]);
    }
    load_with_seed(&mut machine, &files.kernel, &files.initramfs, &command_line, &[0x42; 32]).unwrap();
    machine
}

/// Whether two files are the same.
fn same(a: &Path, b: &Path) -> bool {
    Command::new("cmp").arg("-s").args([a, b]).status().expect("cmp").success()
}

/// A `Native` whose counts can be read after the machine has taken it.
struct Counted(Native, Arc<Mutex<Counts>>);

impl Engine<PcMemory> for Counted {
    fn run(
        &mut self,
        cpu: &mut Cpu,
        mem: &mut Mmu<PcMemory>,
        ports: &mut dyn Ports,
        signals: &Signals,
        budget: u64,
    ) -> Exit {
        let exit = self.0.run(cpu, mem, ports, signals, budget);
        *self.1.lock().unwrap() = self.0.counts();
        exit
    }
}

/// How long each engine of `NOTVM_X86_ENGINES` takes alone from power on to the login, and what `Native`
/// counted.
#[test]
#[ignore = "needs a kernel: scripts/fetch-x86-linux.sh"]
fn how_long_the_login_takes() {
    let files = files();
    let counts = Arc::new(Mutex::new(Counts::default()));
    for name in setting("NOTVM_X86_ENGINES", "stepper,blocks,native").split(',') {
        let engine = match name {
            "native" => Box::new(Counted(Native::new(), counts.clone())),
            other => engine(other),
        };
        let mut machine = linux(&files, engine, 0);
        let limit = Duration::from_secs(number("NOTVM_X86_SECONDS", 3600));
        let (started, mut console) = (Instant::now(), Vec::new());
        while !String::from_utf8_lossy(&console).contains("login:") {
            let stopped = machine.run(machine.time() + 1_000_000);
            console.extend(machine.printed());
            assert_eq!(stopped, Stopped::Time, "{name}: {}", String::from_utf8_lossy(&console));
            assert!(
                started.elapsed() < limit,
                "{name}: time is up at {} of guest time: {}",
                machine.time(),
                String::from_utf8_lossy(&console)
            );
        }
        let real = started.elapsed().as_secs_f64();
        let ran = machine.time() - machine.slept();
        println!("--- {name}: {real:.1} s to the login, {ran} instructions, {:.0} million/s", ran as f64 / real / 1e6);
    }
    println!("--- {:?}", counts.lock().unwrap());
}

#[test]
#[ignore = "needs a kernel: scripts/fetch-x86-linux.sh"]
fn two_engines_start_linux_the_same() {
    let files = files();
    let names = setting("NOTVM_X86_ENGINES", "stepper,blocks");
    let (first, second) = names.split_once(',').expect("NOTVM_X86_ENGINES: two names with a comma between");
    let boot = || Pair::new([(first, 0), (second, 1)].map(|(name, place)| linux(&files, engine(name), place)));
    let settings = Settings {
        slice: number("NOTVM_X86_SLICE", 1_000_000).max(1),
        ram_every: number("NOTVM_X86_RAM_EVERY", 100_000_000),
        from: number("NOTVM_X86_FROM", 0),
        limit: Duration::from_secs(number("NOTVM_X86_SECONDS", 3600)),
    };
    println!("--- {second} against {first}, slices of {}", settings.slice);
    let started = Instant::now();
    let pair = Compare { boot: &boot, script: LOGIN, settings }.run();
    println!("--- {:.1} s of real time", started.elapsed().as_secs_f64());
    let pair = pair.unwrap_or_else(|finding| panic!("{second} against {first}: {finding}"));
    let console = String::from_utf8_lossy(&pair.consoles[0]);
    assert!(console.contains("Power down"), "stopped before the end: {:?}", pair.stops[0]);
    assert_eq!(pair.stops[0], Stopped::Off);
    if files.disk.is_some() {
        assert!(same(&copy_of_disk(0), &copy_of_disk(1)), "the disks differ");
    }
}

// The proof that the above finds what it should: an engine that does one thing wrong.

const BASE: u64 = 0x1_0000;
const UNUSED: u64 = 0x70_0000;
const FAULTS: &[u8] = include_bytes!("../../../tests/x86/kernels/faults.bin");

#[derive(Clone, Copy, Debug)]
enum Change {
    /// RFLAGS' ID, which nothing sets but POPF.
    Flag,
    /// R15, which 32-bit code cannot reach.
    Register,
    /// A byte of RAM nothing uses.
    Byte,
}

/// `inner`, but after the instruction that starts at time `at` it changes one thing.
struct Planted<E> {
    inner: E,
    at: u64,
    change: Change,
    /// As a translator's fault would be: only if it was given all of a block at once. How many
    /// instructions before `at` the block starts, and how long it is.
    block: Option<(u64, u64)>,
}

impl<E: Engine<PcMemory>> Engine<PcMemory> for Planted<E> {
    fn run(
        &mut self,
        cpu: &mut Cpu,
        mem: &mut Mmu<PcMemory>,
        ports: &mut dyn Ports,
        signals: &Signals,
        budget: u64,
    ) -> Exit {
        let start = signals.time();
        let after = self.at + 1;
        if after <= start || after > start + budget {
            return self.inner.run(cpu, mem, ports, signals, budget);
        }
        let exit = self.inner.run(cpu, mem, ports, signals, after - start);
        let whole = self
            .block
            .is_none_or(|(before, long)| start <= self.at - before && start + budget >= self.at - before + long);
        if signals.time() == after && whole {
            match self.change {
                Change::Flag => cpu.flags ^= 1 << 21,
                Change::Register => cpu.gpr[15] ^= 1 << 40,
                Change::Byte => mem.physical.ram_mut()[UNUSED as usize] ^= 0x10,
            }
        }
        if exit != Exit::Budget || start + budget == after {
            return exit;
        }
        self.inner.run(cpu, mem, ports, signals, start + budget - after)
    }
}

/// A test kernel of tests/x86/kernels, started as its own tests start it.
fn kernel(engine: Boxed) -> Machine {
    let mut machine = Machine::new(8 * MIB, engine, 0);
    machine.ram_mut()[BASE as usize..][..FAULTS.len()].copy_from_slice(FAULTS);
    let sys = machine.cpu.sys.clone();
    machine.cpu = Cpu { rip: BASE, sys, ..Cpu::prot32() };
    machine
}

fn planted(at: u64, change: Change, block: Option<(u64, u64)>) -> Result<Pair, Finding> {
    let boot = || {
        let wrong = Planted { inner: Blocks::new(), at, change, block };
        Pair::new([kernel(Box::new(Stepper)), kernel(Box::new(wrong))])
    };
    let settings = Settings { slice: 3000, ram_every: 10_000, from: 0, limit: Duration::from_secs(600) };
    Compare { boot: &boot, script: &[], settings }.run()
}

#[test]
fn a_planted_fault_is_named_to_the_instruction() {
    let mut reference = kernel(Box::new(Stepper));
    assert_ne!(reference.run(1_000_000), Stopped::Time);
    let end = reference.time();
    // In the middle of a repeated string, and among ordinary instructions late on.
    for (at, change, block, expected) in [
        (end / 2, Change::Flag, None, "RFLAGS"),
        (end / 2, Change::Register, None, "R15"),
        (end / 2, Change::Byte, None, "memory 0x700000"),
        (end / 2, Change::Register, Some((0, 2)), "R15"),
        (end - 321, Change::Register, None, "R15"),
        // Shown only when the budget reaches the end of the block, well after the instruction.
        (end - 321, Change::Register, Some((3, 12)), "R15"),
    ] {
        let mut reference = kernel(Box::new(Stepper));
        assert_eq!(reference.run(at), Stopped::Time);
        let finding = planted(at, change, block).err().unwrap_or_else(|| panic!("{change:?} not found"));
        println!("{change:?}, block {block:?}: {finding}");
        assert_eq!(finding.at_once, block.is_some(), "{finding}");
        let longest = block.map_or(1, |(_, long)| long);
        assert!(finding.instructions.len() as u64 <= longest, "{change:?}: {finding}");
        let named = finding.instructions.iter().find(|i| i.number == at);
        let named = named.unwrap_or_else(|| panic!("{change:?}: {at} is not named: {finding}"));
        assert_eq!(named.rip, reference.cpu.rip, "{change:?}: {finding}");
        assert!(!named.bytes.is_empty() && named.decoded.contains(" in "), "{finding}");
        assert!(finding.differences[0].starts_with(expected), "{change:?}: {finding}");
    }
}

#[test]
fn a_right_engine_has_no_difference() {
    let boot = || Pair::new([kernel(engine("stepper")), kernel(engine("native"))]);
    let settings = Settings { slice: 3000, ram_every: 10_000, from: 500, limit: Duration::from_secs(600) };
    let pair = Compare { boot: &boot, script: &[], settings }.run();
    assert!(pair.is_ok(), "{}", pair.err().unwrap());
}
