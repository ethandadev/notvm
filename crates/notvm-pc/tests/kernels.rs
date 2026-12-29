//! The small kernels of tests/x86/kernels, each run on `Stepper` and on `Blocks`: both must print the
//! same, and leave the same processor, memory and time. `sh tests/x86/kernels/build.sh` assembles them.

use std::path::PathBuf;
use std::time::Duration;

use notvm_pc::board::Board;
use notvm_pc::{Machine, Stopped};
use notvm_x86::{Blocks, Cpu, Engine, Stepper};

const BASE: u64 = 0x1_0000;
const RAM: usize = 8 << 20;
/// Far more than any of them needs.
const LONG: u64 = 2_000_000;

/// What a kernel printed, and why the machine stopped each time.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    printed: String,
    stops: Vec<Stopped>,
}

/// What a machine has besides its processor and chips.
type Fitting<'a> = &'a dyn Fn(&mut Machine);

/// Run a kernel to its end. Each time it stops, `outside` may do something from outside and answer true
/// to go on. It is given how often it has done so, and `slice` is how far the machine runs at a time.
fn run_with(
    kernel: &[u8],
    engine: Box<dyn Engine<notvm_pc::PcMemory> + Send>,
    slice: u64,
    fit: Fitting,
    outside: &dyn Fn(&mut Machine, usize) -> bool,
) -> (Machine, Run) {
    let mut m = Machine::new(RAM, engine, 0);
    fit(&mut m);
    m.ram_mut()[BASE as usize..BASE as usize + kernel.len()].copy_from_slice(kernel);
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: BASE, sys, ..Cpu::prot32() };
    let mut run = Run { printed: String::new(), stops: Vec::new() };
    let mut turn = 0;
    loop {
        let stop = m.run(m.time().saturating_add(slice));
        run.printed += &String::from_utf8(m.printed()).unwrap();
        assert!(m.time() < LONG, "no end after {}", run.printed);
        if stop == Stopped::Time {
            continue;
        }
        run.stops.push(stop);
        if !outside(&mut m, turn) {
            return (m, run);
        }
        turn += 1;
    }
}

/// On both engines, and on one of them in small slices too.
fn kernel(kernel: &[u8], outside: &dyn Fn(&mut Machine, usize) -> bool) -> Run {
    fitted(kernel, &|_| {}, outside)
}

fn fitted(kernel: &[u8], fit: Fitting, outside: &dyn Fn(&mut Machine, usize) -> bool) -> Run {
    let (mut stepper, run) = run_with(kernel, Box::new(Stepper), LONG, fit, outside);
    for (engine, slice) in [(Box::new(Blocks::new()) as Box<_>, LONG), (Box::new(Blocks::new()) as Box<_>, 7)] {
        let (mut other, again) = run_with(kernel, engine, slice, fit, outside);
        assert_eq!(run, again);
        assert_eq!(stepper.cpu, other.cpu);
        assert_eq!((stepper.time(), stepper.slept()), (other.time(), other.slept()));
        assert!(stepper.ram_mut() == other.ram_mut(), "memory differs");
    }
    run
}

/// The lines a kernel prints when every check holds.
fn passed(checks: &[&str]) -> String {
    checks.iter().map(|name| format!("{name} ok\n")).collect::<String>() + "done\n"
}

fn alone(_: &mut Machine, _: usize) -> bool {
    false
}

/// Put a line of the I/O APIC up or down, as a chip would.
fn line(m: &mut Machine, n: u8, up: bool) {
    let mut board = m.board();
    let Board { ioapic, lapic, .. } = &mut *board;
    ioapic.set(n, up, lapic);
    board.settle();
}

#[test]
fn faults() {
    let run = kernel(include_bytes!("../../../tests/x86/kernels/faults.bin"), &alone);
    let checks = "de db-int1 bp ud nm np gp-selector ss gp-address gp-int pf-read pf-cr2 pf-write pf-cr2-write \
                  mf xm ts ist ist-stack df user-cli user-cs user-rsp0 user-ud user-hlt user-int user-de user-pf \
                  user-pf-supervisor";
    assert_eq!(run.printed, passed(&checks.split_whitespace().collect::<Vec<_>>()));
    // It ends by faulting with no IDT.
    assert_eq!(run.stops, [Stopped::Shutdown]);
}

#[test]
fn paging() {
    let run = kernel(include_bytes!("../../../tests/x86/kernels/paging.bin"), &alone);
    let checks = "page-4k page-1g page-2m page-2m-accessed-dirty not-present not-present-cr2 not-present-write \
                  reserved nx-reserved nx-fetch nx-off-runs wp-off-writes wp-fault wp-unchanged accessed dirty \
                  accessed-dirty-at-once before-change stale-entry invlpg global-read global-kept global-invlpg \
                  cr3-forgets smep smap-off-reads smap-read smap-write stac clac";
    assert_eq!(run.printed, passed(&checks.split_whitespace().collect::<Vec<_>>()));
    assert_eq!(run.stops, [Stopped::Idle]);
}

#[test]
fn legacy_modes() {
    let run = kernel(include_bytes!("../../../tests/x86/kernels/legacy.bin"), &alone);
    let checks = "of de ud gp np ss bp bits32-4m bits32-accessed-dirty bits32-not-present bits32-cr2 \
                  bits32-mapped-again bits32-stale bits32-invlpg bits32-df pae-2m pae-accessed pae-nx pae-stale pae-invlpg \
                  pae-pointer-reserved user-cli user-cs user-esp0 user-int user-pf";
    assert_eq!(run.printed, passed(&checks.split_whitespace().collect::<Vec<_>>()));
    assert_eq!(run.stops, [Stopped::Idle]);
}

#[test]
fn timers_and_priorities() {
    let run = kernel(include_bytes!("../../../tests/x86/kernels/timers.bin"), &alone);
    let checks = "version cpuid-deadline oneshot-time oneshot-once oneshot-stops current-count divider \
                  periodic-time periodic-stopped deadline-reads-back deadline-time deadline-once \
                  deadline-reads-zero deadline-past deadline-past-at-once masked-timer sti-hlt sti-hlt-after \
                  sti-shadow popf-at-once self-ipi-at-once tpr-holds tpr-shows-in-cr8 tpr-lowered cr8-holds \
                  cr8-shows-in-tpr cr8-lowered cr8-once cr8-holds-timer cr8-exception cr8-gives-timer nesting ppr-in-service \
                  ppr-after";
    assert_eq!(run.printed, passed(&checks.split_whitespace().collect::<Vec<_>>()));
    assert_eq!(run.stops, [Stopped::Idle]);
}

#[test]
fn lines_through_the_io_apic() {
    // What the test does each time the kernel sleeps with nothing to wake it.
    let outside = |m: &mut Machine, turn: usize| {
        let moves: &[(u8, bool)] = match turn {
            0 => &[(6, true)],
            // No rise, then one.
            1 => &[(6, true), (6, false), (6, true)],
            2 => &[(5, true)],
            3 => &[(5, false), (6, false), (6, true)],
            _ => return false,
        };
        for &(n, up) in moves {
            line(m, n, up);
        }
        true
    };
    let run = kernel(include_bytes!("../../../tests/x86/kernels/lines.bin"), &outside);
    let expected = "ioapic-version ok\nready\nedge-rise ok\nedge-again ok\nlevel-sent-again ok\n\
                    remote-irr-set ok\nremote-irr-cleared ok\nlevel-unmasked ok\nlower\nlevel-down-quiet ok\n\
                    edge-wakes ok\nactive-low ok\ndone\n";
    assert_eq!(run.printed, expected);
    assert_eq!(run.stops, [Stopped::Idle; 5]);
}

/// The disk that tests/x86/kernels/disk.c expects, new.
fn disk(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut blocks: Vec<u8> = (0..1024 * 128u32).flat_map(|n| (n / 128 * 65536 + n % 128).to_le_bytes()).collect();
    for (block, answer) in [(8, 1), (16, 2)] {
        // mov eax, answer; ret
        blocks[512 * block..][..6].copy_from_slice(&[0xb8, answer, 0, 0, 0, 0xc3]);
    }
    std::fs::write(&path, blocks).unwrap();
    path
}

#[test]
fn the_disk_reads_writes_and_interrupts() {
    let fit = |m: &mut Machine| {
        let file = std::fs::File::options().read(true).write(true).open(disk("kernels-disk")).unwrap();
        m.attach_disk(file, "PC1").unwrap();
    };
    let run = fitted(include_bytes!("../../../tests/x86/kernels/disk.bin"), &fit, &alone);
    println!("{}", run.printed);
    assert!(run.printed.ends_with("done\n") && !run.printed.contains("FAIL"), "{}", run.printed);
    assert_eq!(run.printed.lines().count(), 30);
    // What was written is in the file: block 900, and nothing else.
    let mut expected = std::fs::read(disk("kernels-disk-again")).unwrap();
    let written: Vec<u8> = (0..128u32).flat_map(|n| (901 << 16 | n).to_le_bytes()).collect();
    expected[900 * 512..901 * 512].copy_from_slice(&written);
    assert!(std::fs::read(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("kernels-disk")).unwrap() == expected);
}

#[test]
fn the_network_card_sends_and_receives() {
    let fit = |m: &mut Machine| m.attach_network([2, 0, 0, 0, 0, 1]);
    // Each time the kernel sleeps all that is on its way comes in, until it is quiet.
    let answer = |m: &mut Machine, _: usize| {
        let mut heard = false;
        while m.listen(Duration::from_millis(if heard { 50 } else { 300 })) {
            heard = true;
        }
        heard
    };
    let run = fitted(include_bytes!("../../../tests/x86/kernels/network.bin"), &fit, &answer);
    println!("{}", run.printed);
    assert!(run.printed.ends_with("done\n") && !run.printed.contains("FAIL"), "{}", run.printed);
}
