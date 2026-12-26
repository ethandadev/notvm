// Lines through the I/O APIC, pulled from outside: the kernel prints and sleeps, and the test moves a
// line before it goes on. Line 5 is level-triggered, 6 edge-triggered, 7 level-triggered and active low.

#include "long.inc"

#define LAPIC 0xfee00000
#define IOAPIC 0xfec00000
#define EOI (LAPIC + 0xb0)
#define SVR (LAPIC + 0xf0)

#define EDGES 0x6000
#define LEVELS 0x6008
#define LOWS 0x6010
// Line 5's entry as its handler found it first.
#define INSERVICE 0x6018

#define LEVEL 0x8000
#define ACTIVELOW 0x2000
#define MASKED 0x10000

// %r15 and %r14 hold the two chips' pages.
.macro ENTRY line, value
    movl $(0x10 + 2 * \line), (%r14)
    movl $\value, 0x10(%r14)
.endm

.code64
main:
    movl $LAPIC, %r15d
    movl $IOAPIC, %r14d
    xorl %eax, %eax
    movl $0x6000, %edi
    movl $(0x100 / 4), %ecx
    rep stosl
    movl $0x45, %edi
    movl $A(Llevel), %esi
    movb $0x8e, %dl
    call Lgate
    movl $0x46, %edi
    movl $A(Ledge), %esi
    call Lgate
    movl $0x47, %edi
    movl $A(Llow), %esi
    call Lgate
    movl $0x1ff, 0xf0(%r15)

    movl $1, (%r14)
    movl 0x10(%r14), %eax
    cmpl $0x170011, %eax
    CHECK ioapic-version
    ENTRY 5, (LEVEL + 0x45)
    ENTRY 6, 0x46
    movl $A(Lready), %esi
    call Lprint

    // The test raises line 6.
    sti
    hlt
    cmpq $1, EDGES
    CHECK edge-rise
    // It says the line is up again, which is no rise, then lowers and raises it.
    hlt
    cmpq $2, EDGES
    CHECK edge-again

    // The test raises line 5, which stays up: it comes again at once after EOI.
    hlt
    cmpq $2, LEVELS
    CHECK level-sent-again
    testl $0x4000, INSERVICE
    setnz %al
    cmpb $1, %al
    CHECK remote-irr-set
    movl $(0x10 + 2 * 5), (%r14)
    testl $0x4000, 0x10(%r14)
    CHECK remote-irr-cleared
    // Unmasked while the line is still up.
    ENTRY 5, (LEVEL + 0x45)
    cmpq $3, LEVELS
    CHECK level-unmasked
    movl $A(Llower), %esi
    call Lprint
    // The test lowers line 5 and pulses line 6.
    hlt
    ENTRY 5, (LEVEL + 0x45)
    nop
    cmpq $3, LEVELS
    CHECK level-down-quiet
    cmpq $3, EDGES
    CHECK edge-wakes

    // A wire nothing drives is down: for an active low entry that asks for service.
    ENTRY 7, (LEVEL + ACTIVELOW + 0x47)
    nop
    cmpq $1, LOWS
    CHECK active-low
    jmp Ldone
Lready:
    .asciz "ready\n"
Llower:
    .asciz "lower\n"

Ledge:
    incq EDGES
    movl $0, EOI - LAPIC(%r15)
    iretq

// The second time and after, mask the line before ending it.
Llevel:
    pushq %rax
    incq LEVELS
    movl $(0x10 + 2 * 5), (%r14)
    cmpq $1, LEVELS
    jne 1f
    movl 0x10(%r14), %eax
    movl %eax, INSERVICE
    jmp 2f
1:  movl $(MASKED + LEVEL + 0x45), 0x10(%r14)
    // Masking keeps what is in service; EOI ends it.
2:  movl $0, EOI - LAPIC(%r15)
    popq %rax
    iretq

Llow:
    incq LOWS
    movl $(0x10 + 2 * 7), (%r14)
    movl $MASKED, 0x10(%r14)
    movl $0, EOI - LAPIC(%r15)
    iretq
