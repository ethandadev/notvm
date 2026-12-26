// What the 64-bit kernels share. Each is loaded at BASE and entered there in 32-bit protected mode with
// flat segments and paging off; it prints on port 0x3f8 one line a check, "name ok" or "name FAIL", then
// "done". This brings it to 64-bit mode with the first 4 GiB mapped onto themselves in user pages of
// 1 GiB, a GDT, a TSS and an IDT whose first 32 gates record what arrived and go on at RESUME. The kernel
// then has its `main`.

#define BASE 0x10000
#define A(label) (label - Lstart + BASE)

// Page tables, TSS, IDT, variables and the tops of the stacks.
#define PML4 0x1000
#define PDPT 0x2000
#define TSS 0x3000
#define IDT 0x4000
#define LASTVEC 0x5000
#define LASTERR 0x5008
#define LASTRIP 0x5010
#define LASTCS 0x5018
#define LASTFRAME 0x5020
#define LASTCR2 0x5028
#define RESUME 0x5030
#define KSP 0x5038
#define STACK 0x80000
#define IST1 0x90000
#define RSP0 0xa0000
#define USTACK 0xb0000

#define KCODE 0x08
#define KDATA 0x10
#define UDATA 0x1b
#define UCODE 0x23
#define TSSSEL 0x28
#define SMALLTSS 0x38

// Say "name ok" if the flags say equal, else "name FAIL". Takes %al and %rsi.
.macro CHECK name
    sete %al
    movl $A(667f), %esi
    call Lcheck
    jmp 668f
667: .asciz "\name"
668:
.endm

// Run one instruction that must raise `vec` with error code `err`, saving its own address (`at` fault)
// or the next one's (`at` trap).
.macro EXPECT name, vec, err, at, instr:vararg
    movq $-1, LASTVEC
    movq $A(665f), RESUME
664: \instr
665: cmpq $\vec, LASTVEC
    jne 666f
    cmpq $\err, LASTERR
    jne 666f
    .ifc \at, trap
    cmpq $A(665b), LASTRIP
    .else
    cmpq $A(664b), LASTRIP
    .endif
666: CHECK \name
.endm

// The same for a page fault, which must leave `addr` (an immediate or a register) in CR2 too.
.macro EXPECTPF name, err, addr, instr:vararg
    movq $-1, LASTVEC
    movq $A(665f), RESUME
664: \instr
665: cmpq $14, LASTVEC
    jne 666f
    cmpq $\err, LASTERR
    jne 666f
    cmpq $A(664b), LASTRIP
    jne 666f
    cmpq \addr, LASTCR2
666: CHECK \name
.endm

.text
.globl _start
_start:
Lstart:
.code32
    movl $STACK, %esp
    // Zero the tables and variables.
    xorl %eax, %eax
    movl $PML4, %edi
    movl $(0x5000 / 4), %ecx
    cld
    rep stosl
    movl $(PDPT + 7), PML4
    movl $0x87, PDPT
    movl $0x40000087, PDPT + 8
    movl $0x80000087, PDPT + 16
    movl $0xc0000087, PDPT + 24
    movl %cr4, %eax
    orl $0x20, %eax
    movl %eax, %cr4
    movl $PML4, %eax
    movl %eax, %cr3
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x100, %eax
    wrmsr
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    lgdtl A(Lgdtr)
    ljmpl $KCODE, $A(Llong)

.code64
Llong:
    movw $KDATA, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movl $STACK, %esp
    movq $RSP0, TSS + 4
    movq $IST1, TSS + 36
    movw $0x68, TSS + 0x66
    ltr A(Ltss_selector)
    xorl %ecx, %ecx
1:  movl %ecx, %edi
    movl %ecx, %esi
    shll $4, %esi
    addl $A(Lstubs), %esi
    movb $0x8e, %dl
    call Lgate
    incl %ecx
    cmpl $32, %ecx
    jne 1b
    // Back to ring 0 from ring 3.
    movl $0x80, %edi
    movl $A(Lback), %esi
    movb $0xee, %dl
    call Lgate
    lidt A(Lidtr)
    jmp main

// Set the gate of vector %edi to the handler at %esi, with type %dl and no IST.
Lgate:
    pushq %rax
    shll $4, %edi
    movl %esi, %eax
    andl $0xffff, %eax
    orl $(KCODE << 16), %eax
    movl %eax, IDT(%rdi)
    movzbl %dl, %eax
    shll $8, %eax
    movl %esi, IDT + 4(%rdi)
    movw %ax, IDT + 4(%rdi)
    movq $0, IDT + 8(%rdi)
    shrl $4, %edi
    popq %rax
    ret

// Print the text at %rsi.
Lprint:
    pushq %rax
    pushq %rdx
    movw $0x3f8, %dx
1:  lodsb
    testb %al, %al
    jz 2f
    outb %al, %dx
    jmp 1b
2:  popq %rdx
    popq %rax
    ret

Lcheck:
    pushq %rax
    call Lprint
    popq %rax
    movl $A(Lok), %esi
    testb %al, %al
    jnz Lprint
    movl $A(Lfail), %esi
    jmp Lprint
Lok:
    .asciz " ok\n"
Lfail:
    .asciz " FAIL\n"

// Print "done" and sleep for good.
Ldone:
    movl $A(Ldonetext), %esi
    call Lprint
    cli
    hlt
Ldonetext:
    .asciz "done\n"

// The first 32 vectors, 16 bytes each: an error code of 0 where the processor gives none.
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

Lexception:
    pushq %rax
    leaq 8(%rsp), %rax
    movq %rax, LASTFRAME
    movq 8(%rsp), %rax
    movq %rax, LASTVEC
    movq 16(%rsp), %rax
    movq %rax, LASTERR
    movq 24(%rsp), %rax
    movq %rax, LASTRIP
    movq 32(%rsp), %rax
    movq %rax, LASTCS
    movq %cr2, %rax
    movq %rax, LASTCR2
    movq RESUME, %rax
    movq %rax, 24(%rsp)
    popq %rax
    addq $16, %rsp
    iretq

// INT 0x80: go on at RESUME in ring 0 on the stack kept in KSP.
Lback:
    movq RESUME, %rax
    movq %rax, (%rsp)
    movq $KCODE, 8(%rsp)
    movq KSP, %rax
    movq %rax, 24(%rsp)
    movq $KDATA, 32(%rsp)
    iretq

    .balign 8
Lgdt:
    .quad 0
    .quad 0x00af9b000000ffff
    .quad 0x00cf93000000ffff
    .quad 0x00cff3000000ffff
    .quad 0x00affb000000ffff
    // The TSS at TSS, and one too short to hold an IST.
    .quad 0x0000890000000fff | (TSS << 16), 0
    .quad 0x0000890000000023 | (TSS << 16), 0
    // A data segment that is not there.
    .quad 0x00cf13000000ffff
Lgdtr:
    .word Lgdtr - Lgdt - 1
    .long A(Lgdt)
    .long 0
Lidtr:
    .word 256 * 16 - 1
    .quad IDT
Ltss_selector:
    .word TSSSEL
