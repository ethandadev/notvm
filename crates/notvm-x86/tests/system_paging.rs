//! The system instructions and event delivery with paging under them: what `mmu.rs` is told when
//! the program turns it on, and whose rights each access of a delivery has.

use notvm_x86::state::{CS, RAX, RCX, RDX, RSP, SS};
use notvm_x86::{deliver, step, Cpu, Event, Fault, Mmu, Mode, Physical, Ports, Stop};

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

struct Ram(Vec<u8>);

impl Ram {
    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn quads(&mut self, at: usize, values: &[u64]) {
        for (i, v) in values.iter().enumerate() {
            self.put(at + 8 * i, &v.to_le_bytes());
        }
    }
}

impl Physical for Ram {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        let mut v = [0; 8];
        v[..usize::from(size)].copy_from_slice(&self.0[at as usize..][..usize::from(size)]);
        u64::from_le_bytes(v)
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        self.put(at as usize, &value.to_le_bytes()[..usize::from(size)]);
    }
}

const PML4: usize = 0x1000;
const PDPT: usize = 0x2000;
const PD: usize = 0x3000;
const PT: usize = 0x4000;
const GDT: usize = 0x5000;
const IDT: usize = 0x6000;
const TSS: usize = 0x7000;
const CODE: u64 = 0x8000;
const HANDLER: u64 = 0x9000;
/// The two pages ring 3 may reach: its code, and its stack below 0xc000.
const USER: u64 = 0xa000;
const RSP0: u64 = 0xd000;

/// The first 2 MiB mapped onto itself, page by page; only the user's pages are open to ring 3.
fn memory() -> Mmu<Ram> {
    let mut ram = Ram(vec![0; 0x1_0000]);
    ram.quads(PML4, &[PDPT as u64 | 7]);
    ram.quads(PDPT, &[PD as u64 | 7]);
    ram.quads(PD, &[PT as u64 | 7]);
    for page in 0..16 {
        let user = if page == 0xa || page == 0xb { 4 } else { 0 };
        ram.quads(PT + 8 * page, &[(page as u64) << 12 | 3 | user]);
    }
    // 08 64-bit code, 10 data, 18 and 20 the same for ring 3, 28 the TSS.
    ram.quads(GDT, &[0, 0x00af_9a00_0000_ffff, 0x00cf_9200_0000_ffff, 0x00af_fa00_0000_ffff, 0x00cf_f200_0000_ffff]);
    // #PF, an interrupt gate to 08:HANDLER.
    ram.quads(IDT + 14 * 16, &[0x0000_8e00_0008_0000 | HANDLER, 0]);
    ram.quads(TSS + 4, &[RSP0]);
    Mmu::new(ram)
}

/// 32-bit protected mode before paging, with the tables' registers loaded.
fn before_paging() -> Cpu {
    let mut cpu = Cpu::prot32();
    cpu.sys.gdtr.base = GDT as u64;
    cpu.sys.gdtr.limit = 39;
    cpu.sys.idtr.base = IDT as u64;
    cpu.sys.idtr.limit = 0xfff;
    cpu.sys.tr.base = TSS as u64;
    cpu.sys.tr.limit = 0x67;
    cpu.rip = CODE;
    cpu
}

fn run(cpu: &mut Cpu, mem: &mut Mmu<Ram>, instructions: usize) {
    for _ in 0..instructions {
        assert_eq!(step(cpu, mem, &mut NoPorts), Ok(()), "at {:#x}", cpu.rip);
    }
}

#[test]
fn a_program_turns_long_mode_on_and_takes_a_page_fault_from_ring_three() {
    let (mut cpu, mut mem) = (before_paging(), memory());
    // mov cr4, eax; mov cr3, ebx; wrmsr; mov cr0, esi; jmp 08:CODE+0x100
    mem.physical.put(CODE as usize, &[0x0f, 0x22, 0xe0, 0x0f, 0x22, 0xdb, 0x0f, 0x30, 0x0f, 0x22, 0xc6]);
    mem.physical.put(CODE as usize + 11, &[0xea, 0x00, 0x81, 0x00, 0x00, 0x08, 0x00]);
    // iretq to ring 3.
    mem.physical.put(CODE as usize + 0x100, &[0x48, 0xcf]);
    // mov rax, [rcx]
    mem.physical.put(USER as usize, &[0x48, 0x8b, 0x01]);

    (cpu.gpr[RAX], cpu.gpr[3]) = (0x20, PML4 as u64);
    run(&mut cpu, &mut mem, 2);
    (cpu.gpr[RCX], cpu.gpr[RAX], cpu.gpr[RDX], cpu.gpr[6]) = (0xc000_0080, 0x100, 0, 0x8000_0011);
    run(&mut cpu, &mut mem, 3);
    assert_eq!((cpu.mode(), cpu.efer & 0x500), (Mode::Long64, 0x500));

    cpu.gpr[RSP] = 0x8f00;
    mem.physical.quads(0x8f00, &[USER, 0x1b, 2, 0xc000, 0x23]);
    run(&mut cpu, &mut mem, 1);
    assert_eq!((cpu.rip, cpu.cpl()), (USER, 3));

    cpu.gpr[RCX] = CODE;
    let fault = Fault::Pf { addr: CODE, code: 5 };
    assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Err(Stop::Fault(fault)));
    assert_eq!(deliver(&mut cpu, &mut mem, Event::Exception(fault)), Ok(()));
    // The gate, the TSS and the new stack are all the supervisor's alone.
    assert_eq!((cpu.cpl(), cpu.rip, cpu.cr2), (0, HANDLER, CODE));
    assert_eq!((cpu.gpr[RSP], cpu.seg[CS].selector, cpu.seg[SS].selector), (RSP0 - 48, 0x08, 0));
    let frame: Vec<u64> = (0..6).map(|i| mem.physical.read(cpu.gpr[RSP] + 8 * i, 8)).collect();
    assert_eq!(frame, [5, USER, 0x1b, 0x1_0002, 0xc000, 0x23]);
}

#[test]
fn bad_page_directory_pointers_stop_paging_from_starting() {
    let (mut cpu, mut mem) = (before_paging(), memory());
    // mov cr0, esi under PAE, with a reserved bit in the first pointer.
    mem.physical.put(CODE as usize, &[0x0f, 0x22, 0xc6]);
    mem.physical.quads(PDPT, &[PD as u64 | 3]);
    (cpu.cr4, cpu.cr3, cpu.gpr[6]) = (0x20, PDPT as u64, 0x8000_0011);
    let before = cpu.clone();
    assert_eq!(step(&mut cpu, &mut mem, &mut NoPorts), Err(Stop::Fault(Fault::Gp(0))));
    assert_eq!(cpu, before);
}
