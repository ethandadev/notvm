//! The seven kernels of tests/x86/bench on the Mac's own code and in a PC in 64-bit mode with pages of 4 KiB,
//! on each engine: all must answer the same. Prints the best of several runs, the time against native code, the
//! geometric mean of that, the speed as a share of native and what `Native` counted. `Native` is also timed
//! doing the kernel a second time, which leaves out the interpreter's part, translating and the first misses.
//!
//! ```text
//! cargo run --release -p notvm-native --example kernels
//! ```
//!
//! `NOTVM_X86_RUNS` is how many runs the best is taken from (5), and `NOTVM_X86_ENGINES` which engines run
//! (`stepper,blocks,native`; the two slow ones take most of the time). `NOTVM_X86_CODE` is a folder for what
//! `Native` made of each kernel, as words for the assembler: `clang -c`, then `otool -tV`.
//! Needs Xcode's tools for the native side.

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod bench {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use notvm_native::{Counts, Made, Native};
    use notvm_pc::{Machine, PcMemory, Stopped};
    use notvm_x86::state::{RAX, RDI, RDX, RSI, RSP};
    use notvm_x86::{Blocks, Cpu, Engine, Exit, Mmu, Ports, Signals, Stepper};

    const BINARY: &[u8] = include_bytes!("../../../tests/x86/bench/kernels.bin");

    /// Each kernel and its size, in the order of `run` in kernels.c.
    const KERNELS: [(&str, u64); 7] = [
        ("sieve", 200_000),
        ("heap", 20_000),
        ("crc", 20_000),
        ("sha", 3000),
        ("lz", 60_000),
        ("fib", 24),
        ("qsort", 30_000),
    ];
    const ENGINES: [&str; 3] = ["stepper", "blocks", "native"];

    // Where things are in the machine. Tables from TABLES: the PML4, the PDPT, the directory, then the tables.
    const RAM: u64 = 16 << 20;
    const TABLES: u64 = 0x1000;
    const CODE: u64 = 0x1_0000;
    const SCRATCH: u64 = 0x20_0000;
    const STACK: u64 = 0x80_0000;

    /// `Native`, with its counts where they can be seen from outside the machine.
    struct Counted(Native, Arc<Mutex<Seen>>);

    /// The counts, and the code if it is asked for.
    #[derive(Clone, Default)]
    struct Seen {
        counts: Counts,
        code: Option<Vec<Made>>,
    }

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
            let mut seen = self.1.lock().unwrap();
            seen.counts = self.0.counts();
            if let Some(code) = &mut seen.code {
                *code = self.0.code();
            }
            exit
        }
    }

    /// A PC about to run kernel `kernel`, all of its RAM mapped onto itself in pages of 4 KiB.
    fn machine(engine: Box<dyn Engine<PcMemory> + Send>, kernel: u64, size: u64) -> Machine {
        let mut m = Machine::new(RAM as usize, engine, 0);
        let ram = m.ram_mut();
        let mut put = |at: u64, value: u64| ram[at as usize..][..8].copy_from_slice(&value.to_le_bytes());
        // Present and writable.
        let entry = |at: u64| at | 3;
        put(TABLES, entry(TABLES + 0x1000));
        put(TABLES + 0x1000, entry(TABLES + 0x2000));
        for table in 0..RAM >> 21 {
            let at = TABLES + 0x3000 + 0x1000 * table;
            put(TABLES + 0x2000 + 8 * table, entry(at));
            for page in 0..512 {
                put(at + 8 * page, entry(table << 21 | page << 12));
            }
        }
        ram[CODE as usize..][..BINARY.len()].copy_from_slice(BINARY);
        let sys = m.cpu.sys.clone();
        m.cpu = Cpu { rip: CODE, cr3: TABLES, sys, ..Cpu::long64() };
        // PG, and PAE, which 64-bit mode's tables need.
        m.cpu.cr0 |= 1 << 31;
        m.cpu.cr4 |= 1 << 5;
        for (register, value) in [(RDI, kernel), (RSI, SCRATCH), (RDX, size), (RSP, STACK)] {
            m.cpu.gpr[register] = value;
        }
        m
    }

    struct Measured {
        result: u64,
        best: Duration,
        /// The same kernel once more in the same machine, with its code translated and its pages known.
        again: Duration,
        instructions: u64,
        counts: Counts,
    }

    /// The best of `runs`, each in a machine and with an engine of its own: translating is part of a run.
    fn measure(name: &str, kernel: u64, size: u64, runs: u32) -> Measured {
        let mut measured = Measured {
            result: 0,
            best: Duration::MAX,
            again: Duration::MAX,
            instructions: 0,
            counts: Counts::default(),
        };
        for turn in 0..2 * runs {
            let counts = Arc::new(Mutex::new(Seen::default()));
            let engine: Box<dyn Engine<PcMemory> + Send> = match name {
                "stepper" => Box::new(Stepper),
                "blocks" => Box::new(Blocks::new()),
                _ => Box::new(Counted(Native::new(), counts.clone())),
            };
            let mut m = machine(engine, kernel, size);
            let begin = m.cpu.clone();
            let run = |m: &mut Machine| {
                let started = Instant::now();
                // Far more than any of them needs. HLT with no interrupt to come is the end.
                let stopped = m.run(m.time() + (1 << 40));
                let took = started.elapsed();
                let end = CODE + 6;
                assert_eq!((stopped, m.cpu.rip), (Stopped::Idle, end), "{name}, kernel {kernel}: CR2 {:#x}", m.cpu.cr2);
                took
            };
            // Every other time: once up to the HLT and not through it, which the run before counted, and then
            // again.
            if turn % 2 == 1 {
                let instructions = measured.instructions - 1;
                assert_eq!((m.run(instructions), m.cpu.rip), (Stopped::Time, CODE + 5), "{name}, kernel {kernel}");
                m.cpu = Cpu { sys: m.cpu.sys.clone(), ..begin };
                measured.again = measured.again.min(run(&mut m));
                assert_eq!(m.cpu.gpr[RAX], measured.result, "{name}, kernel {kernel}, the second time");
                continue;
            }
            measured.best = measured.best.min(run(&mut m));
            (measured.result, measured.instructions) = (m.cpu.gpr[RAX], m.time());
            measured.counts = counts.lock().unwrap().counts;
        }
        measured
    }

    /// What `Native` makes of a kernel, a label for each block that names its RIP and instructions, as text for
    /// the assembler.
    fn code(kernel: u64, size: u64) -> String {
        let seen = Arc::new(Mutex::new(Seen { code: Some(Vec::new()), ..Seen::default() }));
        let mut m = machine(Box::new(Counted(Native::new(), seen.clone())), kernel, size);
        m.run(1 << 40);
        let mut text = String::new();
        for block in seen.lock().unwrap().code.take().unwrap() {
            // As otool gives the addresses of kernels.bin's instructions.
            text += &format!("block_{:x}_does_{}:\n", block.rip - CODE, block.instructions);
            for word in block.words {
                text += &format!("    .long {word:#010x}\n");
            }
        }
        text
    }

    /// The result and the best time of the Mac's own program.
    fn native(program: &Path, kernel: u64, size: u64, runs: u32) -> (u64, Duration) {
        let arguments = [kernel, size, runs.into()].map(|n| n.to_string());
        let output = Command::new(program).args(arguments).output().expect("the native program");
        assert!(output.status.success(), "the native program: {}", output.status);
        let printed = String::from_utf8(output.stdout).expect("numbers");
        let mut numbers = printed.split_whitespace().map(|n| n.parse::<u64>().expect("a number"));
        let result = numbers.next().expect("a result");
        (result, Duration::from_nanos(numbers.next().expect("a time")))
    }

    fn build(into: &Path) -> PathBuf {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/x86/bench/build.sh");
        let status = Command::new("sh").arg(script).arg(into).status().expect("sh");
        assert!(status.success(), "build.sh: {status}");
        into.join("kernels")
    }

    fn load() -> String {
        let mut load = [0.0; 3];
        // SAFETY: the array has room for the three.
        let got = unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
        let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
        match got {
            3 => format!("load {:.1} {:.1} {:.1} on {cores} cores", load[0], load[1], load[2]),
            _ => "load unknown".into(),
        }
    }

    pub fn main() {
        let runs: u32 = std::env::var("NOTVM_X86_RUNS").map_or(5, |n| n.parse().expect("NOTVM_X86_RUNS"));
        assert!(runs > 0, "NOTVM_X86_RUNS");
        // As the native program asks for itself, so that both sides of the ratio are scheduled alike.
        // SAFETY: it changes only how this thread is scheduled.
        let refused = unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) };
        assert_eq!(refused, 0, "pthread_set_qos_class_self_np");
        let folder = std::env::temp_dir().join(format!("notvm-kernels-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder to build in");
        let program = build(&folder);
        if cfg!(debug_assertions) {
            println!("A DEBUG BUILD: the times of the engines mean nothing; use --release.");
        }
        let wanted = std::env::var("NOTVM_X86_ENGINES").unwrap_or(ENGINES.join(","));
        let engines: Vec<&str> = wanted.split(',').collect();
        assert!(engines.iter().all(|name| ENGINES.contains(name)), "NOTVM_X86_ENGINES");
        if let Some(into) = std::env::var_os("NOTVM_X86_CODE") {
            for (kernel, (name, size)) in (0..).zip(KERNELS) {
                std::fs::write(Path::new(&into).join(format!("{name}.s")), code(kernel, size)).expect("NOTVM_X86_CODE");
            }
        }
        println!("best of {runs}; {} at the start", load());
        println!(
            "kernel  instructions  native us    {:>16} {:>16} {:>16} {:>16}",
            "stepper", "blocks", "native", "native again"
        );
        let mut logs = [0.0; 4];
        let mut counted = Vec::new();
        for (kernel, (name, size)) in (0..).zip(KERNELS) {
            let (result, time) = native(&program, kernel, size, runs);
            let time_us = time.as_secs_f64() * 1e6;
            let mut columns = String::new();
            let mut instructions = 0;
            for (n, engine) in ENGINES.into_iter().enumerate() {
                if !engines.contains(&engine) {
                    columns += &format!(" {:>16}", "-");
                    continue;
                }
                let measured = measure(engine, kernel, size, runs);
                assert_eq!(measured.result, result, "{name} on {engine} against native code");
                let mut column = |n: usize, took: Duration| {
                    let us = took.as_secs_f64() * 1e6;
                    let against = us / time_us;
                    logs[n] += against.ln();
                    columns += &format!(" {us:>8.0} {against:>6.2}x");
                };
                column(n, measured.best);
                instructions = measured.instructions;
                if engine == "native" {
                    column(n + 1, measured.again);
                    counted.push((name, measured.counts));
                }
            }
            println!("{name:<7} {instructions:>12} {time_us:>10.0}    {columns}");
        }
        let means = logs.map(|sum| (sum / KERNELS.len() as f64).exp());
        // Of what did not run there is no mean.
        let ran = |mean: &f64, text: String| if *mean == 1.0 { "-".into() } else { text };
        let against: String = means.iter().map(|mean| format!(" {:>16}", ran(mean, format!("{mean:.2}x")))).collect();
        let share: String =
            means.iter().map(|mean| format!(" {:>16}", ran(mean, format!("{:.1}%", 100.0 / mean)))).collect();
        println!("{:<34}{against}", "geometric mean against native");
        println!("{:<34}{share}", "speed as a share of native");
        println!("{} at the end; all results equal\n\nwhat Native counted:", load());
        for (name, counts) in counted {
            println!("{name:<7} {counts:?}");
        }
        std::fs::remove_dir_all(&folder).ok();
    }
}

fn main() {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    bench::main();
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    eprintln!("Native runs on Apple's processors only.");
}
