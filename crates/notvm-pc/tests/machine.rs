//! The machine without its chips: code runs from RAM, prints and stops.

use notvm_pc::{Machine, Stopped};
use notvm_x86::{Blocks, Cpu, Physical};

fn machine(code: &[u8]) -> Machine {
    let mut m = Machine::new(0x10_0000, Box::new(Blocks::new()), 0);
    m.ram_mut()[0x1000..0x1000 + code.len()].copy_from_slice(code);
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: 0x1000, sys, ..Cpu::long64() };
    m
}

#[test]
fn it_prints_and_sleeps() {
    // mov edx, 0x3f8; mov al, 'o'; out dx, al; mov al, 'k'; out dx, al; hlt
    let mut m = machine(b"\xba\xf8\x03\0\0\xb0o\xee\xb0k\xee\xf4");
    assert_eq!(m.run(1000), Stopped::Idle);
    assert_eq!((m.printed(), m.time()), (b"ok".to_vec(), 6));
}

#[test]
fn it_stops_on_time() {
    // jmp $
    let mut m = machine(b"\xeb\xfe");
    assert_eq!(m.run(1000), Stopped::Time);
    assert_eq!((m.time(), m.cpu.sys.tsc), (1000, 1000));
}

#[test]
fn a_write_to_a_watched_page_is_told_once() {
    let mut m = machine(b"");
    let memory = &mut m.memory.physical;
    assert!(memory.watch(0x2abc) && !memory.watch(0x10_0000));
    memory.write(0x3000, 8, 1);
    assert_eq!(memory.written(), None);
    memory.write(0x2ff8, 8, 7);
    memory.write(0x2000, 1, 7);
    assert_eq!((memory.written(), memory.written()), (Some(0x2000), None));
    assert_eq!(memory.ram(0x2fff).unwrap()[0xff8], 7);
    assert_eq!((memory.read(0xf000_0000, 4), memory.ram(0x10_0000)), (0xffff_ffff, None));
}
