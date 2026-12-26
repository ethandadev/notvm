// Every exception a kernel can raise, with its error code and saved RIP; the same from ring 3 and on an
// IST stack; a double fault; and at the end, after "done", a triple fault.

#include "long.inc"

.code64
main:
    xorl %ecx, %ecx
    xorl %edx, %edx
    movl $1, %eax
    EXPECT de, 0, 0, fault, divl %ecx
    EXPECT db-int1, 1, 0, trap, .byte 0xf1
    EXPECT bp, 3, 0, trap, int3
    EXPECT ud, 6, 0, fault, ud2
    movq %cr0, %rax
    orq $8, %rax
    movq %rax, %cr0
    EXPECT nm, 7, 0, fault, fld1
    clts
    // A data segment that is not present, a selector past the table, a stack address that is not one.
    movw $0x48, %ax
    EXPECT np, 11, 0x48, fault, movw %ax, %es
    movw $0x1230, %ax
    EXPECT gp-selector, 13, 0x1230, fault, movw %ax, %es
    movabsq $0x8000000000000000, %rbx
    EXPECT ss, 12, 0, fault, movl (%rbp,%rbx), %eax
    EXPECT gp-address, 13, 0, fault, movl (%rbx), %eax
    EXPECT gp-int, 13, 100 * 8 + 2, fault, int $100
    movabsq $0x200000000, %rbx
    EXPECT pf-read, 14, 0, fault, movl (%rbx), %eax
    cmpq %rbx, LASTCR2
    CHECK pf-cr2
    EXPECT pf-write, 14, 2, fault, movl %eax, 8(%rbx)
    leaq 8(%rbx), %rax
    cmpq %rax, LASTCR2
    CHECK pf-cr2-write
    // x87: divide by zero unmasked, seen by the next waiting instruction.
    movq %cr0, %rax
    orq $0x20, %rax
    movq %rax, %cr0
    fninit
    pushq $0x37b
    fldcw (%rsp)
    popq %rax
    fld1
    fldz
    fdivrp %st, %st(1)
    EXPECT mf, 16, 0, fault, fwait
    fninit
    // SSE the same, at once.
    pushq $0x1d80
    ldmxcsr (%rsp)
    popq %rax
    movl $0x3f800000, %eax
    movd %eax, %xmm0
    xorps %xmm1, %xmm1
    EXPECT xm, 19, 0, fault, divss %xmm1, %xmm0
    // #TS: an IST past the end of the TSS. EXT is set: an exception was being delivered.
    movb $1, IDT + 6 * 16 + 4
    movw $SMALLTSS, %ax
    ltr %ax
    EXPECT ts, 10, SMALLTSS + 1, fault, ud2
    andb $0xfd, A(Lgdt) + TSSSEL + 5
    movw $TSSSEL, %ax
    ltr %ax
    // On the IST stack: five words of frame and the stub's two below its top.
    EXPECT ist, 6, 0, fault, ud2
    cmpq $(IST1 - 56), LASTFRAME
    CHECK ist-stack
    movb $0, IDT + 6 * 16 + 4
    // A page fault with no page fault gate: a double fault, on the IST stack.
    movb $1, IDT + 8 * 16 + 4
    andb $0x7f, IDT + 14 * 16 + 5
    movabsq $0x200000000, %rbx
    movq $-1, LASTVEC
    movq $A(1f), RESUME
    movl (%rbx), %eax
1:  cmpq $8, LASTVEC
    jne 2f
    cmpq $0, LASTERR
    jne 2f
    cmpq $(IST1 - 56), LASTFRAME
2:  CHECK df
    orb $0x80, IDT + 14 * 16 + 5

    // Ring 3. INT 0x80 comes back.
    movq %rsp, KSP
    pushq $UDATA
    pushq $USTACK
    pushq $0x202
    pushq $UCODE
    pushq $A(Luser)
    iretq
Luser:
    EXPECT user-cli, 13, 0, fault, cli
    cmpq $UCODE, LASTCS
    CHECK user-cs
    cmpq $(RSP0 - 56), LASTFRAME
    CHECK user-rsp0
    EXPECT user-ud, 6, 0, fault, ud2
    EXPECT user-hlt, 13, 0, fault, hlt
    EXPECT user-int, 13, 0x72, fault, int $14
    xorl %ecx, %ecx
    EXPECT user-de, 0, 0, fault, divl %ecx
    movabsq $0x200000000, %rbx
    EXPECTPF user-pf, 6, %rbx, movl %eax, (%rbx)
    // Supervisor pages: the second GiB.
    andb $0xfb, PDPT + 8
    EXPECTPF user-pf-supervisor, 5, $0x40000000, movl 0x40000000, %eax
    movq $A(Lkernel), RESUME
    int $0x80
Lkernel:
    movl $A(Ldonetext), %esi
    call Lprint
    // No IDT at all: the fault cannot be delivered, nor the double fault.
    pushq $0
    pushq $0
    lidt (%rsp)
    ud2
