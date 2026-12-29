//! The machine without its chips, code that runs from RAM, prints and stops; and the two APICs by themselves.

use notvm_pc::{map, Machine, Stopped};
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
fn bound_raises_br_outside_its_limits() {
    // mov eax, 5; bound eax, [0x2000]; mov al, 11; bound eax, [0x2000]; hlt. With no IDT, #BR ends it.
    let mut m = machine(b"\xb8\x05\0\0\0\x62\x05\x00\x20\0\0\xb0\x0b\x62\x05\x00\x20\0\0\xf4");
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: 0x1000, sys, ..Cpu::prot32() };
    m.ram_mut()[0x2000..0x2008].copy_from_slice(&[0, 0, 0, 0, 10, 0, 0, 0]);
    assert_eq!(m.run(1000), Stopped::Shutdown);
    assert_eq!(m.cpu.rip, 0x100d);
}

/// 32-bit code that switches the local APIC on and starts a one-shot of 100 for vector 0x40.
fn timer_then(rest: &[u8]) -> Machine {
    let mut code = Vec::new();
    for (register, value) in [(0xf0u32, 0x1ffu32), (0x3e0, 0xb), (0x320, 0x40), (0x380, 100)] {
        code.extend([0xc7, 0x05]);
        code.extend((0xfee0_0000 + register).to_le_bytes());
        code.extend(value.to_le_bytes());
    }
    code.extend(rest);
    let mut m = machine(&code);
    let sys = m.cpu.sys.clone();
    m.cpu = Cpu { rip: 0x1000, sys, ..Cpu::prot32() };
    m
}

#[test]
fn hlt_without_interrupts_is_idle_though_a_timer_runs() {
    let mut m = timer_then(b"\xf4");
    assert_eq!(m.run(1000), Stopped::Idle);
    assert_eq!((m.time(), m.slept()), (5, 0));
    assert_eq!(m.run(1000), Stopped::Idle);
}

#[test]
fn hlt_sleeps_to_the_timer_in_slices() {
    // sti; hlt. With no IDT the interrupt ends the machine, when the timer of the fourth instruction fires.
    let mut m = timer_then(b"\xfb\xf4");
    while m.run(m.time() + 9) == Stopped::Time {
        assert!(m.time() < 200);
    }
    assert_eq!((m.time(), m.slept(), m.cpu.sys.tsc), (103, 97, 103));
}

#[test]
fn a_write_to_cr8_shows_in_the_task_priority_at_once() {
    // mov eax, 5; mov cr8, rax; mov ecx, 0xfee00080; mov ebx, [rcx]; hlt
    let mut m = machine(b"\xb8\x05\0\0\0\x44\x0f\x22\xc0\xb9\x80\0\xe0\xfe\x8b\x19\xf4");
    assert_eq!(m.run(1000), Stopped::Idle);
    assert_eq!(m.cpu.gpr[3], 0x50);
}

#[test]
fn the_last_write_of_the_task_priority_wins() {
    const CR8: &[u8] = b"\xb8\x05\0\0\0\x44\x0f\x22\xc0"; // mov eax, 5; mov cr8, rax
    for value in [0, 0x30, 0x90] {
        let tpr = [b"\xc7\x01".as_slice(), &u32::to_le_bytes(value)].concat(); // mov dword [rcx], value
        for (first, second, want) in [(CR8, &tpr[..], value), (&tpr[..], CR8, 0x50)] {
            // mov ecx, 0xfee00080; the two writes; hlt
            let code = [b"\xb9\x80\0\xe0\xfe", first, second, b"\xf4"].concat();
            for slice in [1, 1000] {
                let mut m = machine(&code);
                while m.run(m.time() + slice) == Stopped::Time {
                    assert!(m.time() < 100);
                }
                assert_eq!(m.board().lapic.priority(), want as u8, "{value:#x} {slice} {code:x?}");
            }
        }
    }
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

#[test]
fn nothing_a_driver_writes_to_the_network_card_ends_the_machine() {
    let mut m = machine(b"\xeb\xfe");
    m.attach_network([2, 0, 0, 0, 0, 1]);
    let at = map::PCI;
    // xorshift
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    // Descriptors that all say they are done.
    m.ram_mut()[0x4000..0x8000].fill(0x11);
    for _ in 0..3000 {
        let register = [0, 0xc8, 0xd0, 0xd8, 0x100, 0x2800, 0x2804, 0x2808, 0x2810, 0x2818, 0x3808, 0x3810, 0x3818]
            [random(13) as usize];
        let value = match (register, random(4)) {
            (0x2804, 0..3) => 0,
            (_, 0) => random(1 << 32),
            (0x2808 | 0x3808, _) => random(8) * 128,
            (0x2800, _) => 0x4000 + random(16) * 16,
            _ => random(64),
        };
        m.board().write(at + register, 4, value);
        if random(8) == 0 {
            m.listen(std::time::Duration::ZERO);
        }
    }
    assert_eq!(m.run(100), Stopped::Time);
}

mod chips {
    use notvm_pc::ioapic::IoApic;
    use notvm_pc::lapic::Lapic;

    const TPR: u16 = 0x80;
    const PPR: u16 = 0xa0;
    const EOI: u16 = 0xb0;
    const LDR: u16 = 0xd0;
    const DFR: u16 = 0xe0;
    const SVR: u16 = 0xf0;
    const ISR: u16 = 0x100;
    const TMR: u16 = 0x180;
    const IRR: u16 = 0x200;
    const ESR: u16 = 0x280;
    const ICR: u16 = 0x300;
    const ICR_HIGH: u16 = 0x310;
    const TIMER: u16 = 0x320;
    const ERROR: u16 = 0x370;
    const INITIAL: u16 = 0x380;
    const CURRENT: u16 = 0x390;
    const DIVIDE: u16 = 0x3e0;

    fn on() -> Lapic {
        let mut a = Lapic::new(3);
        a.write(SVR, 0x1ff, 0);
        a
    }

    #[test]
    fn after_a_reset() {
        let mut a = Lapic::new(3);
        assert_eq!((a.read(0x20, 0), a.read(0x30, 0)), (3 << 24, 0x0005_0014));
        assert_eq!((a.read(SVR, 0), a.read(DFR, 0), a.read(LDR, 0)), (0xff, !0, 0));
        for lvt in (TIMER..=ERROR).step_by(16) {
            assert_eq!(a.read(lvt, 0), 0x1_0000);
            // While switched off the mask cannot be cleared.
            a.write(lvt, 0x20, 0);
            assert_eq!(a.read(lvt, 0), 0x1_0020);
        }
        a.accept(0x40, false);
        assert_eq!(a.pending(), None);
    }

    #[test]
    fn priority_goes_by_class() {
        let mut a = on();
        a.accept(0x41, false);
        a.accept(0x35, true);
        assert_eq!((a.read(IRR + 0x20, 0), a.read(IRR + 0x10, 0), a.read(TMR + 0x10, 0)), (1 << 1, 1 << 21, 1 << 21));
        assert_eq!(a.take(), Some(0x41));
        assert_eq!((a.read(ISR + 0x20, 0), a.read(PPR, 0), a.pending()), (1 << 1, 0x40, None));
        // The same class waits, a higher one does not.
        a.accept(0x4f, false);
        assert_eq!(a.pending(), None);
        a.accept(0x50, false);
        assert_eq!(a.take(), Some(0x50));
        // EOI ends the highest in service, and tells of the level-triggered ones.
        assert_eq!(a.write(EOI, 0, 0), None);
        assert_eq!(a.pending(), None);
        assert_eq!(a.write(EOI, 0, 0), None);
        assert_eq!(a.take(), Some(0x4f));
        assert_eq!(a.write(EOI, 0, 0), None);
        assert_eq!(a.take(), Some(0x35));
        assert_eq!(a.write(EOI, 0, 0), Some(0x35));
        assert_eq!(a.write(EOI, 0, 0), None);
    }

    #[test]
    fn the_task_priority_holds_back() {
        let mut a = on();
        a.accept(0x61, false);
        a.write(TPR, 0x6f, 0);
        assert_eq!((a.pending(), a.read(PPR, 0), a.priority()), (None, 0x6f, 0x6f));
        a.set_priority(0x50);
        assert_eq!((a.pending(), a.read(TPR, 0)), (Some(0x61), 0x50));
    }

    #[test]
    fn ipis_to_itself_and_to_others() {
        let mut a = on();
        a.write(LDR, 0x2100_0000, 0);
        let sent = |a: &mut Lapic, high: u32, low: u32| {
            a.write(ICR_HIGH, high, 0);
            a.write(ICR, low, 0);
            // Delivery status is idle.
            assert_eq!(a.read(ICR, 0) & 1 << 12, 0);
            let got = a.take().is_some();
            a.write(EOI, 0, 0);
            got
        };
        assert!(sent(&mut a, 0, 0x4_0040));
        assert!(sent(&mut a, 0, 0x8_0040));
        assert!(!sent(&mut a, 0, 0xc_0040));
        assert!(sent(&mut a, 3 << 24, 0x40));
        assert!(sent(&mut a, 0xff << 24, 0x40));
        assert!(!sent(&mut a, 1 << 24, 0x40));
        // Logical, flat: a bit in common.
        assert!(sent(&mut a, 0x01 << 24, 0x840));
        assert!(!sent(&mut a, 0x02 << 24, 0x840));
        // Cluster 2, member 1.
        a.write(DFR, 0, 0);
        assert!(sent(&mut a, 0x21 << 24, 0x840));
        assert!(sent(&mut a, 0xf1 << 24, 0x840));
        assert!(!sent(&mut a, 0x31 << 24, 0x840));
        // INIT goes nowhere here.
        assert!(!sent(&mut a, 0, 0x4_4540));
    }

    #[test]
    fn messages_from_devices() {
        let mut a = on();
        a.write(LDR, 0x2100_0000, 0);
        let mut got = |address, data| {
            a.message(address, data);
            let vector = a.take();
            a.write(EOI, 0, 0);
            vector
        };
        // This processor, all of them, another one.
        assert_eq!(got(0xfee0_3000, 0x40), Some(0x40));
        assert_eq!(got(0xfeef_f000, 0x40), Some(0x40));
        assert_eq!(got(0xfee0_1000, 0x40), None);
        // Logical, also for the lowest priority of a set, as Linux sends to it.
        assert_eq!(got(0xfee0_1004, 0x41), Some(0x41));
        assert_eq!(got(0xfee2_100c, 0x141), Some(0x41));
        assert_eq!(got(0xfee0_2004, 0x41), None);
        // An NMI has nowhere to go, and an address elsewhere is memory's.
        assert_eq!(got(0xfee0_3000, 0x440), None);
        assert_eq!((got(0xfed0_3000, 0x40), got(0x1_fee0_3000, 0x40)), (None, None));
    }

    #[test]
    fn errors_are_read_after_a_write() {
        let mut a = on();
        a.write(ERROR, 0xfe, 0);
        a.write(ICR, 0x4_0005, 0);
        assert_eq!(a.read(ESR, 0), 0);
        assert_eq!(a.pending(), Some(0xfe));
        a.write(ESR, 0, 0);
        assert_eq!(a.read(ESR, 0), 1 << 5);
        a.accept(3, false);
        assert_eq!(a.read(0x40, 0), 0);
        a.write(ESR, 0, 0);
        assert_eq!(a.read(ESR, 0), 1 << 6 | 1 << 7);
        a.write(ESR, 0, 0);
        assert_eq!(a.read(ESR, 0), 0);
        // An error entry that is itself illegal ends.
        a.write(ERROR, 0x02, 0);
        a.accept(3, false);
    }

    #[test]
    fn one_shot_counts_down_once() {
        let mut a = on();
        a.write(TIMER, 0x30, 100);
        a.write(DIVIDE, 0x3, 100);
        a.write(INITIAL, 10, 100);
        // Divided by 16.
        assert_eq!((a.next(), a.read(CURRENT, 100), a.read(CURRENT, 116)), (Some(260), 10, 9));
        assert_eq!((a.read(CURRENT, 117), a.read(CURRENT, 259), a.pending()), (9, 1, None));
        a.tick(260);
        assert_eq!((a.take(), a.next(), a.read(CURRENT, 300)), (Some(0x30), None, 0));
    }

    #[test]
    fn periodic_keeps_its_beat() {
        let mut a = on();
        a.write(TIMER, 0x2_0030, 0);
        a.write(DIVIDE, 0xb, 0);
        a.write(INITIAL, 100, 0);
        a.tick(100);
        assert_eq!((a.take(), a.next()), (Some(0x30), Some(200)));
        // Late: one interrupt, and the next on the old beat.
        a.tick(555);
        assert_eq!((a.pending(), a.next(), a.read(CURRENT, 555)), (None, Some(600), 45));
        a.write(EOI, 0, 555);
        assert_eq!(a.take(), Some(0x30));
        a.write(INITIAL, 0, 555);
        assert_eq!(a.next(), None);
    }

    #[test]
    fn a_new_divider_keeps_the_count() {
        let mut a = on();
        a.write(TIMER, 0x30, 0);
        a.write(DIVIDE, 0xb, 0);
        a.write(INITIAL, 100, 0);
        // By 2 from the 60 that are left.
        a.write(DIVIDE, 0, 40);
        assert_eq!((a.next(), a.read(CURRENT, 40)), (Some(160), 60));
        for (code, by) in [(0, 2), (1, 4), (2, 8), (3, 16), (8, 32), (9, 64), (10, 128), (11, 1)] {
            a.write(DIVIDE, code, 1000);
            a.write(INITIAL, 7, 1000);
            assert_eq!(a.next(), Some(1000 + 7 * by), "{code}");
        }
    }

    #[test]
    fn a_masked_timer_expires_unheard() {
        let mut a = on();
        a.write(TIMER, 0x1_0030, 0);
        a.write(INITIAL, 10, 0);
        assert_eq!((a.next(), a.read(CURRENT, 30)), (None, 0));
        a.write(TIMER, 0x30, 30);
        a.tick(1000);
        assert_eq!(a.pending(), None);
    }

    #[test]
    fn the_deadline_timer() {
        let mut a = on();
        // Outside its mode the deadline is not kept.
        a.set_deadline(Some(50));
        assert_eq!(a.deadline(), None);
        a.write(TIMER, 0x4_0030, 0);
        a.write(INITIAL, 10, 0);
        assert_eq!((a.next(), a.read(CURRENT, 0), a.read(INITIAL, 0)), (None, 0, 0));
        a.set_deadline(Some(50));
        assert_eq!((a.deadline(), a.next()), (Some(50), Some(50)));
        a.tick(49);
        assert_eq!(a.pending(), None);
        a.tick(50);
        assert_eq!((a.take(), a.deadline()), (Some(0x30), None));
        a.set_deadline(Some(90));
        a.write(TIMER, 0x30, 60);
        assert_eq!((a.deadline(), a.next()), (None, None));
    }

    const SELECT: u16 = 0;
    const WINDOW: u16 = 0x10;

    fn entry(i: &mut IoApic, a: &mut Lapic, line: u8, value: u64) {
        for half in 0..2 {
            i.write(SELECT, u32::from(0x10 + 2 * line + half), a);
            i.write(WINDOW, (value >> (32 * half)) as u32, a);
        }
    }

    fn low(i: &mut IoApic, a: &mut Lapic, line: u8) -> u32 {
        i.write(SELECT, u32::from(0x10 + 2 * line), a);
        i.read(WINDOW)
    }

    const DEST: u64 = 3 << 56;
    const LEVEL: u64 = 1 << 15;
    const LOW: u64 = 1 << 13;
    const MASK: u64 = 1 << 16;

    #[test]
    fn io_apic_registers() {
        let (mut i, mut a) = (IoApic::new(), on());
        i.write(SELECT, 1, &mut a);
        assert_eq!((i.read(SELECT), i.read(WINDOW)), (1, 0x0017_0011));
        i.write(SELECT, 0, &mut a);
        i.write(WINDOW, 0xffff_ffff, &mut a);
        assert_eq!(i.read(WINDOW), 0x0f00_0000);
        assert_eq!(low(&mut i, &mut a, 23), 0x1_0000);
        entry(&mut i, &mut a, 23, !0);
        // Delivery status and remote IRR cannot be written.
        assert_eq!(low(&mut i, &mut a, 23), 0x1_afff);
        i.write(SELECT, 0x10 + 2 * 23 + 1, &mut a);
        assert_eq!(i.read(WINDOW), 0xff00_0000);
    }

    #[test]
    fn an_edge_line_sends_on_a_rise_only() {
        let (mut i, mut a) = (IoApic::new(), on());
        let took = |a: &mut Lapic| {
            let v = a.take();
            a.write(EOI, 0, 0);
            v
        };
        // Lost while masked.
        i.set(4, true, &mut a);
        entry(&mut i, &mut a, 4, DEST | 0x24);
        i.set(4, true, &mut a);
        assert_eq!(took(&mut a), None);
        i.set(4, false, &mut a);
        i.set(4, true, &mut a);
        assert_eq!(took(&mut a), Some(0x24));
        i.set(4, true, &mut a);
        assert_eq!(took(&mut a), None);
        // Active low: the fall is the rise.
        entry(&mut i, &mut a, 4, DEST | LOW | 0x24);
        i.set(4, false, &mut a);
        assert_eq!(took(&mut a), Some(0x24));
        i.set(4, true, &mut a);
        assert_eq!(took(&mut a), None);
    }

    #[test]
    fn a_level_line_sends_again_after_eoi_while_up() {
        let (mut i, mut a) = (IoApic::new(), on());
        i.set(9, true, &mut a);
        // Unmasking a line that is up sends.
        entry(&mut i, &mut a, 9, DEST | LEVEL | 0x39);
        assert_eq!((a.take(), low(&mut i, &mut a, 9) & 1 << 14), (Some(0x39), 1 << 14));
        i.set(9, true, &mut a);
        assert_eq!(a.read(IRR + 0x10, 0), 0);
        assert_eq!(a.write(EOI, 0, 0), Some(0x39));
        i.end(0x39, &mut a);
        assert_eq!(a.take(), Some(0x39));
        i.set(9, false, &mut a);
        assert_eq!(a.write(EOI, 0, 0), Some(0x39));
        i.end(0x39, &mut a);
        assert_eq!((a.take(), low(&mut i, &mut a, 9) & 1 << 14), (None, 0));
    }

    #[test]
    fn writing_edge_ends_a_level_interrupt() {
        let (mut i, mut a) = (IoApic::new(), on());
        entry(&mut i, &mut a, 2, DEST | LEVEL | 0x39);
        i.set(2, true, &mut a);
        entry(&mut i, &mut a, 2, DEST | MASK | 0x39);
        assert_eq!(low(&mut i, &mut a, 2) & 1 << 14, 0);
    }

    #[test]
    fn delivery_and_destination() {
        let (mut i, mut a) = (IoApic::new(), on());
        a.write(LDR, 0x0400_0000, 0);
        let mut arrives = |value: u64, a: &mut Lapic| {
            entry(&mut i, a, 1, value);
            i.set(1, false, a);
            i.set(1, true, a);
            let got = a.take().is_some();
            a.write(EOI, 0, 0);
            got
        };
        assert!(arrives(DEST | 0x40, &mut a));
        assert!(arrives(DEST | 0x140, &mut a));
        assert!(arrives(0xff << 56 | 0x40, &mut a));
        assert!(!arrives(1 << 56 | 0x40, &mut a));
        assert!(arrives(0x04 << 56 | 0x840, &mut a));
        assert!(!arrives(0x02 << 56 | 0x840, &mut a));
        // NMI.
        assert!(!arrives(DEST | 0x440, &mut a));
    }

    #[test]
    fn a_level_line_waits_for_the_local_apic() {
        let (mut i, mut a) = (IoApic::new(), Lapic::new(0));
        entry(&mut i, &mut a, 3, LEVEL | 0x33);
        i.set(3, true, &mut a);
        assert_eq!(low(&mut i, &mut a, 3) & 1 << 14, 0);
        a.write(SVR, 0x1ff, 0);
        i.set(3, true, &mut a);
        assert_eq!(a.take(), Some(0x33));
    }
}
