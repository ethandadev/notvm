//! The small kernels of tests/x86/kernels on `Native` and on `Blocks`: the same text, processor, memory and
//! time at the end.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use notvm_native::Native;
use notvm_pc::{Machine, PcMemory, Stopped};
use notvm_x86::{Blocks, Cpu, Engine};

const BASE: u64 = 0x1_0000;

fn run(kernel: &[u8], engine: Box<dyn Engine<PcMemory> + Send>, slice: u64) -> (Machine, Vec<u8>, Stopped) {
    let mut m = Machine::new(8 << 20, engine, 0);
    m.ram_mut()[BASE as usize..][..kernel.len()].copy_from_slice(kernel);
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: BASE, sys, ..Cpu::prot32() };
    loop {
        let stopped = m.run(m.time() + slice);
        assert!(m.time() < 2_000_000, "no end");
        if stopped != Stopped::Time {
            let printed = m.printed();
            return (m, printed, stopped);
        }
    }
}

#[test]
fn native_does_what_blocks_does() {
    let kernels: [(&str, &[u8]); 4] = [
        ("faults", include_bytes!("../../../tests/x86/kernels/faults.bin")),
        ("paging", include_bytes!("../../../tests/x86/kernels/paging.bin")),
        ("legacy", include_bytes!("../../../tests/x86/kernels/legacy.bin")),
        ("timers", include_bytes!("../../../tests/x86/kernels/timers.bin")),
    ];
    for (name, kernel) in kernels {
        let (mut a, printed, stopped) = run(kernel, Box::new(Blocks::new()), 1_000_000);
        assert!(!printed.is_empty(), "{name} printed nothing");
        for slice in [1_000_000, 7] {
            let (mut b, again, end) = run(kernel, Box::new(Native::new()), slice);
            assert_eq!((String::from_utf8_lossy(&printed), stopped), (String::from_utf8_lossy(&again), end), "{name}");
            assert_eq!(a.cpu, b.cpu, "{name}");
            assert_eq!((a.time(), a.slept()), (b.time(), b.slept()), "{name}");
            assert!(a.ram_mut() == b.ram_mut(), "{name}: memory differs");
        }
    }
}
