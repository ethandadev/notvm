//! The system side case by case, from the rules in Intel's manual: what faults and what each fault
//! leaves, shutdown, what a TLB is told, and CPUID.

mod common;

use common::Ram;
use notvm_x86::flags::{IF, ZF};
use notvm_x86::state::{CS, DS, FS, GS, RAX, RBX, RCX, RDX, SS};
use notvm_x86::{deliver, step, Access, Cpu, Event, Fault, Invalidate, Memory, Ports, Segment, Stop};

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

const AT: u64 = 0x1000;

fn machine(mut cpu: Cpu, code: &[u8]) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; 0x1_0000]);
    ram.put(AT as usize, code);
    cpu.rip = AT;
    cpu.gpr[4] = 0x8000;
    (cpu, ram)
}

fn one(cpu: &mut Cpu, code: &[u8]) -> Result<(), Stop> {
    let (mut with, mut ram) = machine(cpu.clone(), code);
    with.gpr[4] = cpu.gpr[4];
    let done = step(&mut with, &mut ram, &mut NoPorts);
    *cpu = with;
    done
}

/// One instruction that must fault and leave the processor as it was.
fn faults(mut cpu: Cpu, code: &[u8], fault: Fault) {
    cpu.rip = AT;
    cpu.gpr[4] = 0x8000;
    let before = cpu.clone();
    assert_eq!(one(&mut cpu, code), Err(Stop::Fault(fault)), "{code:02x?}");
    assert_eq!(cpu, before, "{code:02x?}");
}

fn user() -> Cpu {
    let mut cpu = Cpu::long64();
    cpu.seg[CS].selector = 3;
    cpu
}

#[test]
fn privileged_instructions_fault_in_ring_three() {
    let gp = [
        &[0x0f, 0x22, 0xc0][..],         // mov cr0, rax
        &[0x0f, 0x20, 0xd8],             // mov rax, cr3
        &[0x0f, 0x21, 0xc0],             // mov rax, dr0
        &[0x0f, 0x30],                   // wrmsr
        &[0x0f, 0x32],                   // rdmsr
        &[0x0f, 0x06],                   // clts
        &[0x0f, 0x09],                   // wbinvd
        &[0x0f, 0x01, 0x10],             // lgdt
        &[0x0f, 0x01, 0x38],             // invlpg
        &[0x0f, 0x01, 0xf8],             // swapgs
        &[0x0f, 0x00, 0xd0],             // lldt ax
        &[0x0f, 0x00, 0xd8],             // ltr ax
        &[0x0f, 0x33],                   // rdpmc
        &[0x66, 0x0f, 0x38, 0x82, 0x01], // invpcid rax, [rcx]
    ];
    for code in gp {
        faults(user(), code, Fault::Gp(0));
    }
    // CLAC is #UD there, and SYSRET without SCE everywhere.
    faults(user(), &[0x0f, 0x01, 0xca], Fault::Ud);
    faults(Cpu::long64(), &[0x48, 0x0f, 0x07], Fault::Ud);
    faults(Cpu::long64(), &[0x0f, 0x05], Fault::Ud);
    // RDTSC only once CR4.TSD says so.
    let mut cpu = user();
    cpu.sys.tsc = 0x1_0000_0002;
    assert_eq!(one(&mut cpu, &[0x0f, 0x31]), Ok(()));
    assert_eq!((cpu.gpr[RAX], cpu.gpr[RDX], cpu.sys.tsc), (2, 1, 0x1_0000_0003));
    cpu.cr4 |= 4;
    faults(cpu, &[0x0f, 0x31], Fault::Gp(0));
}

#[test]
fn control_and_model_specific_registers_refuse_what_is_reserved() {
    let with = |rax: u64, rcx: u64| {
        let mut cpu = Cpu::long64();
        (cpu.gpr[RAX], cpu.gpr[RCX]) = (rax, rcx);
        cpu.cr4 = 0x20;
        cpu.cr0 = 0x8000_0011;
        cpu
    };
    // CR0: PG without PE, and leaving paging from 64-bit code.
    faults(with(0x8000_0000, 0), &[0x0f, 0x22, 0xc0], Fault::Gp(0));
    faults(with(0x11, 0), &[0x0f, 0x22, 0xc0], Fault::Gp(0));
    // CR4: VME is not offered, PAE stays in long mode.
    faults(with(0x21, 0), &[0x0f, 0x22, 0xe0], Fault::Gp(0));
    faults(with(0, 0), &[0x0f, 0x22, 0xe0], Fault::Gp(0));
    // CR3 past 40 bits, CR8 past four, CR1 not at all.
    faults(with(1 << 40, 0), &[0x0f, 0x22, 0xd8], Fault::Gp(0));
    faults(with(16, 0), &[0x44, 0x0f, 0x22, 0xc0], Fault::Gp(0));
    faults(with(0, 0), &[0x0f, 0x22, 0xc8], Fault::Ud);
    // An MSR that is not there, and an LSTAR that is no address.
    faults(with(0, 0x1234), &[0x0f, 0x32], Fault::Gp(0));
    faults(with(0, 0x1234), &[0x0f, 0x30], Fault::Gp(0));
    let mut cpu = with(0, 0xc000_0082);
    cpu.gpr[RDX] = 0x8000_0000;
    faults(cpu, &[0x0f, 0x30], Fault::Gp(0));
    // LME cannot change under paging; LMA is not the program's to set.
    faults(with(0, 0xc000_0080), &[0x0f, 0x30], Fault::Gp(0));
    let mut cpu = with(0x101, 0xc000_0080);
    assert_eq!(one(&mut cpu, &[0x0f, 0x30]), Ok(()));
    assert_eq!(cpu.efer, 0x501);
}

#[test]
fn sysret_and_sysenter_check_before_they_change_anything() {
    let mut cpu = Cpu::long64();
    cpu.efer |= 1;
    cpu.gpr[RCX] = 1 << 47;
    faults(cpu, &[0x48, 0x0f, 0x07], Fault::Gp(0));
    // No SYSENTER_CS, and SYSENTER in real mode.
    faults(Cpu::prot32(), &[0x0f, 0x34], Fault::Gp(0));
    let mut cpu = Cpu::real16();
    cpu.sys.sysenter_cs = 8;
    faults(cpu, &[0x0f, 0x34], Fault::Gp(0));
}

#[test]
fn a_near_transfer_to_no_address_faults_on_itself() {
    let mut cpu = Cpu::long64();
    cpu.gpr[RAX] = 1 << 47;
    faults(cpu.clone(), &[0xff, 0xe0], Fault::Gp(0));
    faults(cpu, &[0xff, 0xd0], Fault::Gp(0));
}

#[test]
fn a_fault_nothing_handles_shuts_the_processor_down() {
    for cpu in [Cpu::real16(), Cpu::prot32(), Cpu::long64()] {
        let (mut cpu, mut ram) = machine(cpu, &[]);
        let before = cpu.clone();
        assert_eq!(deliver(&mut cpu, &mut ram, Event::Exception(Fault::Ud)), Err(Stop::Shutdown));
        assert_eq!(cpu, before);
    }
}

#[test]
fn a_real_mode_interrupt_from_outside() {
    let (mut cpu, mut ram) = machine(Cpu::real16(), &[]);
    cpu.sys.idtr.limit = 0x3ff;
    cpu.flags |= IF;
    ram.put(8 * 4, &[0x34, 0x12, 0x00, 0x20]);
    assert_eq!(deliver(&mut cpu, &mut ram, Event::Interrupt(8)), Ok(()));
    assert_eq!((cpu.seg[CS].selector, cpu.rip, cpu.flags & IF), (0x2000, 0x1234, 0));
    assert_eq!((ram.get(0x7ffa, 2), ram.get(0x7ffe, 2)), (AT, 0x202));
}

#[test]
fn sti_and_a_load_of_ss_hold_interrupts_off_for_one_instruction() {
    let mut cpu = Cpu::real16();
    for (code, holds) in [(&[0xfb][..], true), (&[0x90], false), (&[0xfb], false), (&[0x8e, 0xd0], true)] {
        assert_eq!(one(&mut cpu, code), Ok(()));
        assert_eq!(cpu.sys.inhibit, holds, "{code:02x?}");
    }
    assert_eq!(cpu.seg[SS].selector, 0);
}

/// What the processor told its memory to forget.
struct Watched(Ram, Vec<Invalidate>);

impl Memory for Watched {
    fn read(&mut self, cpu: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        self.0.read(cpu, at, size, why)
    }
    fn write(&mut self, cpu: &mut Cpu, at: u64, size: u8, value: u64, why: Access) -> Result<(), Fault> {
        self.0.write(cpu, at, size, value, why)
    }
    fn invalidate(&mut self, what: Invalidate) {
        self.1.push(what);
    }
}

#[test]
fn what_real_mode_left_in_cs_is_privilege_level_zero() {
    // mov cr0, eax sets PE under a real-mode selector with low bits set; then mov cr3, eax.
    let (mut cpu, mut ram) = machine(Cpu::real16(), &[]);
    cpu.seg[CS].selector = 0x1003;
    ram.put(AT as usize, &[0x0f, 0x22, 0xc0, 0x0f, 0x22, 0xd8]);
    cpu.gpr[RAX] = 1;
    for _ in 0..2 {
        assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Ok(()));
    }
    assert_eq!((cpu.cpl(), cpu.cr3), (0, 1));
}

#[test]
fn a_tlb_hears_of_cr3_and_invlpg() {
    // mov cr3, rax; invlpg [rbx]; then CR3 again with PCIDs and the bit that keeps them.
    let (mut cpu, ram) = machine(Cpu::long64(), &[0x0f, 0x22, 0xd8, 0x0f, 0x01, 0x3b, 0x0f, 0x22, 0xd9]);
    let mut mem = Watched(ram, Vec::new());
    cpu.gpr[RAX] = 0x2000;
    cpu.gpr[RBX] = 0x7123;
    cpu.gpr[RCX] = 1 << 63 | 0x3001;
    for _ in 0..2 {
        assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Ok(()));
    }
    cpu.cr4 |= 1 << 17;
    assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Ok(()));
    assert_eq!(cpu.cr3, 0x3001);
    assert_eq!(mem.1, [Invalidate::Context { pcid: 0 }, Invalidate::Page { linear: 0x7123, pcid: 0 }]);
}

#[test]
fn invpcid_reads_its_descriptor_and_says_what_to_forget() {
    // invpcid rax, [rbx]
    let (mut cpu, ram) = machine(Cpu::long64(), &[0x66, 0x0f, 0x38, 0x82, 0x03]);
    let mut mem = Watched(ram, Vec::new());
    mem.0.put(0x2000, &5u64.to_le_bytes());
    mem.0.put(0x2008, &0x7123u64.to_le_bytes());
    (cpu.gpr[RBX], cpu.cr4) = (0x2000, 1 << 17);
    for kind in 0..4 {
        (cpu.rip, cpu.gpr[RAX]) = (AT, kind);
        assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Ok(()), "{kind}");
    }
    (cpu.rip, cpu.gpr[RAX]) = (AT, 4);
    assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Err(Stop::Fault(Fault::Gp(0))));
    let want = [
        Invalidate::Address { linear: 0x7123, pcid: 5 },
        Invalidate::Context { pcid: 5 },
        Invalidate::All,
        Invalidate::AllButGlobal,
    ];
    assert_eq!(mem.1, want);
}

#[test]
fn cpuid_says_x86_64_v2_and_no_more() {
    let ask = |leaf: u64| {
        let mut cpu = Cpu::long64();
        cpu.gpr[RAX] = leaf;
        assert_eq!(one(&mut cpu, &[0x0f, 0xa2]), Ok(()));
        [cpu.gpr[RAX], cpu.gpr[RBX], cpu.gpr[RCX], cpu.gpr[RDX]]
    };
    let has = |v: u64, bit: u64| v >> bit & 1 == 1;
    let [a, _, c, d] = ask(1);
    // Family 6 is in bits 8 to 11; Linux read 0x60100 as family 1. A model under 3 would say there is no SYSENTER.
    assert_eq!(a, 0x630);
    // SSE3, SSSE3, CMPXCHG16B, SSE4.1, SSE4.2, POPCNT; CX8, CMOV, FXSR, SSE, SSE2.
    assert!([0, 9, 13, 19, 20, 23].iter().all(|&b| has(c, b)), "{c:x}");
    assert!([8, 15, 24, 25, 26].iter().all(|&b| has(d, b)), "{d:x}");
    // No XSAVE, AVX or FMA, and no APIC until a machine has one.
    assert!(![12, 26, 27, 28].iter().any(|&b| has(c, b)), "{c:x}");
    assert!(!has(d, 9));
    let [_, _, c, d] = ask(0x8000_0001);
    assert!(has(c, 0) && [11, 20, 26, 29].iter().all(|&b| has(d, b)), "{c:x} {d:x}");
    // A leaf past the last answers as the last basic one.
    assert_eq!(ask(0x1234), ask(7));
}

/// A GDT at 0x2000 with one descriptor of each kind, for the instructions that only ask.
fn described() -> (Cpu, Ram) {
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[]);
    for (n, d) in [(1, 0x00cf_9a00_0000_ffffu64), (2, 0x0040_f200_0000_0123), (3, 0x0000_1200_0000_ffff)] {
        ram.put(0x2000 + 8 * n, &d.to_le_bytes());
    }
    cpu.sys.gdtr.base = 0x2000;
    cpu.sys.gdtr.limit = 31;
    (cpu, ram)
}

#[test]
fn asking_about_a_selector() {
    let ask = |code: &[u8], selector: u64, level: u16| {
        let (mut cpu, mut ram) = described();
        ram.put(AT as usize, code);
        cpu.seg[CS].selector = level;
        cpu.gpr[RBX] = selector;
        cpu.gpr[RAX] = 0xdead;
        assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Ok(()));
        (cpu.flags & ZF != 0, cpu.gpr[RAX])
    };
    let (lar, lsl) = (&[0x0f, 0x02, 0xc3][..], &[0x0f, 0x03, 0xc3][..]);
    // Bits 16 to 19, which are the limit's and which Intel leaves undefined, read as zero.
    assert_eq!(ask(lar, 0x08, 0), (true, 0x00c0_9a00));
    assert_eq!(ask(lsl, 0x10, 0), (true, 0x123));
    assert_eq!(ask(lsl, 0x08, 0), (true, 0xffff_ffff));
    // Ring 0's code from ring 3, a selector past the table and the null one.
    for (selector, level) in [(0x08, 3), (0x20, 0), (0, 0)] {
        assert_eq!(ask(lar, selector, level), (false, 0xdead), "{selector:x}");
    }
    // VERR and VERW on BX: code is read and not written, data here is both.
    assert!(ask(&[0x0f, 0x00, 0xe3], 0x08, 0).0 && !ask(&[0x0f, 0x00, 0xeb], 0x08, 0).0);
    assert!(ask(&[0x0f, 0x00, 0xeb], 0x13, 3).0);
    // A not-present segment loads into no data register.
    let (mut cpu, mut ram) = described();
    ram.put(AT as usize, &[0x8e, 0xd8]);
    cpu.gpr[RAX] = 0x18;
    assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Err(Stop::Fault(Fault::Np(0x18))));
}

#[test]
fn arpl_raises_a_selector_to_the_caller_level() {
    let mut cpu = Cpu::prot32();
    (cpu.gpr[RAX], cpu.gpr[RBX]) = (0x20, 0x13);
    assert_eq!(one(&mut cpu, &[0x63, 0xd8]), Ok(()));
    assert_eq!((cpu.gpr[RAX], cpu.flags & ZF), (0x23, ZF));
}

#[test]
fn the_tss_bitmap_opens_single_ports_to_ring_three() {
    let in_from = |port: u8| {
        let (mut cpu, mut ram) = machine(Cpu::prot32(), &[0xe4, port]);
        cpu.seg[CS].selector = 3;
        cpu.sys.tr.base = 0x3000;
        cpu.sys.tr.limit = 0x68 + 16;
        cpu.sys.tr.attr = 0x8b;
        // The bitmap begins at 0x68 and refuses port 0x61 alone.
        ram.put(0x3066, &0x68u16.to_le_bytes());
        ram.put(0x3068 + 0x0c, &[2]);
        step(&mut cpu, &mut ram, &mut NoPorts)
    };
    assert_eq!(in_from(0x60), Ok(()));
    assert_eq!(in_from(0x61), Err(Stop::Fault(Fault::Gp(0))));
    // Past the end of the TSS every port is refused.
    assert_eq!(in_from(0x90), Err(Stop::Fault(Fault::Gp(0))));
}

#[test]
fn a_system_operand_stays_inside_its_segment() {
    // lgdt [0x1ffe], sgdt [0x1ffe] and lcall [0x1ffe], all past a limit of 0x1fff.
    for code in [[0x0f, 0x01, 0x15], [0x0f, 0x01, 0x05], [0xff, 0x1d, 0x00]] {
        let mut bytes = code[..if code[0] == 0xff { 2 } else { 3 }].to_vec();
        bytes.extend(0x1ffeu32.to_le_bytes());
        let mut cpu = Cpu::prot32();
        cpu.seg[DS].limit = 0x1fff;
        faults(cpu, &bytes, Fault::Gp(0));
    }
}

#[test]
fn a_null_data_segment_holds_nothing() {
    // mov ds, ax with a null selector, then mov eax, [0].
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[0x8e, 0xd8, 0xa1, 0, 0, 0, 0]);
    assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Ok(()));
    assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Err(Stop::Fault(Fault::Gp(0))));
}

#[test]
fn a_far_call_stays_inside_the_stack_segment() {
    // lcall 0:0 in real mode, with the stack at 0x8000 and a limit of 0xfff.
    let mut cpu = Cpu::real16();
    cpu.seg[SS].limit = 0xfff;
    faults(cpu, &[0x9a, 0, 0, 0, 0], Fault::Ss(0));
}

#[test]
fn a_return_to_ring_three_keeps_the_base_under_a_null_fs() {
    let (mut cpu, mut ram) = machine(Cpu::long64(), &[0x48, 0xcf]);
    for (n, d) in [(1, 0x00af_fa00_0000_ffffu64), (2, 0x00cf_f200_0000_ffff)] {
        ram.put(0x2000 + 8 * n, &d.to_le_bytes());
    }
    cpu.sys.gdtr.base = 0x2000;
    cpu.sys.gdtr.limit = 23;
    for (n, v) in [0x1100u64, 0x0b, 2, 0x7000, 0x13].iter().enumerate() {
        ram.put(0x8000 + 8 * n, &v.to_le_bytes());
    }
    for n in [FS, GS] {
        cpu.seg[n] = Segment { base: 0x5000, attr: 1 << 16, ..Segment::default() };
    }
    assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Ok(()));
    assert_eq!((cpu.cpl(), cpu.seg[FS].base, cpu.seg[GS].base), (3, 0x5000, 0x5000));
}

#[test]
fn an_inner_stack_without_room_is_named_in_the_stack_fault() {
    // int 0x20, and lcall 0x33:0 through a call gate, from ring 3 to a stack that ends at 0xfff.
    for code in [&[0xcd, 0x20][..], &[0x9a, 0, 0, 0, 0, 0x33, 0]] {
        let (mut cpu, mut ram) = machine(Cpu::prot32(), code);
        let table = [(1, 0x00cf_9a00_0000_ffffu64), (5, 0x0040_9200_0000_0fff), (6, 0x0000_ec00_0008_1000)];
        for (n, d) in table {
            ram.put(0x2000 + 8 * n, &d.to_le_bytes());
        }
        ram.put(0x4000 + 8 * 0x20, &0x0000_ee00_0008_1000u64.to_le_bytes());
        ram.put(0x3004, &0x5000u32.to_le_bytes());
        ram.put(0x3008, &0x28u16.to_le_bytes());
        (cpu.sys.gdtr.base, cpu.sys.gdtr.limit) = (0x2000, 55);
        (cpu.sys.idtr.base, cpu.sys.idtr.limit) = (0x4000, 0x7ff);
        (cpu.sys.tr.base, cpu.sys.tr.limit, cpu.sys.tr.attr) = (0x3000, 0x67, 0x8b);
        cpu.seg[CS].selector = 0x1b;
        assert_eq!(step(&mut cpu, &mut ram, &mut NoPorts), Err(Stop::Fault(Fault::Ss(0x28))), "{code:02x?}");
    }
}

#[test]
fn a_gate_past_its_code_segment_during_an_interrupt_says_it_came_from_outside() {
    let (mut cpu, mut ram) = machine(Cpu::prot32(), &[]);
    for (n, d) in [(1, 0x00cf_9a00_0000_ffffu64), (2, 0x0040_9a00_0000_00ff)] {
        ram.put(0x2000 + 8 * n, &d.to_le_bytes());
    }
    ram.put(0x4000 + 8 * 13, &0x0000_8e00_0008_1000u64.to_le_bytes());
    ram.put(0x4000 + 8 * 0x20, &0x0000_8e00_0010_1234u64.to_le_bytes());
    (cpu.sys.gdtr.base, cpu.sys.gdtr.limit) = (0x2000, 23);
    (cpu.sys.idtr.base, cpu.sys.idtr.limit) = (0x4000, 0x7ff);
    assert_eq!(deliver(&mut cpu, &mut ram, Event::Interrupt(0x20)), Ok(()));
    // #GP's handler, with EXT in the error code on top of its stack.
    assert_eq!((cpu.rip, ram.get(cpu.gpr[4], 4)), (0x1000, 1));
}

#[test]
fn long_mode_does_not_start_in_a_segment_with_l_set() {
    let mut cpu = Cpu::prot32();
    (cpu.cr4, cpu.efer, cpu.gpr[RAX]) = (1 << 5, 1 << 8, 0x8000_0011);
    // As a far jump outside long mode leaves it: the bit kept, the mode not 64-bit.
    cpu.seg[CS].attr |= 1 << 13;
    faults(cpu, &[0x0f, 0x22, 0xc0], Fault::Gp(0));
}

#[test]
fn an_instruction_the_processor_does_not_have_is_undefined() {
    let none = [
        &[0x0f, 0x01, 0xd0][..], // xgetbv
        &[0x0f, 0x01, 0xc1],     // vmcall
        &[0x0f, 0x01, 0xc8],     // monitor
        &[0x0f, 0x01, 0x28],     // group 7, /5 with memory
        &[0x0f, 0x00, 0xf0],     // group 6, /6
    ];
    for code in none {
        faults(Cpu::long64(), code, Fault::Ud);
    }
    // swapgs outside 64-bit code.
    faults(Cpu::prot32(), &[0x0f, 0x01, 0xf8], Fault::Ud);
}

/// Random system instructions and events on random tables: an answer, and never a panic.
#[test]
fn random_system_state_never_panics() {
    struct Noise(u64);
    impl Noise {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        /// Often all ones or a small number, so that descriptors pass their checks now and then.
        fn value(&mut self) -> u64 {
            match self.next() % 4 {
                0 => self.next() % 64,
                1 => self.next() | 0x00af_9a00_0000_ffff,
                2 => self.next() | 0x0000_8e00_0008_0000,
                _ => self.next(),
            }
        }
    }
    struct Anything<'a>(Noise, &'a [u8], u64);
    impl Memory for Anything<'_> {
        fn read(&mut self, _: &mut Cpu, at: u64, _: u8, why: Access) -> Result<u64, Fault> {
            if why == Access::Fetch {
                return Ok(self.1[(at.wrapping_sub(self.2) % self.1.len() as u64) as usize].into());
            }
            if self.0.next().is_multiple_of(32) {
                return Err(Fault::Pf { addr: at, code: 0 });
            }
            Ok(self.0.value())
        }
        fn write(&mut self, _: &mut Cpu, at: u64, _: u8, _: u64, _: Access) -> Result<(), Fault> {
            if self.0.next().is_multiple_of(32) {
                return Err(Fault::Pf { addr: at, code: 2 });
            }
            Ok(())
        }
    }
    let codes: [&[u8]; 16] = [
        &[0x9a, 8, 0, 0, 0, 8, 0],
        &[0xea, 8, 0, 0, 0, 8, 0],
        &[0xff, 0x18],
        &[0xcb],
        &[0xcf],
        &[0x48, 0xcf],
        &[0xcd, 0x21],
        &[0xcc],
        &[0x8e, 0xd0],
        &[0x0f, 0x22, 0xc0],
        &[0x0f, 0x00, 0xd8],
        &[0x0f, 0x00, 0xd0],
        &[0x0f, 0x30],
        &[0x48, 0x0f, 0x07],
        &[0x0f, 0x35],
        &[0xe4, 0x60],
    ];
    let mut r = Noise(0x5eed_0bad_1234_5678);
    for i in 0..300_000 {
        let mut cpu = [Cpu::long64(), Cpu::prot32(), Cpu::real16()][i % 3].clone();
        for g in &mut cpu.gpr {
            *g = r.value();
        }
        cpu.flags = r.next();
        cpu.efer |= r.next() & 1;
        cpu.cr4 = r.next();
        for s in &mut cpu.seg {
            (s.base, s.selector, s.attr) = (r.value(), r.next() as u16, r.next() as u32);
        }
        for t in [&mut cpu.sys.gdtr, &mut cpu.sys.idtr] {
            (t.base, t.limit) = (r.value(), r.value() as u16 | 0xff);
        }
        for s in [&mut cpu.sys.ldtr, &mut cpu.sys.tr] {
            (s.base, s.limit, s.attr) = (r.value(), r.value() as u32, r.next() as u32);
        }
        cpu.sys.sysenter_cs = r.value();
        cpu.rip = r.next() >> (r.next() % 64);
        if i % 3 != 0 {
            cpu.rip &= u64::from(u32::MAX);
        }
        let start = if i % 3 == 0 { cpu.rip } else { cpu.seg[CS].base.wrapping_add(cpu.rip) & u64::from(u32::MAX) };
        let mut mem = Anything(Noise(r.next() | 1), codes[(r.next() % 16) as usize], start);
        let _ = step(&mut cpu, &mut mem, &mut NoPorts);
        let event = match r.next() % 3 {
            0 => Event::Interrupt(r.next() as u8),
            1 => Event::Exception(Fault::Pf { addr: r.next(), code: 0 }),
            _ => Event::Nmi,
        };
        let _ = deliver(&mut cpu, &mut mem, event);
    }
}
