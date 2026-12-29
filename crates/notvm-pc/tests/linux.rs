//! The start of a Linux kernel. The tests of `load` use a made-up setup header; the ones that start a real
//! kernel are ignored, since it has to be fetched first:
//!
//! ```text
//! scripts/fetch-x86-linux.sh ~/notvm-lab/x86-linux
//! cargo test --release -p notvm-pc --test linux -- --ignored --nocapture
//! ```
//!
//! They read `NOTVM_X86_LINUX` (the directory), `NOTVM_X86_ENGINE` (`blocks`, the default, or `stepper`),
//! `NOTVM_X86_SECONDS` (how long they may take, 600), `NOTVM_X86_RAM` (MiB, 512) and `NOTVM_X86_CMDLINE`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use notvm_pc::linux::{load, load_with_seed};
use notvm_pc::{map, Machine, Stopped};
use notvm_x86::state::{CS, DS, RSI};
use notvm_x86::{Blocks, Mode, Stepper};

const MIB: usize = 1 << 20;
const LOAD: u64 = 0x100_0000;
const INIT_SIZE: u32 = 0x40_0000;

fn put(image: &mut [u8], at: usize, value: u64, size: usize) {
    image[at..at + size].copy_from_slice(&value.to_le_bytes()[..size]);
}

/// A bzImage with one sector of setup and 8 KiB of kernel, as far as `load` looks.
fn image() -> Vec<u8> {
    let mut image = vec![0; 1024 + 8192];
    for (at, value, size) in [
        (0x1f1, 1, 1),
        (0x1fe, 0xaa55, 2),
        (0x200, 0x6aeb, 2),
        (0x202, u64::from(u32::from_le_bytes(*b"HdrS")), 4),
        (0x206, 0x020f, 2),
        (0x211, 1, 1),
        (0x22c, 0x7fff_ffff, 4),
        (0x230, 0x20_0000, 4),
        (0x234, 1, 1),
        (0x236, 1, 2),
        (0x238, 2047, 4),
        (0x258, LOAD, 8),
        (0x260, INIT_SIZE.into(), 4),
    ] {
        put(&mut image, at, value, size);
    }
    image[1024..].iter_mut().enumerate().for_each(|(n, b)| *b = n as u8);
    image
}

fn machine(ram: usize) -> Machine {
    Machine::new(ram, Box::new(Stepper), 0)
}

#[test]
fn a_kernel_is_put_where_its_header_says() {
    let (mut m, kernel) = (machine(64 * MIB), image());
    let (apic, pat) = (m.cpu.sys.apic_base, m.cpu.sys.pat);
    let initramfs = vec![0x5a; 5000];
    load(&mut m, &kernel, &initramfs, "console=ttyS0").unwrap();

    assert_eq!(m.cpu.mode(), Mode::Long64);
    assert_eq!((m.cpu.rip, m.cpu.gpr[RSI]), (LOAD + 0x200, 0x7000));
    assert_eq!((m.cpu.seg[CS].selector, m.cpu.seg[DS].selector, m.cpu.flags), (0x10, 0x18, 2));
    assert_eq!((m.cpu.sys.apic_base, m.cpu.sys.pat), (apic, pat));

    let ram = m.ram_mut();
    let word = |ram: &[u8], at: usize| u32::from_le_bytes(ram[at..at + 4].try_into().unwrap());
    let long = |ram: &[u8], at: usize| u64::from_le_bytes(ram[at..at + 8].try_into().unwrap());
    assert_eq!(ram[LOAD as usize..][..8192], kernel[1024..]);
    let zero = 0x7000;
    assert_eq!(&ram[zero + 0x202..zero + 0x206], b"HdrS");
    assert_eq!(ram[zero + 0x210], 0xff);
    let initrd = word(ram, zero + 0x218) as usize;
    assert_eq!((initrd % 4096, word(ram, zero + 0x21c)), (0, 5000));
    assert_eq!(initrd, 64 * MIB - 8192);
    assert_eq!(ram[initrd..][..5000], initramfs[..]);
    let command_line = word(ram, zero + 0x228) as usize;
    assert_eq!(&ram[command_line..][..14], b"console=ttyS0\0");
    assert_eq!(long(ram, zero + 0x070), map::TABLES);

    let seed = long(ram, zero + 0x250) as usize;
    assert_eq!((long(ram, seed), word(ram, seed + 8), word(ram, seed + 12)), (0, 9, 32));

    assert_eq!(ram[zero + 0x1e8], 4);
    let entry = |n: usize| {
        let at = zero + 0x2d0 + 20 * n;
        (long(ram, at), long(ram, at + 8), word(ram, at + 16))
    };
    assert_eq!(entry(0), (0, 0x9_fc00, 1));
    assert_eq!(entry(1), (map::TABLES, map::TABLES_END - map::TABLES, 2));
    assert_eq!(entry(2), (0x10_0000, 63 << 20, 1));
    assert_eq!(entry(3), (map::ECAM, map::ECAM_SIZE, 2));
}

#[test]
fn a_given_seed_makes_the_same_machine() {
    let ram = || {
        let mut m = machine(32 * MIB);
        load_with_seed(&mut m, &image(), &[1, 2, 3], "quiet", &[7; 32]).unwrap();
        m.ram_mut().to_vec()
    };
    assert!(ram() == ram());
}

#[test]
fn headers_that_cannot_be_started_are_errors() {
    let refused = |change: &dyn Fn(&mut Vec<u8>), ram: usize, line: &str| {
        let mut kernel = image();
        change(&mut kernel);
        let error = load(&mut machine(ram), &kernel, &[0; 100], line).unwrap_err();
        assert!(!error.is_empty());
    };
    let long_line = "a".repeat(2048);
    refused(&|k| k.truncate(0x100), 64 * MIB, "");
    refused(&|k| put(k, 0x1fe, 0, 2), 64 * MIB, "");
    refused(&|k| put(k, 0x202, 0, 4), 64 * MIB, "");
    refused(&|k| put(k, 0x206, 0x020b, 2), 64 * MIB, "");
    refused(&|k| put(k, 0x236, 0, 2), 64 * MIB, "");
    refused(&|k| put(k, 0x234, 0, 1), 64 * MIB, "");
    refused(&|k| put(k, 0x1f1, 255, 1), 64 * MIB, "");
    refused(&|k| put(k, 0x258, 0x1000, 8), 64 * MIB, "");
    refused(&|k| put(k, 0x258, !0 << 21, 8), 64 * MIB, "");
    refused(&|k| put(k, 0x260, 100, 4), 64 * MIB, "");
    refused(&|k| put(k, 0x260, u32::MAX.into(), 4), 64 * MIB, "");
    refused(&|k| put(k, 0x22c, 0x1000, 4), 64 * MIB, "");
    refused(&|_| {}, 16 * MIB, "");
    refused(&|_| {}, 64 * MIB, &long_line);
    refused(&|_| {}, 64 * MIB, "a\0b");
    // An initramfs that would reach into the kernel.
    let error = load(&mut machine(24 * MIB), &image(), &vec![0; 5 * MIB], "");
    assert!(error.is_err());
}

#[test]
fn no_byte_of_a_header_makes_load_panic() {
    for at in 0x1f0..0x270 {
        for value in [0, 1, 0x7f, 0x80, 0xff] {
            let mut kernel = image();
            kernel[at] = value;
            let _ = load(&mut machine(32 * MIB), &kernel, &[0; 100], "x");
        }
    }
    for length in 0..0x300 {
        let _ = load(&mut machine(32 * MIB), &image()[..length], &[], "");
    }
}

/// A started kernel and what it printed.
struct Run {
    machine: Machine,
    console: Vec<u8>,
    started: Instant,
    limit: Duration,
    stopped: Option<Stopped>,
}

fn setting(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.into())
}

impl Run {
    fn new() -> Run {
        let directory = std::env::var_os("NOTVM_X86_LINUX").map_or_else(
            || PathBuf::from(std::env::var_os("HOME").expect("HOME")).join("notvm-lab/x86-linux"),
            PathBuf::from,
        );
        let read = |name: &str| {
            std::fs::read(directory.join(name)).unwrap_or_else(|e| {
                panic!("{}: {e}; scripts/fetch-x86-linux.sh fetches it", directory.join(name).display())
            })
        };
        let ram = setting("NOTVM_X86_RAM", "512").parse::<usize>().expect("NOTVM_X86_RAM") * MIB;
        let mut machine = match setting("NOTVM_X86_ENGINE", "blocks").as_str() {
            "stepper" => Machine::new(ram, Box::new(Stepper), 1_798_000_000),
            "blocks" => Machine::new(ram, Box::new(Blocks::new()), 1_798_000_000),
            other => panic!("NOTVM_X86_ENGINE={other}: blocks or stepper"),
        };
        let command_line = setting("NOTVM_X86_CMDLINE", "console=ttyS0 earlycon=uart8250,io,0x3f8 nokaslr");
        load_with_seed(&mut machine, &read("vmlinuz"), &read("initramfs"), &command_line, &[0x42; 32]).unwrap();
        let seconds = setting("NOTVM_X86_SECONDS", "600").parse().expect("NOTVM_X86_SECONDS");
        let limit = Duration::from_secs(seconds);
        Run { machine, console: Vec::new(), started: Instant::now(), limit, stopped: None }
    }

    fn print(&mut self) {
        let new = self.machine.printed();
        print!("{}", String::from_utf8_lossy(&new));
        self.console.extend(new);
    }

    /// Run until the console shows `what` after the first `from` bytes; answers where it ends. `None` when
    /// the machine stopped or the time is up.
    fn wait(&mut self, what: &str, from: usize) -> Option<usize> {
        loop {
            let found = self.console[from..].windows(what.len()).position(|w| w == what.as_bytes());
            if let Some(at) = found {
                return Some(from + at + what.len());
            }
            if self.stopped.is_some() || self.started.elapsed() > self.limit {
                return None;
            }
            let stopped = self.machine.run(self.machine.time() + 1_000_000);
            self.print();
            if stopped != Stopped::Time {
                self.stopped = Some(stopped);
            }
        }
    }

    fn type_line(&mut self, line: &str) {
        let mut left = line.as_bytes();
        while !left.is_empty() && self.stopped.is_none() && self.started.elapsed() < self.limit {
            left = &left[self.machine.type_in(left)..];
            let stopped = self.machine.run(self.machine.time() + 1_000_000);
            self.print();
            if stopped != Stopped::Time {
                // Asleep with nothing to wake it, unless what was just typed does.
                self.stopped = (stopped != Stopped::Idle || left.len() == line.len()).then_some(stopped);
            }
        }
    }

    /// Where it got, for a failure's message and the summary.
    fn summary(&self) -> String {
        let cpu = &self.machine.cpu;
        format!(
            "{} instructions, {:.3} s of guest time, {:.1} s of real time; stopped: {:?}; RIP {:#x}, CR2 {:#x}",
            self.machine.time() - self.machine.slept(),
            self.machine.time() as f64 / 1e9,
            self.started.elapsed().as_secs_f64(),
            self.stopped,
            cpu.rip,
            cpu.cr2,
        )
    }
}

#[test]
#[ignore = "needs a kernel: scripts/fetch-x86-linux.sh"]
fn the_kernel_prints() {
    let mut run = Run::new();
    let banner = run.wait("Linux version", 0);
    // Then as far as it gets.
    run.wait("login:", banner.unwrap_or(0));
    println!("\n--- {}", run.summary());
    assert!(banner.is_some(), "no banner: {}", run.summary());
}

#[test]
#[ignore = "needs a kernel: scripts/fetch-x86-linux.sh"]
fn a_login_on_the_serial_console() {
    let mut run = Run::new();
    let at = run.wait("login:", 0);
    let at = at.unwrap_or_else(|| panic!("no login: {}", run.summary()));
    println!("\n--- the login: {}", run.summary());
    run.type_line("root\n");
    let at = run.wait("# ", at).unwrap_or_else(|| panic!("no shell: {}", run.summary()));
    // The words are cut in two so that the echo of what is typed does not match.
    run.type_line("uname -m; echo su''m $(seq 1 1000 >/tmp/n; md5sum </tmp/n)\n");
    let at = run.wait("x86_64\r\n", at).unwrap_or_else(|| panic!("no uname: {}", run.summary()));
    // `seq 1 1000 | md5sum`.
    let at = run.wait("sum 53d025127ae99ab79e8502aae2d9bea6", at);
    let at = at.unwrap_or_else(|| panic!("no checksum: {}", run.summary()));
    run.type_line("poweroff -f\n");
    run.wait("Power down", at).unwrap_or_else(|| panic!("no power down: {}", run.summary()));
    while run.stopped.is_none() && run.started.elapsed() < run.limit {
        run.wait("\u{1}never", at);
    }
    println!("\n--- the end: {}", run.summary());
    assert_eq!(run.stopped, Some(Stopped::Off), "{}", run.summary());
}
