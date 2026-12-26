//! A whole machine's program, tests/system/machine.S, from real mode to ring 3 in protected and long
//! mode and back: what every handler found when it was entered. The rules are those of volume 3 of
//! Intel's manual; no reference processor runs this.

mod common;

use common::Ram;
use notvm_x86::state::{CS, DS, FS, GS, RCX, RSP, SS};
use notvm_x86::{deliver, step, Cpu, Event, Mode, Ports, Stop};

const BASE: u64 = 0x1000;
const EXPECT: u64 = 0x500;

/// Port 0xe9, which every handler writes first.
#[derive(Default)]
struct Said(Option<u8>);

impl Ports for Said {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, port: u16, _: u8, value: u32) {
        assert_eq!(port, 0xe9);
        self.0 = Some(value as u8);
    }
}

/// The processor on entry to a handler.
struct Entry {
    number: u8,
    cpu: Cpu,
    /// Six words from the top of the stack, as wide as the mode's frames.
    stack: [u64; 6],
    expect: u64,
}

fn run() -> (Vec<Entry>, Cpu) {
    let code = include_bytes!("system/machine.bin");
    let mut ram = Ram(vec![0; 0x20_0000]);
    ram.put(BASE as usize, code);
    let mut cpu = Cpu::real16();
    cpu.sys.idtr.limit = 0x3ff;
    cpu.rip = BASE;
    let mut said = Said::default();
    let mut entries = Vec::new();
    for _ in 0..10_000 {
        let at = cpu.rip;
        match step(&mut cpu, &mut ram, &mut said) {
            Ok(()) => {}
            Err(Stop::Fault(f)) => {
                deliver(&mut cpu, &mut ram, Event::Exception(f)).unwrap_or_else(|e| panic!("{f:?} at {at:#x}: {e:?}"))
            }
            Err(Stop::Halt) => return (entries, cpu),
            Err(stop) => panic!("{stop:?} at {at:#x}"),
        }
        if let Some(number) = said.0.take() {
            let width = match cpu.mode() {
                Mode::Real16 => 2,
                Mode::Long64 => 8,
                _ => 4,
            };
            let top = cpu.seg[SS].base + cpu.gpr[RSP];
            let stack = std::array::from_fn(|i| ram.get(top + i as u64 * u64::from(width), width));
            entries.push(Entry { number, cpu: cpu.clone(), stack, expect: ram.get(EXPECT, 4) });
        }
    }
    panic!("no HLT; at {:#x} after {} handlers", cpu.rip, entries.len());
}

/// What a frame must hold: the error code if the vector has one, where to return to, CS, and for a
/// change of level (always, in long mode) the stack left behind.
struct Frame {
    number: u8,
    error: Option<u64>,
    cs: u64,
    outer: Option<(u64, u64)>,
    /// Where the handler's own stack pointer ends up.
    rsp: u64,
}

fn check(e: &Entry, want: Frame) {
    let n = want.number;
    assert_eq!(e.number, n);
    let mut words = e.stack.iter().copied();
    if let Some(code) = want.error {
        assert_eq!(words.next(), Some(code), "error code, handler {n:#x}");
    }
    assert_eq!(words.next(), Some(e.expect), "return address, handler {n:#x}");
    assert_eq!(words.next(), Some(want.cs), "CS, handler {n:#x}");
    words.next();
    if let Some((sp, ss)) = want.outer {
        assert_eq!((words.next(), words.next()), (Some(sp), Some(ss)), "stack, handler {n:#x}");
    }
    assert_eq!(e.cpu.gpr[RSP], want.rsp, "handler {n:#x}");
    assert_eq!(e.cpu.cpl(), 0);
}

#[test]
fn real_to_long_mode_ring_three_and_back() {
    let (entries, end) = run();
    let numbers: Vec<u8> = entries.iter().map(|e| e.number).collect();
    assert_eq!(
        numbers,
        [
            0x01, 0x02, 0x10, 0x11, 0x12, 0x14, 0x12, 0x13, 0x15, 0x16, 0x17, 0x20, 0x23, 0x24, 0x22, 0x21, 0x21, 0x21,
            0x25, 0x01,
        ],
        "{numbers:x?}"
    );
    let mut e = entries.iter();
    let mut next = || e.next().unwrap();

    // Real mode: IP, CS and FLAGS, two bytes each.
    for _ in 0..2 {
        let got = next();
        assert_eq!(got.cpu.mode(), Mode::Real16);
        check(got, Frame { number: got.number, error: None, cs: 0, outer: None, rsp: 0x6ffa });
    }

    // Ring 0 in protected mode stays on its stack.
    let de = next();
    assert_eq!(de.cpu.mode(), Mode::Prot32);
    check(de, Frame { number: 0x10, error: None, cs: 0x08, outer: None, rsp: 0x7000 - 12 });
    check(next(), Frame { number: 0x11, error: Some(0x80), cs: 0x08, outer: None, rsp: 0x7000 - 16 });

    // From ring 3 the stack comes from the TSS, and holds the one left.
    let user = Some((0x6000, 0x23));
    let cli = next();
    check(cli, Frame { number: 0x12, error: Some(0), cs: 0x1b, outer: user, rsp: 0x6800 - 24 });
    // IRET to ring 3 made the segment only ring 0 may use null.
    assert_eq!((cli.cpu.seg[FS].selector, cli.cpu.seg[DS].selector), (0, 0x23));
    check(next(), Frame { number: 0x14, error: None, cs: 0x1b, outer: user, rsp: 0x6800 - 20 });
    // INT through a gate of ring 0: #GP with the gate's number, on the INT itself.
    check(next(), Frame { number: 0x12, error: Some(0x0d * 8 + 2), cs: 0x1b, outer: user, rsp: 0x6800 - 24 });
    let page = next();
    check(page, Frame { number: 0x13, error: Some(4), cs: 0x1b, outer: user, rsp: 0x6800 - 24 });
    assert_eq!(page.cpu.cr2, 0x20_0004);

    // The call gate copied the parameter between CS:EIP and SS:ESP.
    let gate = next();
    assert_eq!(gate.stack[..5], [gate.expect, 0x1b, 0x1234, 0x5ffc, 0x23]);
    assert_eq!((gate.cpu.gpr[RSP], gate.cpu.cpl()), (0x6800 - 20, 0));

    let sysenter = next();
    assert_eq!((sysenter.cpu.seg[CS].selector, sysenter.cpu.seg[SS].selector), (0x08, 0x10));
    assert_eq!(sysenter.cpu.gpr[RSP], 0x6600);

    // RET 4 and SYSEXIT left ring 3's stack as it was before the parameter.
    let leave = next();
    assert_eq!(leave.stack[1..5], [0x1b, leave.stack[2], 0x6000, 0x23]);

    // Long mode always saves SS:RSP, and starts the frame on 16 bytes.
    let ud = next();
    assert_eq!(ud.cpu.mode(), Mode::Long64);
    check(ud, Frame { number: 0x20, error: None, cs: 0x38, outer: Some((0x6ff8, 0x40)), rsp: 0x6ff0 - 40 });
    check(next(), Frame { number: 0x23, error: Some(0), cs: 0x38, outer: Some((0x7000, 0x40)), rsp: 0x7000 - 48 });

    let syscall = next();
    assert_eq!((syscall.cpu.seg[CS].selector, syscall.cpu.seg[SS].selector), (0x38, 0x40));
    assert_eq!(syscall.cpu.gpr[RCX], syscall.expect);
    // R11 keeps IF, which SFMASK then cleared; the stack is still the program's.
    assert_eq!((syscall.cpu.gpr[11], syscall.cpu.flags & 0x200), (0x202, 0));
    assert_eq!((syscall.cpu.gpr[RSP], syscall.cpu.seg[GS].base), (0x6000, 0x1234_5000));

    // Ring 3: #PF on its interrupt stack, the others on RSP0 rounded down.
    let user = Some((0x6000, 0x53));
    let page = next();
    check(page, Frame { number: 0x22, error: Some(4), cs: 0x5b, outer: user, rsp: 0x5000 - 48 });
    assert_eq!((page.cpu.cr2, page.cpu.seg[SS].selector), (0x30_0008, 0));
    for code in [0, 0, 3 * 8 + 2] {
        check(next(), Frame { number: 0x21, error: Some(code), cs: 0x5b, outer: user, rsp: 0x4800 - 48 });
    }
    let leave = next();
    assert_eq!(leave.stack[1..5], [0x5b, leave.stack[2], 0x6000, 0x53]);

    let real = next();
    check(real, Frame { number: 0x01, error: None, cs: 0, outer: None, rsp: 0x6ffa });
    assert_eq!((end.mode(), end.cpl(), end.cr0 & 0x8000_0001, end.efer & 0x500), (Mode::Real16, 0, 0, 0));
}
