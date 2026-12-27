# x86-64 machines: the plan

How notvm will run operating systems made for ordinary PCs, with a translator of our own. Written 25 December 2026.
Built so far: X0, the interpreter; X1, a small Linux to its login ([what it measured](#x1-as-measured)); and of X2 the
first half, translated code in a process of the Mac ([what it measured](#x2-first-half-as-measured), [and once faster](#x2-first-half-made-faster)). The numbers marked *measured* came from small throwaway programs on an M3 Max with macOS
26.6.2, with other work running on the Mac: best of several runs, good to about 10%, less for the largest memory tests.
Those marked *estimate* are judgement.

This is about whole PCs. One x86 Linux program in an arm64 machine is [x86-programs.md](x86-programs.md).

## The decision

1. **Translated code runs inside a small arm64 virtual machine of our own**, not in the notvm process. The PC's page
   tables become arm64 stage 1 tables, so a guest load is one arm64 load.
2. **Memory order comes from Apple's TSO mode**, `ACTLR_EL1.EnTSO`, which Hypervisor.framework offers since macOS 15.
3. **An interpreter comes first and stays.** It is the reference the translator is compared with, and it runs what is
   rare.
4. **x86-64 first, with room for others.** The decoder is apart from a small shared intermediate form and the arm64
   back end, and knows 16-bit and 32-bit code from the start, since a PC starts through both.

**What to promise: hot integer code at 65 to 75% of native, everyday programs at 35 to 55%, work that lives in the
kernel at 15 to 35%** (the last two are estimates). Good for a server, tools and a light desktop; not for games or a heavy browser.

## Where translated code runs

| Cost, measured | (a) In the process, software TLB | (b) In our own VM |
|---|---|---|
| Load or store, page known | 7 extra instructions | none; 1.54 ns in cache, same as the Mac; about 10% slower at 4 MiB and 30% at 32 MiB, as 4 KiB pages miss the TLB more |
| Seven kernels against native (below) | 1.80 times the time, not ordered; 1.95 ordered | 1.32, ordered |
| Page not known yet (walk the x86 tables, fill) | **6 ns** | 250 to 300 ns (fault to EL1 and back) |
| Device access | **10 ns** | 1,020 ns for an empty exit, 1,170 ns with a device behind it |
| Write to a page that holds translated code | 5.6 us by `mprotect` and a signal; far less if the software TLB marks the page | 0.9 to 1.0 us for the fault, opening and closing the page |
| Making 256 changed bytes of code runnable | 150 ns with the `MAP_JIT` switch | 140 to 180 ns |
| Into the runtime and back | a call | 32 ns; 50 ns with a change of address space |
| x86's 4 KiB pages | in software only: the Mac's own are 16 KiB | real 4 KiB pages |
| Memory order | no public switch found in the SDK | TSO mode |
| A bug in the translator | is in notvm's process | is held in the VM |

(b) wins because memory accesses are far more common than faults. The two meet at about **1.7 million page fills a
second**: 0.63 s saved for every 1.32 s of running, at 0.28 us each. Above that, (a) would be faster. The design keeps fills down:

- The shadow tables are used as x86 uses its TLB. They are filled on a fault and dropped on `INVLPG` or a CR3 write, so
  the guest's tables need no watching.
- CPUID offers PCID and global pages, so Linux keeps its entries across a context switch. Each PCID gets its own ASID.
- A fill also brings in neighbours that the x86 tables already allow and mark as accessed.

(b) is slower at devices, so the busy ones never leave the VM: the local APIC, the clock (`RDTSC` reads the arm64
counter) and interrupts between processors live in the runtime. NVMe and network doorbells cost one exit each, as now.

The same shape was published as Captive (Spink, Wagstaff and Franke, "A Retargetable System-Level DBT Hypervisor",
USENIX ATC 2019), which reports 2.21 times QEMU's speed on SPEC integer programs, for arm64 on x86. We use the idea and none of its code.

### The address space

arm64 gives 48 bits below and 48 above; x86-64 uses 47 of each. Both x86 halves go in unchanged, and the runtime,
its tables and the code cache live in the gap that no valid x86 address reaches. An invalid address must raise #GP: in the
gap, data is closed to EL0 and code is execute-only, so it faults and the runtime sorts it out (to be proved early in X2).

- Translated code of ring 0 **and** ring 3 runs at EL0, our runtime at EL1. The rings differ in their table root.
- Stage 2 is an ordinary `hv_vm_map` of guest RAM. 4 KiB or 16 KiB there made no difference we could measure.
- Accessed and dirty bits are software's work: a page is mapped read-only until its first write.
- Each virtual CPU has its own shadow tables. An x86 guest sends its own shootdowns, so sharing would gain nothing.

### Where the translator itself runs

In the notvm process at first, writing into memory the VM shares. A missing block costs one exit, about 1 us, small
beside translating it, and the translator stays ordinary Rust that tests and debuggers can reach. It is `no_std`, so it can
move inside the VM if X2 shows those exits matter.

## Memory order

Two virtual CPUs, 5 million rounds each. "Message passing" is what x86 forbids; "store buffering" is what it allows.

| Measured | High priority | Background priority (by its speed, the efficiency cores) |
|---|---|---|
| Message passing broken, TSO off | 199,093 and 294,991 | 13,340 |
| Message passing broken, **TSO on** | **0** and **0** | **0** |
| Message passing broken, `STLR`/`LDAPR` | 0 and 0 | 0 |
| Store buffering seen, TSO on | 545,644 and 628,483 | 33,818 |

So the bit does what the header says: x86 order and no stricter. Its cost on the kernels was below what we could measure.
Ordered instructions cost 6% on the same kernels and have a worse fault: **they trap when an access crosses a
16-byte line**, which plain ones do not. One kernel died of exactly that, so using them needs a repair path.

- `MFENCE` and `LOCK` need full barriers in TSO mode too. By Arm's manual a locked access across 16 bytes traps
  as `STLR` does (not tried): the runtime stops the other processors and does it by hand.
- notvm's devices run outside the VM, weakly ordered. PC drivers use plain stores where arm64 drivers use barriers, so
  devices must read a ring's index with acquire. That review is part of X3.
- The header allows no other bit of `ACTLR_EL1`, and setting them all is refused. Rosetta's other helpers are not ours to use.

## Speed

Seven small C kernels (sieve, heap sort, CRC-32, SHA-256, a small compressor, recursive Fibonacci, quicksort) were
compiled for x86-64 by clang. A script turned them into arm64 one block at a time, as a simple translator would,
with checked returns and an interrupt poll at every backward jump. All gave the native result. Time against the same C compiled for arm64:

| | sieve | heap | crc | sha | lz | fib | qsort | mean | speed |
|---|---|---|---|---|---|---|---|---|---|
| **In the VM, TSO on, lazy flags** | 1.16 | 1.98 | 1.08 | 1.41 | 1.24 | 1.43 | 1.12 | **1.32** | **76%** |
| In the process, plain, lazy flags | 1.13 | 1.99 | 1.08 | 1.32 | 1.23 | 1.39 | 1.13 | 1.30 | 77% |
| The same, every flag kept | 1.56 | 2.22 | 1.36 | 1.80 | 2.01 | 1.45 | 1.14 | 1.61 | 62% |
| `STLR`/`LDAPR`, lazy flags | 1.20 | 2.11 | 1.23 | 1.45 | trap | 1.40 | 1.11 | 1.38 | 72% |
| Software TLB, lazy flags | 1.67 | 3.33 | 1.26 | 1.90 | 1.74 | 1.97 | 1.33 | 1.80 | 56% |
| Software TLB, ordered, lazy flags | 1.83 | 3.35 | 1.39 | 2.09 | trap | 2.18 | 1.42 | 1.95 | 51% |
| Rosetta 2, for scale | 1.02 | 1.84 | 1.08 | 1.42 | 1.18 | 0.91 | 1.05 | 1.18 | 84% |

**These flatter us.** The kernels are small, hot, integer only and take no faults, and the script saw a whole function
at once when it dropped flags. Real programs add cold code, indirect jumps, page faults and system calls. Hence:

| Work | Fraction of native | Why |
|---|---|---|
| Hot integer loops | 65 to 75% | measured, less a little |
| Compilers, databases, scripts | 35 to 55% (estimate) | cold code, indirect jumps, faults |
| Scalar and 128-bit SSE | 40 to 70% (estimate) | mostly one instruction for one |
| Kernel-heavy work, many small processes | 15 to 35% (estimate) | page fills, ring changes, new code |
| x87 80-bit | under 15% | an add and a multiply: 19.6 ns in software against 2.7 ns for 64-bit (measured) |
| Starting a system | several times longer than an arm64 machine (estimate) | nearly all code is new |

## Flags and floating point

- **Flags.** Keeping all six after every instruction costs 24% (1.61 against 1.30). So the translator drops what the next
  instructions overwrite, looks ahead into both successors of a branch, and leaves the rest in arm64's NZCV. x86's carry after a
  subtraction is arm64's inverted: the block records which kind it holds (`CFINV` where they must meet). PF and
  AF, which arm64 lacks, are computed from the last result and operands only when read. At a fault, a side table for the
  host address says how to rebuild RIP and the flags.
- **SSE.** Rounding modes map one to one. With `FPCR.AH` and `FPCR.NEP` set (FEAT_AFP, present on this M3) a virtual
  CPU gave x86's answers for the sign of 0/0 and for `MINSD` with a NaN in either place, with nothing added.
  Older chips may lack it: check at start and take a slower path. `CVTTSD2SI` out of range needs three more
  instructions, too little to measure (0.40 against 0.38 ns).
- **`RCPPS` and `RSQRTPS`** give approximations that differ between makers. We choose one table and test against it.
- **x87** is done in integer software, 80 bits, exactly. Rosetta took 47.5 ns for the pair that our sketch does in
  19.6, but the sketch leaves out NaNs, denormals and exception bits. The option of 64-bit arithmetic for speed is not offered: it gives wrong answers.
- **AVX is not offered at first.** CPUID says SSE4.2 and POPCNT (x86-64-v2). Systems that insist on v3 wait: AVX2 needs
  two arm64 registers for each of its sixteen, which is all 32.

## Correctness

The interpreter is written for clarity, straight from the Intel and AMD manuals. Every instruction is tested twice:
interpreter against a reference, then translator against interpreter, on random and edge inputs.

| Reference | Covers | Limits |
|---|---|---|
| **Rosetta 2** (installed, checked) | 64-bit user code. It set flags, ran and read flags in 10.5 ns, so 100 million cases take a second | It is a translator, not silicon. No 16- or 32-bit segments (`i386_set_ldt` is refused), no ring 0 |
| **A real x86 processor in CI** (to be tried in X0) | the same test programs on a hosted x86-64 Linux runner; ring 0 too if it has `/dev/kvm` | not tried; which processor it is varies |
| SingleStepTests 80286 (MIT) | 16-bit real mode, recorded from the chip | an older processor |
| Berkeley TestFloat | x87 and SSE arithmetic | arithmetic only |
| LLVM's disassembler (in Xcode, checked) | instruction lengths and names in 16, 32 and 64-bit | not behaviour |
| The systems themselves | everything together | finds that something is wrong, not what |

Rosetta was right on what we probed: AF and PF, `INC` keeping CF, a shift by zero keeping all flags, x87's 53-bit and
24-bit precision, `MXCSR` rounding, #DE. AVX2 has to be asked for (`ROSETTA_ADVERTISE_AVX=1`). Apple
[keeps Rosetta whole only through macOS 27](https://support.apple.com/en-ae/102527), so **results are recorded to files in X0**, and later tests need only the files.
Flags the manuals call undefined are masked, and listed where a real system turns out to rely on them.

Later, a **lockstep mode** runs a machine on both engines and stops at the first block whose registers or written memory differ.

## The PC around it

| Part | Today | For the PC |
|---|---|---|
| PCIe ECAM, NVMe, xHCI, HD Audio, e1000, virtio-gpu, shares | work with arm64 guests | reused. Message interrupts already leave through a closure |
| Line interrupts | NVMe, e1000 and PL011 call the GIC by name | pass the line in, as `with_irq` does for xHCI and virtio-gpu |
| RAM | two banks (`GuestRam::with_low`) | the same, at 0 and at 4 GiB |
| `Bus` | memory only | a second one for I/O ports; PCI ports `CF8`/`CFC` |
| Writes by devices | into RAM directly | must also drop code translated from that page; users of `host_ptr` are to be audited |
| ACPI, SMBIOS | our tables; arm64 MADT, GTDT and DSDT | new MADT, FADT and DSDT; the rest reused |
| Screen | framebuffer, GOP driver, virtio-gpu 2D and 3D | reused; the 3D protocol does not depend on the guest's processor |
| Firmware | our EDK2 platform, AARCH64 | a second platform for X64, sharing our drivers |
| Suspend, snapshots | saves arm64 processor state | saves x86 state; translations are thrown away |
| **Missing** | | local APIC and x2APIC, I/O APIC, 16550 serial port, CMOS clock, ACPI timer and power port, CPUID and MSRs. For Windows and old systems: HPET, PIT, PIC, PS/2 |

**The first guest** is a small x86-64 Linux, kernel and initramfs loaded straight at its 64-bit entry, one processor,
serial console. It needs the processor, a local APIC and timer, an I/O APIC, the 16550, CPUID and ACPI tables; no firmware, disk or 16-bit code.

## Pieces

```
crates/notvm-x86      no_std. state.rs, insn.rs, decode/, flags.rs, mmu.rs, interp/, f80.rs, cpuid.rs
crates/notvm-xlate    no_std. ir.rs, x86/ (instructions to IR), arm64/ (assembler, registers, back end), cache.rs
crates/notvm-native   translated code run in a process of the Mac: a test bench, not where a PC will run
crates/notvm-xrt      the runtime at EL1: vectors, shadow tables, faults, local APIC. Built apart for bare arm64
crates/notvm-pc       I/O APIC, 16550, CMOS, ACPI ports, port bus, tables, Linux loader, the machine's run loop
tests/x86/            reference programs, recorded results, small test kernels
firmware/NotvmPc.dsc  the X64 platform (X3)
```

- Registers: the 16 x86 registers in x0 to x15, XMM in v0 to v15, the rest for temporaries, flags and pointers.
- Blocks are found by physical address, mode and privilege, and jump straight to each other. Returns use arm64's own
  prediction with the target checked, as in the measured kernels.
- The host raises an interrupt by setting a bit in shared memory. Running code sees it at its next backward jump; a
  processor in `HLT` waits in the host. The poll is in the numbers above.
- notvm-xrt needs Rust's `aarch64-unknown-none` target, which is not installed here: one `rustup target add`, for the owner to allow.

**The shared form, and whether it costs speed.** It should not cost running speed (not measured: the kernels were translated without one)
if four things stay visible in it: guest registers pinned to arm64 registers, flags as separate optional results, a
memory order on every access, and an escape for operations only one processor has. It does cost translating time. If X2
finds it slower than direct translation by more than 5%, x86 goes around it.

## Milestones

These are the release plan's X0 to X4 under the same names, with three changes: speed gates, firmware moved
into X3 (an ordinary installer cannot start without it), and SSE and x87 done in X0.

| Step | Works when | Measured by |
|---|---|---|
| **X0** Instructions | the interpreter passes every recorded result, in all three modes | cases passed for each instruction; none skipped silently |
| **X1** A login, interpreted | a small x86-64 Linux reaches a login on the serial port, one processor | time to login; test kernels for paging, faults and interrupts pass |
| **X2** The same, translated. **The gate** | that start in the VM of our own; lockstep over the whole start finds no difference | the seven kernels in the guest at **50% of native or better**; login at least 10 times sooner than X1 |
| **X3** A real PC | UEFI firmware, NVMe, network, 2 to 8 processors; a Debian amd64 installer finishes and the system restarts | a compile in the guest against an arm64 machine; a day of stress with no wrong result; ordering tests inside the guest |
| **X4** Experimental in the app | consoles, and a light Linux desktop on virtio-gpu if speed allows; suspend; Windows 10 or 11 x64 is tried, not promised | seconds to the desktop; everything that does not work is listed |

For the release plan: X0 to X4 keep their places. **1.9-C (firmware for x86) has to come before the end of X3**; what is left of it in 1.9
is Secure Boot and the TPM. If X3 is too large for its two releases, split it: X3a processors, disk and network from a
prepared disk; X3b firmware and the installer.

## X0, cut for several engineers

**T0 goes first, alone** (about a day): the crate, an empty `notvm-xlate`, `state.rs`, `insn.rs` and `lib.rs`, with every other file as a stub so
that nobody edits `lib.rs` again. After it T1 to T8 run side by side; each owns only its files. The contract:

```rust
pub struct Cpu { pub gpr: [u64; 16], pub rip: u64, pub flags: u64, pub seg: [Segment; 6], pub cr: Control,
                 pub xmm: [u128; 16], pub mxcsr: u32, pub x87: X87, pub msr: Msrs }
pub enum Mode { Real16, Prot16, Prot32, Long64 }                 // from CS and the control registers
pub enum Fault { De, Db, Bp, Of, Br, Ud, Nm, Df, Ts(u32), Np(u32), Ss(u32), Gp(u32), Pf { addr: u64, code: u32 }, Mf, Ac, Xm }
pub trait Memory {                                               // linear addresses; `size` 1, 2, 4, 8; T6 implements it
    fn read(&mut self, cpu: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault>;
    fn write(&mut self, cpu: &mut Cpu, at: u64, size: u8, value: u64, why: Access) -> Result<(), Fault>;
}
pub trait Ports { fn input(&mut self, port: u16, size: u8) -> u32; fn output(&mut self, port: u16, size: u8, value: u32); }
pub fn decode(bytes: &[u8], mode: Mode) -> Result<Insn, Short>;  // Insn: op, operands, sizes, prefixes, length
pub fn step(cpu: &mut Cpu, mem: &mut dyn Memory, ports: &mut dyn Ports) -> Result<(), Fault>;
```

A faulting instruction leaves the processor as it was, except what the manual says (`REP` keeps its progress).

| Task | Owns | Do | Done when |
|---|---|---|---|
| **T1** Decoder | `decode/` | all of 16, 32 and 64-bit: prefixes, REX, ModRM, SIB, the 0F, 0F38 and 0F3A maps, x87; VEX read and refused | 10 million random strings agree with LLVM's disassembler on length and name in each mode, differences listed; a fuzz target never panics |
| **T2** Integer | `interp/int.rs`, `flags.rs` | arithmetic, logic, shifts, multiply, divide, bits, `CMOV`, `SETcc`, `XCHG`, `CMPXCHG` 8 and 16 bytes, `LOCK` | a million recorded cases per operation and size, every defined flag |
| **T3** Flow and system | `interp/flow.rs`, `interp/system.rs`, `cpuid.rs` | jumps, calls, stack, string and `REP`; segments, mode changes, IDT delivery, TSS, `SYSCALL`, `IRET`, MSRs, control registers, CPUID as x86-64-v2 | user instructions against recorded results; a hand-made program goes real mode, protected, long, ring 3 and back; each fault arrives with the right code and stack |
| **T4** x87 | `f80.rs`, `interp/x87.rs` | 80-bit add, subtract, multiply, divide, root, compare, convert, with precision and rounding control; the stack, tags, exceptions; sines and logs | TestFloat's 80-bit cases with no difference; sines and logs within one unit of Rosetta's, listed |
| **T5** SSE | `interp/sse.rs` | SSE to SSE4.2, `MXCSR`, `FXSAVE`, AES and carry-less multiply | recorded cases, NaNs, denormals and all rounding modes included |
| **T6** Paging | `mmu.rs` | 2-level, PAE and 4-level walks, large pages, accessed and dirty bits, NX, WP, SMEP, SMAP, PCID; segment limits; a simple TLB | a table test of every permission against ring and access, written from the manual; accesses over two pages fault before they change anything |
| **T7** References | `tests/x86/`, `scripts/x86-record.sh`, one CI job | C and assembly programs that run an instruction on given registers, flags and memory and write a result file; run by Rosetta and on a CI x86-64 machine; import of the 80286 set | files for T2, T4 and T5 at a fixed seed, under 50 MB in the repository; Rosetta and the CI processor compared, differences listed; whether CI has `/dev/kvm` is answered |
| **T8** arm64 assembler | `notvm-xlate/src/arm64/asm.rs` | an encoder for the instructions the back end needs: integer, NZCV, loads and stores, `LSE`, barriers, NEON, FP. For X2, but it waits on nothing | every form and edge immediate assembles to the same bytes as clang's |

T7 gives T2, T4 and T5 a first file of ten operations on its first day, so that they need not wait. X0 ends with
all of it joined, and `step` running a static 64-bit "hello" with stand-in system calls.

## X1, cut for several engineers

X0 is built, in `notvm-x86`, and the assembler in `notvm-xlate`. What X0 left out stays out here: task switches,
virtual 8086 mode, #DB from TF and the debug registers, #AC.

**Decisions.**

- **Time is counted in instructions**: one is a nanosecond and a tick of the time-stamp counter, and `HLT` jumps to the
  next timer. So a machine does the same at every start, and two engines can be compared over a whole start. Guest time
  runs slower than the clock on the wall while the interpreter works; whoever shows it to people waits out the sleep.
- **No 8259, 8254 or HPET.** CPUID gives the clock's rate (leaves 0x15 and 0x16), says that the local APIC's timer runs on
  in sleep, and offers its deadline mode; Linux then asks for no older timer. (From the kernel's source as we remember
  it. Linux 7.3 does reach its login so, with the deadline timer and "Using NULL legacy PIC"; which of the leaves it
  needs for that was not tried one by one.) No x2APIC either, until there are several processors.
- **Engines are exact.** Each leaves what `Stepper`, the plain interpreter, leaves after the same number of instructions.
- **Interrupts reach an engine as a bit** (`Signals`), as they will reach translated code in X2.

**The seams** as the tasks found them, with something behind each, so that everything built:

| Seam | Where | Behind it now |
|---|---|---|
| `Engine::run(cpu, mem, ports, signals, budget) -> Exit`, `Signals`, `execute` for a decoded instruction | `notvm-x86/src/engine.rs`, `interp/mod.rs` | `Stepper`, whole, about 10 million instructions a second (measured, a small loop); `Blocks` only calls it |
| `Physical::ram`, `watch` and `written`: code kept from a page, and writes to it | `notvm-x86/src/mmu.rs` | whole in `PcMemory` |
| `Ports::read_msr` and `write_msr`: registers that belong to a chip | `notvm-x86/src/state.rs` | the deadline register, in `Board` |
| `Board`: who has which address and port, and how lines reach the processor | `notvm-pc/src/board.rs`, `map.rs` | whole; the chips are empty, but the serial port sends |
| `Machine::new`, `run(until)`, `ram_mut`, `type_in`, `printed`, `time`, `slept` | `notvm-pc/src/machine.rs` | works, not yet tested with interrupts |
| `Lapic`, `IoApic`, `Uart`, `Cmos`, `Power`, `tables::write`, `linux::load` | `notvm-pc/src/` | signatures |
| `translate(&Block, Order) -> Code` | `notvm-xlate/src/translate.rs` | translates nothing |

A signature in this table changes only by adding to it.

| Task | Owns | Do | Done when |
|---|---|---|---|
| **P1** Interrupts and the loop | `notvm-pc/src/`: `machine`, `board`, `bus`, `map`, `lapic`, `ioapic`; `notvm-pc/tests/machine.rs`, `kernels.rs`; `tests/x86/kernels/` | the local APIC with its three timer modes, the I/O APIC, the run loop; small kernels of our own for paging, faults and interrupts | every test kernel passes on `Stepper` and on `Blocks`, with the same end and the same time |
| **P2** Chips and tables | `notvm-pc/src/`: `uart`, `cmos`, `power`, `tables`; `notvm-pc/acpi/`; `notvm-pc/examples/pc.rs`; `notvm-pc/tests/chips.rs`, `tables.rs`; `scripts/build-pc-dsdt.sh` | the 16550, the CMOS clock, ACPI's registers and tables, and a program that runs a kernel in a terminal | register tests from the data sheets; `iasl` reads every table back without a remark |
| **P3** Linux | `notvm-pc/src/linux.rs`; `notvm-pc/tests/linux.rs`; `scripts/fetch-x86-linux.sh`; in `notvm-x86`: `cpuid`, `sys`, `decode/`, `f80`, and `interp/` but for P4's four files | the start of a bzImage, the kernel and root from Alpine, and whatever the kernel finds wrong in the processor | alone: the kernel unpacks itself and prints until it needs a timer. Joined: a login, in a test |
| **P4** Speed | in `notvm-x86`: `blocks`, `engine`, `mmu`, `state`, `insn`, `flags`, `lib`, `interp/mod.rs`, `int.rs`, `flow.rs`, `string.rs`; `tests/engine.rs`, `blocks.rs`; `examples/speed.rs` | decoded blocks kept by physical address, a faster way to memory, repeated strings in one go | 5 times `Stepper` or better on the benchmark, and equal to it on random programs that change their own code |
| **P5** Beside it: to arm64 | `notvm-xlate` but for `src/arm64/asm*` and `tests/asm` | integer code from decoded blocks to arm64: guest registers in x0 to x15, lazy flags, both memory orders; run in a `MAP_JIT` area in tests | every recorded integer case is translated or named as left to the interpreter, and none differs |

**Joining.** P1, P2 and P4 go in in any order, then P3, whose ignored test `a_login_on_the_serial_console` ends the
milestone: `cargo test --release -p notvm-pc --test linux -- --ignored`. It prints instructions, guest time and real time to
the login. P5 waits on nobody. The seven kernels, the VM and `notvm-xrt` are the other half of X2.

### X1, as measured

On 27 December 2026, on an M3 Max with much other work running on it (load 9 to 22), so the times are upper bounds.

**The login works.** Alpine 3.25's kernel 7.3.11 and a small root of its packages, fetched by `scripts/fetch-x86-linux.sh`,
in 512 MB and one processor. The test logs in, runs a few programs, checks a checksum and powers the machine off.

| Engine | Instructions to the login | Guest time | Real time |
|---|---|---|---|
| `Blocks`, what a machine uses | 1,235,324,562 | 1.336 s | **25 s** |
| `Stepper`, the reference | 1,235,324,562 | 1.336 s | 116 s |

Both print the same text on the console and stop after the same number of instructions with the same RIP and CR2. The
rest of their state was not compared over the whole start; short random programs compare all of it. X2's "10 times
sooner" therefore means 2.5 s.

**The test kernels pass** on both engines with the same end and time: faults, 4-level paging, 32-bit and PAE paging,
timers and priorities, lines through the I/O APIC. They found two faults, both corrected: BOUND was missing, and
CR8 and the local APIC's task priority were two registers and not one.

**The aim of 5 times `Stepper` is met on some loops and not on others** (`cargo run --release -p notvm-x86 --example speed`,
millions of instructions a second, one run under load, so single rows can be far off):

| Loop | `Stepper`, paging off / on | `Blocks`, off / on | Times, off / on |
|---|---|---|---|
| Integers | 16.9 / 16.0 | 94.7 / 91.4 | 5.6 / 5.7 |
| Memory, 4 MiB (fits our TLB) | 10.8 / 9.8 | 58.4 / 54.9 | 5.4 / 5.6 |
| Memory, 8 MiB (does not) | 10.1 / 5.4 | 42.6 / 37.4 | 4.2 / 6.9 |
| Calls and returns | 17.3 / 8.3 | 50.9 / 59.5 | 2.9 / 7.2 |
| Repeated strings | 20.1 / 17.7 | 967 / 991 | 48 / 56 |
| Stores | 11.6 / 6.3 | 39.8 / 60.5 | 3.4 / 9.6 |
| Code that writes over its own page | 7.6 / 7.1 | 9.1 / 8.8 | 1.2 / 1.2 |

An earlier run of the memory rows gave 6.2 / 6.1 for 4 MiB and 5.5 / 4.2 for 8 MiB: past the TLB the aim is missed.
Over the whole start `Blocks` runs 49 million instructions a second, 4.6 times `Stepper` by the clock.

**To arm64** (P5): two million random blocks (a million seeds in each memory order) and the recorded integer cases, run on
the Mac beside the interpreter, show no difference; blocks with an access across 16 bytes are left out (313 for TSO, 6,629
for acquire and release). One x86 instruction becomes 8.45 arm64 words with TSO and 9.12 without, 12.29 and 12.96 if
every flag is kept. These are words, not time: the seven kernels have not been translated by it, and nothing runs in a VM.

**Not there:** more than one processor, a disk, a network and a screen; what X0 left out; an overflow interrupt from the
ACPI timer. The fetch script has no automatic test, and the login test runs only by hand, since CI has no kernel.

## X2, first half, cut for several engineers

The VM of our own needs `notvm-xrt` and so the Rust target the owner has not allowed yet. All that does not need them is
done first, in a process of the Mac: `notvm-native`, a third engine beside `Stepper` and `Blocks`, which finds the guest's
memory through a software TLB. It stays a test bench. Its speed is column (a) of the first table, not the promise, and
**the gate of X2 stays where it is: in the VM.**

**Decisions.**

- **What code cannot do, it leaves.** Every access looks in `rows`. No answer: a call into Rust fills the row, or the code
  leaves before that instruction with the state rebuilt from the fault table, and the interpreter does it. Faults, chips,
  accesses over two pages and writes to code all go this one way; translated code never raises an exception.
- **Rows are the interpreter's TLB in another form.** They answer only while it would, so stale translations are the same too.
- **Time.** A block takes its instructions off the budget at its start, or leaves to the interpreter if there are too few.
  Signals are looked at there as well, unless a link leads forward to it: whatever goes round has a link that does not.
- **Blocks lead straight to each other inside a page**; to another page, or an address known only when it runs, through a table
  that is checked against the rows. A write to a page drops its blocks and undoes what led to them.
- Repeated strings stay with the interpreter, which does them a page at a time.

| Seam | Where | Behind it now |
|---|---|---|
| `Mmu::rows`, `Mmu::fill`, `Row`; `Physical::host` | `notvm-x86/src/rows.rs`, `mmu.rs` | rows that never answer |
| `Blocks::turn`, `beside`, `heard`, `forget`: a cold engine beside another | `notvm-x86/src/blocks.rs` | whole |
| `translate_for(&Block, &Options)`, `Through::Rows`, `linked`, `Link`, `Jump`; `Context` | `notvm-xlate/src/translate.rs`, `ir.rs` | with `Rows` a block ends before it touches memory; linked, nothing is translated |
| `glue()`: into the code, out of it, and the call of a miss | `notvm-xlate/src/glue.rs` | in and out |
| `Emit::refuse_unless_zero`, `load_vector`, `store_vector`; `divide`, `simd`, `string` | `notvm-xlate/src/arm64/emit/` | the first three whole for `Through::Address`, the others refuse |
| `Native`, `Counts` | `notvm-native/src/engine.rs` | leaves all to `Blocks` |

| Task | Owns | Do | Done when |
|---|---|---|---|
| **N1** The engine | `notvm-native/src/`, its `tests/kernels.rs`, `random.rs`; in `notvm-x86`: `rows`, `mmu`, `engine`, `blocks`, their tests; `notvm-pc/src/bus.rs` | the rows, the `MAP_JIT` area, the cache of blocks, links made and undone, leaving and going on | the test kernels, and a million steps of random programs that change their code and tables, end as on `Stepper` |
| **N2** Memory and links | in `notvm-xlate`: `glue`, `translate`, `ir`, `arm64/emit/` `mod`, `memory`, `flow`, `alu`, `bits`; `tests/rows.rs` | the lookup before each access, the miss, linked blocks | a million random blocks in which rows are missing at random equal the interpreter's, at every miss too; words per instruction given |
| **N3** More instructions | in `notvm-xlate`: `x86/`, `arm64/emit/` `dispatch`, `divide`, `simd`, `string`, `transfer`, `shift`; `arm64/asm/`; `tests/lockstep*`, `tests/asm` | DIV and IDIV, SSE2's moves and integers, single strings, and what else a count over the Alpine start puts on top | recorded and random cases without a difference; at least 97% of the start's instructions, repeated strings apart, are of a kind that is translated |
| **N4** Proof and measure | `notvm-native/tests/start.rs`, `examples/kernels.rs`; `tests/x86/bench/` | two engines over the whole Alpine start, compared; the seven kernels inside a `Machine` and native | `Stepper` against `Blocks` without a difference in processor, memory or console, and a planted fault named to the instruction; a table of the kernels |

**Joining.** N2 and N3, then N1, then N4 with `Native`: the start in lockstep against `Blocks` without a difference, the time to the
login, and the kernels at 45% of native or better (the sketch reached 56%). What misses is explained with `Counts`.

### X2, first half, as measured

On 27 December 2026, joined, on an M3 Max with much other work running on it (load 24 to 37 on 14 cores), so the times are
upper bounds. All of it runs in a process of the Mac. Nothing runs in a VM yet, so **the gate of X2 is still open**.

**No difference was found**, after the join corrected one fault: a locked `CMPXCHG8B` or `CMPXCHG16B` did not look in the
rows and went to the guest's address in our own process. The two halves came from two tasks, and neither one's tests could see it.

| Compared | How much |
|---|---|
| `Native` against `Stepper`, the whole Linux start, login, commands and power off: all of the processor, time and console | 1,385 times, all of RAM 16 times |
| `Native` against `Blocks`, the same; and in slices of 997 ns | 1,385 times; 1,343,900 times |
| `Stepper` against `Blocks`, the same two (before the join) | 1,385 times; 1,343,900 times |
| `Native` against `Stepper`, random programs that change their code and tables, with SSE, divisions and wide compare-exchanges | 30,000 programs, 372 million instructions, half of them translated |
| Blocks with rows missing, read-only or refused at random, against the interpreter | a million seeds in each memory order, linked and not |
| Blocks at their own addresses against the interpreter | a million seeds in each order; 135 and 4,115 left out for an access across 16 bytes |

**The aim of 45% of native on the kernels is missed: 25%.** `cargo run --release -p notvm-native --example kernels`, best of
10, time against the same C compiled for arm64. "Again" is the kernel a second time in the same machine, without the
interpreter's first rounds, the translating and the first misses.

| | sieve | heap | crc | sha | lz | fib | qsort | mean | speed |
|---|---|---|---|---|---|---|---|---|---|
| `Stepper` | 838 | 849 | 323 | 1769 | 1496 | 822 | 337 | 775 | 0.1% |
| `Blocks` | 141 | 133 | 46 | 321 | 234 | 163 | 56 | 129 | 0.8% |
| **`Native`** | 5.0 | 5.9 | 1.6 | 4.6 | 5.8 | 4.8 | 2.5 | **4.0** | **25%** |
| `Native`, again | 4.8 | 5.6 | 1.4 | 4.0 | 4.5 | 4.2 | 2.3 | 3.5 | 28% |
| The sketch, software TLB (above) | 1.67 | 3.33 | 1.26 | 1.90 | 1.74 | 1.97 | 1.33 | 1.80 | 56% |

Why, as far as `Counts` and a count of the blocks say:

- It is not the interpreter: over 99.7% of each kernel's instructions run translated, with at most 84 misses.
- **Blocks are short and each start and end costs.** Sieve, heap, fib and qsort run 4 to 5 instructions a block. Every block looks
  at the signals, takes its count off the budget and writes all six flags out, whether the next one reads them or not.
  That makes about 10 to 14 arm64 words for each x86 instruction there, against 4.5 in sha with 34 a block.
- The sketch saw a whole function at once, dropped flags across blocks and polled only at backward jumps.
- Sha at 4.0 times is not explained by this; what its instructions become has not been looked at.

What to try first: flags dropped across a link when the target overwrites them, the poll and the budget at backward
jumps only, and longer blocks through jumps. How much each gives is not measured. In the VM the lookup before each access
goes, which the sketch puts at 56% against 76%; that alone does not reach the gate's 50% from here.

**The login is 10 times sooner, in the process**: 1,230,984,117 instructions in 256 MB, each engine alone, two runs (`how_long` in
`notvm-native/tests/start.rs`).

| Engine | Real time to the login | Million instructions a second |
|---|---|---|
| `Stepper` | 117 to 118 s | 11 |
| `Blocks` | 21 to 25 s | 50 to 59 |
| **`Native`** | **1.8 to 1.9 s** | 650 to 675 |

97.4% of the instructions ran translated, in 20,343 blocks, of which 3,930 were dropped again for a write to their page. Repeated strings apart, 99.92% of the start's instructions are of a kind that is
translated (counted before the join; 99.88% before DIV, SSE's integers, PUSHF and single strings; the aim was 97%).

**Words.** Over random blocks one x86 instruction becomes 9.4 arm64 words with TSO at its own addresses, 15.6 with rows and 18.0
with rows and linked. The mix now has divisions and SSE in it, so it does not compare with the 8.45 above. A
lookup costs 8 instructions, 7 for a byte, where 7 was the aim, and its call is written after the block.

**Left to the interpreter:** floating-point SSE, blends, MMX, x87, AES and CRC32, `POPF`, ENTER with nesting, a 64-bit division of a dividend
that needs 128 bits, repeated strings, and all code that is not 64-bit. A backtrace taken inside translated code ends there, since the rows'
address is in x29. The numbers come from one processor, one Mac and one kernel.

### X2, first half, made faster

Also on 27 December 2026, on the same Mac, load 4 to 10. **The kernels go from 25% of native to 39%, and a second time in the
same machine from 28% to 46%. The aim of 45% is missed by the first number, which is the one it was set for.** The gate is
still open: nothing runs in a VM.

| | sieve | heap | crc | sha | lz | fib | qsort | mean | speed |
|---|---|---|---|---|---|---|---|---|---|
| **`Native`** | 2.8 | 3.2 | 1.5 | 2.6 | 3.8 | 3.5 | 1.6 | **2.6** | **39%** |
| `Native`, again | 2.6 | 2.9 | 1.3 | 2.2 | 2.6 | 3.1 | 1.5 | 2.2 | 46% |

Best of 10, taken as before. Two more such runs gave 39% and 40%, again 47% and 47%. The arm64 programs' own times vary by a tenth
and more from run to run (fib 0.11 to 0.19 ms). Against the quickest time each of them ever had, which is stricter than the
table above and than the 25%, it is 36% and 42%. The two ways are not to be mixed; the next table is by the stricter one.

Each change was measured in turns with the state before it, at different loads, so only the two numbers of one row compare:

| Change | Native | Again |
|---|---|---|
| A turn by a known number whose flags nobody reads is one word, not eight | 25.6% to 26.0% | not noted |
| Flags are remembered as the operation and its values, across links too, and made only when read; the budget and the rows' address stay in registers | 24.9% to 34.2% | 27.7% to 40.7% |
| A block goes on past a conditional jump that is not taken | 33.6% to 36.8% | 40.3% to 43.5% |
| Signals are looked at only where a link does not lead forward | 37.3% to 38.1% | 44.2% to 44.7% |
| *Not kept:* a block goes on through a jump that leads forward | 37.2% to 35.6% | 43.8% to 42.1% |

The last was no faster in 18 rounds. The row has 12 of them; the 6 before gave 36.7% to 36.5%, and again 43.0% to 43.9%. Round by
round the means are equal to about 1%.

**Sha** was slow in good part for its turns, which took eight words each: that change alone took it from 3.68 to 3.18 times native.
It is at 2.6 now, against the sketch's 1.90, and the rest is not explained.

**The budget is still taken off by every block**, not at backward jumps only: a slice may not run over. Going on through a
call was not tried. Every access still looks in the rows, eight instructions each time.

**One wrong translation was found, and corrected.** The remembered flags gave a value away that a `SETcc` or `CMOVcc` still
needed for its own condition. The usual 40,000 random blocks, 30,000 random programs and three whole Linux starts had all
passed with it in; the 840,526th block found it. It is a test of its own now. After it, all of this shows no difference:

| Compared | How much |
|---|---|
| `Native` against `Stepper` and against `Blocks`, the whole Linux start | 1,385 times each, all of RAM 16 times |
| `Native` against `Blocks` in slices of 997 ns | 1,343,900 times |
| `Native` against `Stepper`, random programs | 30,000 programs, 372 million instructions, half of them translated |
| Blocks at their own addresses, and with rows, linked and not, against the interpreter | three million seeds of each in each memory order |

**The login** takes 1.5 to 1.6 s, before 1.8 to 1.9 s: 760 to 830 million instructions a second. One x86 instruction becomes 8.8 arm64 words
with TSO at its own addresses, 14.1 with rows and 16.1 with rows and linked, over random blocks.

## Risks, and when to change course

| Risk | What we would see | Then |
|---|---|---|
| **Page fills swamp the gain** in real systems (the biggest risk: 40 to 50 times dearer than in software) | counted in X2: over 1.7 million fills a second in a compile, after PCID and neighbours | larger pages for the kernel, then a software TLB for the pages that miss most; both share the back end |
| Speed is not worth having | the X2 kernels under 50% of native in the guest, or a compile under 25% | six more weeks at most; then keep consoles only, or drop the lane, and tell the owner |
| A wrong result that nobody sees | lockstep and recorded cases differ, or a guest's own checksums do | no new instructions until it is explained. A slow answer is a limit; a wrong one is a bug |
| Apple changes TSO mode or its cost | the ordering test, run at every start of a PC | `LDAPR`/`STLR` with a repair path (6% on the kernels) |
| Code that rewrites itself (Windows, browsers) at about 1 us a write | faults on code pages counted | after a few, check the block's bytes on entry in place of closing the page |
| Rosetta goes away | macOS 28 | results are in files; the CI processor makes new ones |
| Several processors at once: locked operations, shootdowns, code changed by another | ordering tests inside the guest | one processor at a time as a fallback setting, slow and right |
| Older Macs lack FEAT_AFP; macOS 14 lacks TSO mode | checked at start | slower SSE path; PCs need macOS 15 |

Not measured, so still open: real kernels under translation, indirect jumps in large programs, TSO with many busy
processors, any other Apple chip, and any speed under Windows.

## After 2.0.0: other machines

None of this is part of 2.0.0. The design leaves room for it: another processor is a new decoder, an interpreter and a machine; the form, the back end and the runtime stay.

- **Classic PCs (DOS, Windows 95 to 7).** The decoder and interpreter already know the code. New: running 16-bit and segmented code
  fast, virtual 8086 mode, a BIOS, VGA, PIC, PIT, PS/2, IDE, floppy, Sound Blaster. Medium for the processor, large for the devices.
- **RISC-V.** The cleanest: no flags, a small regular set, weaker memory order, and Linux on virtio with little else. The best
  test of the shared form. Medium.
- **PowerPC (Mac OS 9, early Mac OS X).** Big-endian, and this Mac's cores have no big-endian data mode (checked), so each access
  adds a byte swap. Hashed page tables, AltiVec and a Power Mac's own chips. Large.
- **68k (older Mac OS).** Big-endian too, with 80-bit floating point that x87's work covers. So slow a processor that interpreting may do.
  The work is the Mac around it, and the owner's own ROM. Medium.
