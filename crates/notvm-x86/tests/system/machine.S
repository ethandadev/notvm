// A PC's processor from its start: real mode, protected mode, ring 3 and back, long mode, ring 3
// and back, and real mode again. Every handler writes its number to port 0xe9 before anything else,
// and tests/system.rs looks at the processor and the stack right then. Before an instruction that
// faults, the program leaves in EXPECT the address the frame should hold and in RESUME where the
// handler should go back to.
//
// Loaded and started at BASE with flat memory. The page tables map the first 2 MiB onto itself, so
// that it can also run on a processor that pages. `sh build.sh` makes machine.bin.

#define BASE 0x1000
#define A(label) (label - Lstart + BASE)
#define EXPECT 0x500
#define RESUME 0x508

// The numbers the handlers write.
#define T_INT16 0x01
#define T_UD16 0x02
#define T_DE32 0x10
#define T_NP32 0x11
#define T_GP32 0x12
#define T_PF32 0x13
#define T_INT32 0x14
#define T_GATE 0x15
#define T_SYSENTER 0x16
#define T_LEAVE32 0x17
#define T_UD64 0x20
#define T_GP64 0x21
#define T_PF64 0x22
#define T_DF64 0x23
#define T_SYSCALL 0x24
#define T_LEAVE64 0x25

#define SAY(n) movb $n, %al; outb %al, $0xe9

.text
.globl _start
_start:
Lstart:
.code16
    cli
    xorw %ax, %ax
    movw %ax, %ds
    movw %ax, %ss
    movw $0x7000, %sp
    movw $A(Lint16), 0x21 * 4
    movw %ax, 0x21 * 4 + 2
    movw $A(Lud16), 6 * 4
    movw %ax, 6 * 4 + 2
    movw $A(1f), EXPECT
    int $0x21
1:  movw $A(2f), EXPECT
    movw $A(3f), RESUME
    jmp 2f
2:  ud2
3:  lgdtl A(Lgdtr)
    movl %cr0, %eax
    orb $1, %al
    movl %eax, %cr0
    ljmpw $0x08, $A(Lprotected)

Lint16:
    SAY(T_INT16)
    iretw
Lud16:
    SAY(T_UD16)
    movw %sp, %bp
    movw RESUME, %ax
    movw %ax, (%bp)
    iretw

.code32
Lprotected:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movw %ax, %fs
    movl $0x7000, %esp
    lidtl A(Lidtr32)
    movw $0x28, %ax
    ltr %ax

    // Ring 0 faults stay on this stack.
    movl $A(1f), EXPECT
    movl $A(2f), RESUME
    xorl %ecx, %ecx
1:  divl %ecx
2:  movw $0x80, %ax
    movl $A(3f), EXPECT
    movl $A(4f), RESUME
3:  movw %ax, %es

    // SYSENTER's registers, then down to ring 3 with IRET.
4:  movl $0x174, %ecx
    movl $0x08, %eax
    xorl %edx, %edx
    wrmsr
    movl $0x175, %ecx
    movl $0x6600, %eax
    wrmsr
    movl $0x176, %ecx
    movl $A(Lsysenter), %eax
    wrmsr
    movw $0x23, %ax
    movw %ax, %ds
    movw %ax, %es
    pushl $0x23
    pushl $0x6000
    pushl $0x202
    pushl $0x1b
    pushl $A(Luser32)
    iretl

Luser32:
    movl $A(1f), EXPECT
    movl $A(2f), RESUME
1:  cli
2:  movl $A(3f), EXPECT
    int $0x80
3:  movl $A(4f), EXPECT
    movl $A(5f), RESUME
    // A gate for ring 0 alone.
4:  int $0x0d
5:  movl $A(6f), EXPECT
    movl $A(7f), RESUME
6:  movl 0x200004, %eax
7:  pushl $0x1234
    movl $A(8f), EXPECT
    lcalll $0x33, $0
8:  movl $A(9f), %edx
    movl %esp, %ecx
    sysenter
9:  int $0x81

Lgate:
    SAY(T_GATE)
    lretl $4
Lsysenter:
    SAY(T_SYSENTER)
    sysexit
Lint32:
    SAY(T_INT32)
    iretl
Lde32:
    SAY(T_DE32)
    movl RESUME, %eax
    movl %eax, (%esp)
    iretl
#define WITH_CODE(name, n) name: SAY(n); addl $4, %esp; movl RESUME, %eax; movl %eax, (%esp); iretl
WITH_CODE(Lnp32, T_NP32)
WITH_CODE(Lgp32, T_GP32)
WITH_CODE(Lpf32, T_PF32)

Lleave32:
    SAY(T_LEAVE32)
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movl $0x7000, %esp

    // Long mode: PAE, the tables, LME, then paging.
    movl %cr4, %eax
    orl $0x20, %eax
    movl %eax, %cr4
    movl $A(Lpml4), %eax
    movl %eax, %cr3
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x101, %eax
    wrmsr
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    ljmpl $0x38, $A(Llong)

.code64
Llong:
    movw $0x40, %ax
    movw %ax, %ss
    movw %ax, %ds
    movq $0x7000, %rsp
    lidt A(Lidtr64)
    movw $0x60, %ax
    ltr %ax

    movl $A(1f), EXPECT
    movl $A(2f), RESUME
    pushq $0
1:  ud2
    // #DE with no gate for it: two contributory faults, so #DF.
2:  popq %rax
    movl $A(3f), EXPECT
    movl $A(4f), RESUME
    xorl %ecx, %ecx
3:  divl %ecx

4:  movl $0xc0000081, %ecx
    xorl %eax, %eax
    movl $0x00480038, %edx
    wrmsr
    movl $0xc0000082, %ecx
    movl $A(Lsyscall), %eax
    xorl %edx, %edx
    wrmsr
    movl $0xc0000084, %ecx
    movl $0x200, %eax
    wrmsr
    movl $0xc0000102, %ecx
    movl $0x12345000, %eax
    wrmsr
    movw $0x53, %ax
    movw %ax, %ds
    movq $0x6000, %rsp
    movl $A(Luser64), %ecx
    movl $0x202, %r11d
    sysretq

Luser64:
    movl $A(1f), EXPECT
    syscall
1:  movl $A(2f), EXPECT
    movl $A(3f), RESUME
2:  movq 0x300008, %rax
3:  movl $A(4f), EXPECT
    movl $A(5f), RESUME
4:  movq %cr0, %rax
5:  movl $A(6f), EXPECT
    movl $A(7f), RESUME
6:  hlt
7:  movl $A(8f), EXPECT
    movl $A(9f), RESUME
    // Its gate is for ring 0, so #GP and not #BP.
8:  int3
9:  int $0x80

Lsyscall:
    swapgs
    SAY(T_SYSCALL)
    swapgs
    sysretq
Lud64:
    SAY(T_UD64)
    movq RESUME, %rax
    movq %rax, (%rsp)
    iretq
#define WITH_CODE64(name, n) name: SAY(n); addq $8, %rsp; movq RESUME, %rax; movq %rax, (%rsp); iretq
WITH_CODE64(Lgp64, T_GP64)
WITH_CODE64(Lpf64, T_PF64)
WITH_CODE64(Ldf64, T_DF64)

Lleave64:
    SAY(T_LEAVE64)
    // Back: compatibility mode, paging off, 16-bit protected mode, real mode.
    movw $0x40, %ax
    movw %ax, %ss
    movq $0x7000, %rsp
    pushq $0x08
    pushq $A(Lcompatibility)
    lretq

.code32
Lcompatibility:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %ss
    movl %cr0, %eax
    andl $0x7fffffff, %eax
    movl %eax, %cr0
    movl $0xc0000080, %ecx
    rdmsr
    andl $~0x100, %eax
    wrmsr
    ljmpl $0x70, $A(Lsixteen)

.code16
Lsixteen:
    movw $0x78, %ax
    movw %ax, %ds
    movw %ax, %ss
    movl %cr0, %eax
    andb $0xfe, %al
    movl %eax, %cr0
    ljmpw $0, $A(Lreal)
Lreal:
    xorw %ax, %ax
    movw %ax, %ds
    movw %ax, %ss
    movw $0x7000, %sp
    lidtw A(Livt)
    movw $A(1f), EXPECT
    int $0x21
1:  hlt

.p2align 3
Lgdt:
    .quad 0
    .quad 0x00cf9a000000ffff            // 08 code, 32-bit
    .quad 0x00cf92000000ffff            // 10 data
    .quad 0x00cffa000000ffff            // 18 code, 32-bit, ring 3
    .quad 0x00cff2000000ffff            // 20 data, ring 3
    .word 0x67, A(Ltss32), 0x8900, 0    // 28 TSS, 32-bit
    .word A(Lgate), 0x08, 0xec01, 0     // 30 call gate for ring 3, one parameter
    .quad 0x00af9a000000ffff            // 38 code, 64-bit
    .quad 0x00cf92000000ffff            // 40 data
    .quad 0x00cffa000000ffff            // 48 SYSRET's base: code, 32-bit, ring 3
    .quad 0x00cff2000000ffff            // 50 data, ring 3
    .quad 0x00affa000000ffff            // 58 code, 64-bit, ring 3
    .word 0x67, A(Ltss64), 0x8900, 0    // 60 TSS, 64-bit
    .quad 0
    .quad 0x00009a000000ffff            // 70 code, 16-bit
    .quad 0x000092000000ffff            // 78 data, 16-bit
    .quad 0x00cf12000000ffff            // 80 data, not present
Lgdt_end:

Lgdtr:
    .word Lgdt_end - Lgdt - 1
    .long A(Lgdt)
Lidtr32:
    .word Lidt32_end - Lidt32 - 1
    .long A(Lidt32)
Lidtr64:
    .word Lidt64_end - Lidt64 - 1
    .quad A(Lidt64)
Livt:
    .word 0x3ff
    .long 0

#define GATE32(target, access) .word A(target), 0x08, access, 0
#define GATES_MISSING32(n) .space 8 * (n)
.p2align 3
Lidt32:
    GATE32(Lde32, 0x8e00)               // 0
    GATES_MISSING32(10)
    GATE32(Lnp32, 0x8e00)               // 11
    GATES_MISSING32(1)
    GATE32(Lgp32, 0x8e00)               // 13
    GATE32(Lpf32, 0x8e00)               // 14
    GATES_MISSING32(0x80 - 15)
    GATE32(Lint32, 0xef00)              // 80, a trap gate
    GATE32(Lleave32, 0xee00)            // 81
Lidt32_end:

#define GATE64(target, access) .word A(target), 0x38, access, 0; .long 0, 0
#define GATES_MISSING64(n) .space 16 * (n)
.p2align 3
Lidt64:
    GATES_MISSING64(6)
    GATE64(Lud64, 0x8e00)               // 6
    GATES_MISSING64(1)
    GATE64(Ldf64, 0x8e00)               // 8
    GATES_MISSING64(4)
    GATE64(Lgp64, 0x8e00)               // 13
    GATE64(Lpf64, 0x8e01)               // 14, on IST1
    GATES_MISSING64(0x80 - 15)
    GATE64(Lleave64, 0xee00)            // 80
Lidt64_end:

.p2align 3
Ltss32:
    .long 0, 0x6800, 0x10               // ESP0 and SS0
    .space 0x66 - 12
    .word 0x68                          // no I/O bitmap
.p2align 3
Ltss64:
    .long 0
    .quad 0x4808, 0, 0                  // RSP0, on no boundary of 16
    .quad 0
    .quad 0x5000                        // IST1
    .space 0x66 - 44
    .word 0x68

// Present, writable, for ring 3 too; the last level is one 2 MiB page.
.p2align 12
Lpml4:
    .quad A(Lpdpt) + 7
    .space 4096 - 8
Lpdpt:
    .quad A(Lpd) + 7
    .space 4096 - 8
Lpd:
    .quad 0x87
