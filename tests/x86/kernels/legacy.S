// 32-bit mode: 32-bit paging and then PAE, with 4 KiB and large pages, accessed and dirty bits, INVLPG
// and NX; and the exception only code outside 64-bit mode can raise (INTO; BOUND is missing from the
// interpreter, see tests/machine.rs), with a few more for their 32-bit frames, from ring 3 and as a
// double fault.
//
// Like the 64-bit kernels it is entered at BASE with paging off and prints one line a check.

#define BASE 0x10000
#define A(label) (label - Lstart + BASE)

#define PD 0x1000
#define PT 0x2000
#define PDPT 0x3000
#define PAEPD 0x4000
#define PAEPT 0x5000
#define IDT 0x6000
#define TSS 0x7000
#define LASTVEC 0x8000
#define LASTERR 0x8004
#define LASTEIP 0x8008
#define LASTCS 0x800c
#define LASTFRAME 0x8010
#define RESUME 0x8014
#define LASTCR2 0x8018
#define STACK 0x80000
#define RSP0 0xa0000
#define USTACK 0xb0000

.macro CHECK name
    sete %al
    movl $A(667f), %esi
    call Lcheck
    jmp 668f
667: .asciz "\name"
668:
.endm

.macro EXPECT name, vec, err, at, instr:vararg
    movl $(-1), LASTVEC
    movl $A(665f), RESUME
664: \instr
665: cmpl $\vec, LASTVEC
    jne 666f
    cmpl $\err, LASTERR
    jne 666f
    .ifc \at, trap
    cmpl $A(665b), LASTEIP
    .else
    cmpl $A(664b), LASTEIP
    .endif
666: CHECK \name
.endm

.macro EXPECTPF name, err, addr, instr:vararg
    movl $(-1), LASTVEC
    movl $A(665f), RESUME
664: \instr
665: cmpl $14, LASTVEC
    jne 666f
    cmpl $\err, LASTERR
    jne 666f
    cmpl $A(664b), LASTEIP
    jne 666f
    cmpl \addr, LASTCR2
666: CHECK \name
.endm

.text
.globl _start
_start:
Lstart:
.code32
    lgdtl A(Lgdtr)
    ljmpl $0x08, $A(1f)
1:  movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movl $STACK, %esp
    cld
    xorl %eax, %eax
    movl $PD, %edi
    movl $(0x8000 / 4), %ecx
    rep stosl
    movl $RSP0, TSS + 4
    movl $0x10, TSS + 8
    movw $0x68, TSS + 0x66
    movw $0x28, %ax
    ltr %ax
    // Gates for the first 32 vectors.
    xorl %ecx, %ecx
1:  movl %ecx, %eax
    shll $4, %eax
    addl $A(Lstubs), %eax
    andl $0xffff, %eax
    orl $(0x08 << 16), %eax
    movl %eax, IDT(,%ecx,8)
    movl $(BASE & 0xffff0000) + 0x8e00, IDT + 4(,%ecx,8)
    incl %ecx
    cmpl $32, %ecx
    jne 1b
    movl $A(Lback), %eax
    andl $0xffff, %eax
    orl $(0x08 << 16), %eax
    movl %eax, IDT + 0x80 * 8
    movl $(BASE & 0xffff0000) + 0xee00, IDT + 0x80 * 8 + 4
    lidtl A(Lidtr)

    movl $0x7fffffff, %eax
    addl $1, %eax
    EXPECT of, 4, 0, trap, into
    xorl %ecx, %ecx
    EXPECT de, 0, 0, fault, divl %ecx
    EXPECT ud, 6, 0, fault, ud2
    movw $0x1230, %ax
    EXPECT gp, 13, 0x1230, fault, movw %ax, %es
    movw $0x38, %ax
    EXPECT np, 11, 0x38, fault, movw %ax, %es
    movw $0x38, %ax
    EXPECT ss, 12, 0x38, fault, movw %ax, %ss
    EXPECT bp, 3, 0, trap, int3

    // 32-bit paging: the first 4 MiB in 4 KiB pages, the next 4 MiB onto them in one page.
    xorl %ecx, %ecx
1:  movl %ecx, %eax
    shll $12, %eax
    orl $3, %eax
    movl %eax, PT(,%ecx,4)
    incl %ecx
    cmpl $1024, %ecx
    jne 1b
    movl $(PT + 7), PD
    movl $0x83, PD + 4
    movl %cr4, %eax
    orl $0x10, %eax
    movl %eax, %cr4
    movl $PD, %eax
    movl %eax, %cr3
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    movl $0x1234, 0x400000 + 0x100000
    cmpl $0x1234, 0x100000
    CHECK bits32-4m
    movl $0x1234, 0x100000
    movl PT + 0x100 * 4, %eax
    andl $0x60, %eax
    cmpl $0x60, %eax
    CHECK bits32-accessed-dirty
    movl $0, PT + 0x10a * 4
    invlpg 0x10a000
    EXPECT bits32-not-present, 14, 0, fault, movl 0x10a000, %eax
    movl %cr2, %eax
    cmpl $0x10a000, %eax
    CHECK bits32-cr2
    movl $0x100003, PT + 0x10a * 4
    cmpl $0x1234, 0x10a000
    CHECK bits32-mapped-again
    movl $0x101003, PT + 0x10a * 4
    cmpl $0x1234, 0x10a000
    CHECK bits32-stale
    invlpg 0x10a000
    cmpl $0x1234, 0x10a000
    setne %al
    cmpb $1, %al
    CHECK bits32-invlpg
    // A page fault with no page fault gate: a double fault. The saved EIP is not defined.
    andb $0x7f, IDT + 14 * 8 + 5
    movl $(-1), LASTVEC
    movl $A(1f), RESUME
    movl 0x800000, %eax
1:  cmpl $8, LASTVEC
    jne 2f
    cmpl $0, LASTERR
2:  CHECK bits32-df
    orb $0x80, IDT + 14 * 8 + 5
    movl %cr0, %eax
    andl $0x7fffffff, %eax
    movl %eax, %cr0

    // PAE: the first 2 MiB in 4 KiB pages, the next onto them in one.
    xorl %ecx, %ecx
1:  movl %ecx, %eax
    shll $12, %eax
    orl $3, %eax
    movl %eax, PAEPT(,%ecx,8)
    incl %ecx
    cmpl $512, %ecx
    jne 1b
    movl $(PAEPD + 1), PDPT
    movl $(PAEPT + 3), PAEPD
    movl $0x83, PAEPD + 8
    movl %cr4, %eax
    orl $0x20, %eax
    movl %eax, %cr4
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x800, %eax
    wrmsr
    movl $PDPT, %eax
    movl %eax, %cr3
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    movl $0x4321, 0x200000 + 0x103000
    cmpl $0x4321, 0x103000
    CHECK pae-2m
    movl PAEPT + 0x103 * 8, %eax
    andl $0x60, %eax
    cmpl $0x20, %eax
    CHECK pae-accessed
    movl $0x80000000, PAEPT + 0x104 * 8 + 4
    invlpg 0x104000
    movb $0xc3, 0x200000 + 0x104000
    movl $0x104000, %ebx
    movl %esp, %ebp
    movl $(-1), LASTVEC
    movl $A(1f), RESUME
    call *%ebx
1:  movl %ebp, %esp
    cmpl $14, LASTVEC
    jne 2f
    cmpl $0x11, LASTERR
    jne 2f
    cmpl %ebx, LASTEIP
    jne 2f
    cmpl %ebx, LASTCR2
2:  CHECK pae-nx
    movl $0x100003, PAEPT + 0x109 * 8
    invlpg 0x109000
    movl 0x109000, %ecx
    movl $0x101003, PAEPT + 0x109 * 8
    cmpl %ecx, 0x109000
    CHECK pae-stale
    invlpg 0x109000
    movl 0x101000, %ecx
    cmpl %ecx, 0x109000
    CHECK pae-invlpg
    // A pointer's reserved bit is looked at when CR3 is loaded.
    movl $(PAEPD + 3), PDPT + 8
    movl %cr3, %eax
    EXPECT pae-pointer-reserved, 13, 0, fault, movl %eax, %cr3
    movl $0, PDPT + 8

    // Ring 3, with user pages for all of the first 2 MiB.
    xorl %ecx, %ecx
1:  orl $4, PAEPT(,%ecx,8)
    incl %ecx
    cmpl $512, %ecx
    jne 1b
    orl $4, PAEPD
    movl %cr3, %eax
    movl %eax, %cr3
    movl %esp, %ebp
    pushl $0x23
    pushl $USTACK
    pushl $0x202
    pushl $0x1b
    pushl $A(Luser)
    iretl
Luser:
    movw $0x23, %ax
    movw %ax, %ds
    movw %ax, %es
    EXPECT user-cli, 13, 0, fault, cli
    cmpl $0x1b, LASTCS
    CHECK user-cs
    // Six words of frame and the stub's two, less the error code.
    cmpl $(RSP0 - 28), LASTFRAME
    CHECK user-esp0
    EXPECT user-int, 13, 0x72, fault, int $14
    EXPECTPF user-pf, 4, $0x600000, movl 0x600000, %eax
    movl $A(Lkernel), RESUME
    int $0x80
Lkernel:
    movl $A(Ldonetext), %esi
    call Lprint
    cli
    hlt

// INT 0x80: go on at RESUME in ring 0, on the stack in %ebp.
Lback:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movl %ebp, %esp
    jmp *RESUME

Lprint:
    pushl %eax
    pushl %edx
    movw $0x3f8, %dx
1:  lodsb
    testb %al, %al
    jz 2f
    outb %al, %dx
    jmp 1b
2:  popl %edx
    popl %eax
    ret

Lcheck:
    pushl %eax
    call Lprint
    popl %eax
    movl $A(Lok), %esi
    testb %al, %al
    jnz Lprint
    movl $A(Lfail), %esi
    jmp Lprint
Lok:
    .asciz " ok\n"
Lfail:
    .asciz " FAIL\n"
Ldonetext:
    .asciz "done\n"

    .balign 16
Lstubs:
.set vector, 0
.rept 32
    .balign 16
    .if (vector == 8) || (vector >= 10 && vector <= 14) || (vector == 17)
    .else
    .byte 0x6a, 0
    .endif
    .byte 0x6a, vector
    jmp Lexception
    .set vector, vector + 1
.endr

// On the stack: the vector, the error code, EIP, CS and EFLAGS, and from ring 3 ESP and SS.
Lexception:
    pushl %eax
    pushl %ds
    movw $0x10, %ax
    movw %ax, %ds
    leal 8(%esp), %eax
    movl %eax, LASTFRAME
    movl 8(%esp), %eax
    movl %eax, LASTVEC
    movl 12(%esp), %eax
    movl %eax, LASTERR
    movl 16(%esp), %eax
    movl %eax, LASTEIP
    movl 20(%esp), %eax
    movl %eax, LASTCS
    movl %cr2, %eax
    movl %eax, LASTCR2
    movl RESUME, %eax
    movl %eax, 16(%esp)
    popl %ds
    popl %eax
    addl $8, %esp
    iretl

    .balign 8
Lgdt:
    .quad 0
    .quad 0x00cf9b000000ffff
    .quad 0x00cf93000000ffff
    .quad 0x00cffb000000ffff
    .quad 0x00cff3000000ffff
    .quad 0x0000890000000fff | (TSS << 16)
    .quad 0
    // A data segment that is not there.
    .quad 0x00cf13000000ffff
Lgdtr:
    .word Lgdtr - Lgdt - 1
    .long A(Lgdt)
Lidtr:
    .word 256 * 8 - 1
    .long IDT
