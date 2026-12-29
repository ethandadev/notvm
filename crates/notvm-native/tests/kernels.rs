//! The small kernels of tests/x86/kernels on `Native` and on `Blocks`: the same text, processor, memory and
//! time at the end.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notvm_native::{Counts, Native};
use notvm_pc::{Machine, PcMemory, Stopped};
use notvm_x86::{Blocks, Cpu, Engine, Exit, Mmu, Ports, Signals};

const BASE: u64 = 0x1_0000;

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

/// The disk that disk.c expects, new.
fn disk() -> std::fs::File {
    let mut blocks: Vec<u8> = (0..1024 * 128u32).flat_map(|n| (n / 128 * 65536 + n % 128).to_le_bytes()).collect();
    for (block, answer) in [(8, 1), (16, 2)] {
        // mov eax, answer; ret
        blocks[512 * block..][..6].copy_from_slice(&[0xb8, answer, 0, 0, 0, 0xc3]);
    }
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("native-disk");
    std::fs::write(&path, blocks).unwrap();
    std::fs::File::options().read(true).write(true).open(path).unwrap()
}

/// Run a kernel, with the network card in the first slot or the disk.
fn run(
    network: bool,
    kernel: &[u8],
    engine: Box<dyn Engine<PcMemory> + Send>,
    slice: u64,
) -> (Machine, Vec<u8>, Stopped) {
    let mut m = Machine::new(8 << 20, engine, 0);
    if network {
        m.attach_network([2, 0, 0, 0, 0, 1]);
    } else {
        m.attach_disk(disk(), "PC1").unwrap();
    }
    m.ram_mut()[BASE as usize..][..kernel.len()].copy_from_slice(kernel);
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: BASE, sys, ..Cpu::prot32() };
    loop {
        let stopped = m.run(m.time() + slice);
        assert!(m.time() < 2_000_000, "no end");
        // All that is on its way comes in, until it is quiet.
        let mut heard = false;
        while network && stopped == Stopped::Idle && m.listen(Duration::from_millis(if heard { 50 } else { 300 })) {
            heard = true;
        }
        if stopped != Stopped::Time && !heard {
            let printed = m.printed();
            return (m, printed, stopped);
        }
    }
}

#[test]
fn native_does_what_blocks_does() {
    // Whether the kernel goes to 64-bit code, where there is something to translate.
    let kernels: [(&str, bool, &[u8]); 6] = [
        ("faults", true, include_bytes!("../../../tests/x86/kernels/faults.bin")),
        ("paging", true, include_bytes!("../../../tests/x86/kernels/paging.bin")),
        ("legacy", false, include_bytes!("../../../tests/x86/kernels/legacy.bin")),
        ("timers", true, include_bytes!("../../../tests/x86/kernels/timers.bin")),
        ("disk", true, include_bytes!("../../../tests/x86/kernels/disk.bin")),
        ("network", true, include_bytes!("../../../tests/x86/kernels/network.bin")),
    ];
    for (name, long, kernel) in kernels {
        let (mut a, printed, stopped) = run(name == "network", kernel, Box::new(Blocks::new()), 1_000_000);
        assert!(!printed.is_empty(), "{name} printed nothing");
        assert!(!printed.windows(4).any(|w| w == b"FAIL"), "{name}: {}", String::from_utf8_lossy(&printed));
        // As it is used, with every block translated at once, and with room for only a few of them.
        let engines: [fn() -> Native; 3] =
            [Native::new, || Native::new().hot_after(1), || Native::new().hot_after(1).room(1024)];
        for (which, engine) in engines.into_iter().enumerate() {
            for slice in [1_000_000, 7] {
                let counts = Arc::new(Mutex::new(Counts::default()));
                let (mut b, again, end) =
                    run(name == "network", kernel, Box::new(Counted(engine(), counts.clone())), slice);
                let what = format!("{name}, engine {which}, slices of {slice}");
                assert_eq!(
                    (String::from_utf8_lossy(&printed), stopped),
                    (String::from_utf8_lossy(&again), end),
                    "{what}"
                );
                assert_eq!(a.cpu, b.cpu, "{what}");
                assert_eq!((a.time(), a.slept()), (b.time(), b.slept()), "{what}");
                assert!(a.ram_mut() == b.ram_mut(), "{what}: memory differs");
                let counts = *counts.lock().unwrap();
                println!("{what}: {counts:?}");
                if long && which != 0 {
                    assert!(
                        counts.translated > 0 && counts.filled > 0 && counts.links > 0,
                        "{what}: nothing translated, {counts:?}"
                    );
                }
            }
        }
    }
}
