// The local APIC: its timer in the three modes, STI and HLT, nesting by priority and the task priority
// through both of its names. Time is counted in instructions, so the bounds are close.
//
// Every interrupt handler writes its vector into a log, keeps where it came from and ends it.

#include "long.inc"

#define LAPIC 0xfee00000
#define TPR (LAPIC + 0x80)
#define PPR (LAPIC + 0xa0)
#define EOI (LAPIC + 0xb0)
#define SVR (LAPIC + 0xf0)
#define ICR (LAPIC + 0x300)
#define LVT (LAPIC + 0x320)
#define INITIAL (LAPIC + 0x380)
#define CURRENT (LAPIC + 0x390)
#define DIVIDE (LAPIC + 0x3e0)
#define DEADLINE 0x6e0

#define SELF 0x40000
#define ONESHOT 0x20
#define PERIODIC 0x20020
#define DEADLINEMODE 0x40020

// How many interrupts have come, their vectors in turn, and the RIP the last one interrupted.
#define COUNT 0x6000
#define FROM 0x6008
#define SEEN 0x6010
#define PPRSEEN 0x6018
#define LOG 0x6100

// An address above 2 GiB cannot stand in an instruction: the local APIC's page is kept in %r15.
#define L(r) (r - LAPIC)(%r15)

.macro FORGET
    movq $(0), COUNT
    movq $(0), LOG
    movq $(0), LOG + 8
.endm

// The log, as bytes from the first, is `want`.
.macro LOGGED name, want
    movabsq $\want, %rax
    cmpq %rax, LOG
    CHECK \name
.endm

// %rbx takes the time-stamp counter.
.macro NOW
    rdtsc
    shlq $(32), %rdx
    orq %rdx, %rax
    movq %rax, %rbx
.endm

// The time since NOW lies in [from, from + 100).
.macro TOOK name, from
    rdtsc
    shlq $(32), %rdx
    orq %rdx, %rax
    subq %rbx, %rax
    subq $\from, %rax
    cmpq $(100), %rax
    setb %al
    cmpb $(1), %al
    CHECK \name
.endm

.code64
main:
    movl $LAPIC, %r15d
    xorl %eax, %eax
    movl $0x6000, %edi
    movl $(0x1000 / 4), %ecx
    rep stosl
    movl $0x20, %edi
    movl $A(Lhandler20), %esi
    movb $0x8e, %dl
    call Lgate
    movl $0x21, %edi
    movl $A(Lhandler21), %esi
    call Lgate
    movl $0x25, %edi
    movl $A(Lhandler25), %esi
    call Lgate
    movl $0x30, %edi
    movl $A(Lhandler30), %esi
    call Lgate
    movl $0x31, %edi
    movl $A(Lhandler31), %esi
    call Lgate
    movl $0x50, %edi
    movl $A(Lhandler50), %esi
    call Lgate

    movl L(LAPIC + 0x30), %eax
    cmpl $0x50014, %eax
    CHECK version
    movl $1, %eax
    cpuid
    andl $(1 << 24), %ecx
    cmpl $(1 << 24), %ecx
    CHECK cpuid-deadline
    movl $0x1ff, L(SVR)

    // One-shot, divided by 1.
    movl $0xb, L(DIVIDE)
    movl $ONESHOT, L(LVT)
    FORGET
    NOW
    movl $10000, L(INITIAL)
    sti
    hlt
    TOOK oneshot-time, 10000
    cmpq $1, COUNT
    CHECK oneshot-once
    cmpl $0, L(CURRENT)
    CHECK oneshot-stops
    cli
    movl $1000000, L(INITIAL)
    movl L(CURRENT), %eax
    cmpl $(1000000 - 1), %eax
    CHECK current-count
    movl $0, L(INITIAL)
    // Divided by 16.
    movl $0x3, L(DIVIDE)
    NOW
    movl $1000, L(INITIAL)
    sti
    hlt
    TOOK divider, 16000
    movl $0xb, L(DIVIDE)

    // Periodic.
    movl $PERIODIC, L(LVT)
    FORGET
    NOW
    movl $5000, L(INITIAL)
1:  hlt
    cmpq $3, COUNT
    jb 1b
    TOOK periodic-time, 15000
    movl $0, L(INITIAL)
    FORGET
    movl $1000, %ecx
1:  loop 1b
    cmpq $0, COUNT
    CHECK periodic-stopped

    // TSC deadline.
    movl $DEADLINEMODE, L(LVT)
    FORGET
    NOW
    leaq 20000(%rbx), %rax
    movq %rax, %rsi
    movq %rax, %rdx
    shrq $32, %rdx
    movl $DEADLINE, %ecx
    wrmsr
    rdmsr
    shlq $32, %rdx
    orq %rdx, %rax
    cmpq %rsi, %rax
    CHECK deadline-reads-back
    hlt
    TOOK deadline-time, 20000
    cmpq $1, COUNT
    CHECK deadline-once
    movl $DEADLINE, %ecx
    rdmsr
    orl %edx, %eax
    CHECK deadline-reads-zero
    // One already past arrives before the next instruction.
    FORGET
    movl $1, %eax
    xorl %edx, %edx
    movl $DEADLINE, %ecx
    wrmsr
1:  movq COUNT, %rax
    cmpq $1, %rax
    CHECK deadline-past
    cmpq $A(1b), FROM
    CHECK deadline-past-at-once

    // A masked timer says nothing, then or later.
    movl $(0x10000 + ONESHOT), L(LVT)
    FORGET
    movl $100, L(INITIAL)
    movl $1000, %ecx
1:  loop 1b
    movl $ONESHOT, L(LVT)
    cmpq $0, COUNT
    CHECK masked-timer

    // STI holds off for one instruction: HLT is woken by what already waited.
    cli
    FORGET
    movl $(SELF + 0x20), L(ICR)
    sti
    hlt
1:  cmpq $1, COUNT
    CHECK sti-hlt
    cmpq $A(1b), FROM
    CHECK sti-hlt-after
    cli
    FORGET
    movl $(SELF + 0x20), L(ICR)
    sti
    movl $1, %eax
1:  cmpq $A(1b), FROM
    CHECK sti-shadow
    // POPF does not.
    cli
    FORGET
    movl $(SELF + 0x20), L(ICR)
    pushfq
    orq $0x200, (%rsp)
    popfq
1:  cmpq $A(1b), FROM
    CHECK popf-at-once
    // IRET neither, and a self IPI with IF set comes at once.
    FORGET
    movl $(SELF + 0x20), L(ICR)
1:  cmpq $A(1b), FROM
    CHECK self-ipi-at-once

    // The task priority by its register.
    FORGET
    movl $0x20, L(TPR)
    movl $(SELF + 0x21), L(ICR)
    nop
    cmpq $0, COUNT
    CHECK tpr-holds
    movq %cr8, %rax
    cmpq $2, %rax
    CHECK tpr-shows-in-cr8
    movl $0, L(TPR)
1:  cmpq $A(1b), FROM
    CHECK tpr-lowered
    // And by CR8.
    FORGET
    movl $2, %eax
    movq %rax, %cr8
    movl $(SELF + 0x21), L(ICR)
    nop
    cmpq $0, COUNT
    CHECK cr8-holds
    cmpl $0x20, L(TPR)
    CHECK cr8-shows-in-tpr
    xorl %eax, %eax
    movq %rax, %cr8
1:  cmpq $A(1b), FROM
    CHECK cr8-lowered
    cmpq $1, COUNT
    CHECK cr8-once
    // A timer under CR8, and an exception that does not care.
    FORGET
    movl $2, %eax
    movq %rax, %cr8
    movl $100, L(INITIAL)
    movl $1000, %ecx
1:  loop 1b
    cmpq $0, COUNT
    CHECK cr8-holds-timer
    EXPECT cr8-exception, 6, 0, fault, ud2
    xorl %eax, %eax
    movq %rax, %cr8
    cmpq $1, COUNT
    CHECK cr8-gives-timer

    // Nesting: the handler of 0x30 allows interrupts, sends itself a higher, an equal and a lower class,
    // and sleeps for the timer. 0x50 and the timer's 0x50 nest; 0x31 and 0x25 wait for its end.
    FORGET
    movl $0x50, L(LVT)
    movl $(SELF + 0x30), L(ICR)
    nop
    // In turn: 30 entered, 50, the timer's 50, 30 left (80), 31, 25.
    LOGGED nesting, 0x253180505030
    cmpl $0x50, PPRSEEN
    CHECK ppr-in-service
    cmpl $0, L(PPR)
    CHECK ppr-after
    jmp Ldone

// Log the vector in %al and keep what was interrupted.
Lnote:
    pushq %rbx
    movq COUNT, %rbx
    movb %al, LOG(%rbx)
    incq COUNT
    movq 24(%rsp), %rbx
    movq %rbx, FROM
    popq %rbx
    ret

.macro HANDLER vector
Lhandler\vector:
    pushq %rax
    movb $(0x\vector), %al
    call Lnote
    movl $(0), L(EOI)
    popq %rax
    iretq
.endm
    HANDLER 20
    HANDLER 21
    HANDLER 25
    HANDLER 31

Lhandler50:
    pushq %rax
    movl L(PPR), %eax
    movl %eax, PPRSEEN
    movb $0x50, %al
    call Lnote
    movl $0, L(EOI)
    popq %rax
    iretq

Lhandler30:
    pushq %rax
    movb $0x30, %al
    call Lnote
    sti
    movl $(SELF + 0x25), L(ICR)
    movl $(SELF + 0x31), L(ICR)
    movl $(SELF + 0x50), L(ICR)
    nop
    movl $500, L(INITIAL)
    hlt
    cli
    movb $0x80, %al
    call Lnote
    movl $0, L(EOI)
    popq %rax
    iretq
