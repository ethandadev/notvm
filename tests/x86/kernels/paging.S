// 4-level paging: pages of 4 KiB, 2 MiB and 1 GiB, the rights NX, WP, SMEP and SMAP, the accessed and
// dirty bits, and translations kept until INVLPG or CR3 forgets them.
//
// The first GiB is mapped onto itself in 4 KiB pages up to 2 MiB and in 2 MiB pages above; virtual
// 0x400000 to 0x600000 is physical 0x200000. The second GiB and the fourth, where the local APIC is, are
// pages of 1 GiB onto the first and onto themselves, so 0x40000000 + p is another way to physical p.

#include "long.inc"

#define P4 0x20000
#define P3 0x21000
#define P2 0x22000
#define P1 0x23000
#define ALIAS 0x40000000
#define PTE(va) (P1 + ((va) >> 12) * 8)

.code64
main:
    movl $P4, %edi
    xorl %eax, %eax
    movl $(0x4000 / 4), %ecx
    rep stosl
    movq $(P3 + 7), P4
    movq $(P2 + 7), P3
    movq $0x87, P3 + 8
    movl $0xc0000087, %eax
    movq %rax, P3 + 24
    movq $(P1 + 7), P2
    movl $1, %ecx
1:  movl %ecx, %eax
    shll $21, %eax
    orl $0x83, %eax
    movq %rax, P2(,%rcx,8)
    incl %ecx
    cmpl $512, %ecx
    jne 1b
    movq $0x200083, P2 + 2 * 8
    xorl %ecx, %ecx
1:  movl %ecx, %eax
    shll $12, %eax
    orl $3, %eax
    movq %rax, P1(,%rcx,8)
    incl %ecx
    cmpl $512, %ecx
    jne 1b
    movq $P4, %rax
    movq %rax, %cr3

    movl $0x11223344, 0x100010
    cmpl $0x11223344, ALIAS + 0x100010
    CHECK page-4k
    movl $0x55667788, ALIAS + 0x101000
    cmpl $0x55667788, 0x101000
    CHECK page-1g
    movl $0x99aabbcc, 0x400010
    cmpl $0x99aabbcc, ALIAS + 0x200010
    CHECK page-2m
    // The accessed bit of an entry on the way down, and the dirty bit of the 2 MiB page.
    movq P2 + 2 * 8, %rax
    andl $0x60, %eax
    cmpl $0x60, %eax
    CHECK page-2m-accessed-dirty

    // Not present.
    movq $0, PTE(0x102000)
    invlpg 0x102000
    EXPECT not-present, 14, 0, fault, movl 0x102008, %eax
    cmpq $0x102008, LASTCR2
    CHECK not-present-cr2
    EXPECTPF not-present-write, 2, $0x102000, movl %eax, 0x102000
    movq $0x102003, PTE(0x102000)

    // A reserved bit.
    movabsq $0x8000000102003, %rax
    movq %rax, PTE(0x102000)
    invlpg 0x102000
    EXPECTPF reserved, 9, $0x102004, movl 0x102004, %eax

    // NX: a reserved bit until EFER.NXE, then a bit that forbids fetching.
    movabsq $0x8000000000102003, %rax
    movq %rax, PTE(0x102000)
    invlpg 0x102000
    EXPECTPF nx-reserved, 9, $0x102008, movl 0x102008, %eax
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x800, %eax
    wrmsr
    movb $0xc3, 0x102000
    movl $0x102000, %ebx
    movq %rsp, %rbp
    movq $-1, LASTVEC
    movq $A(1f), RESUME
    call *%rbx
1:  movq %rbp, %rsp
    cmpq $14, LASTVEC
    jne 2f
    cmpq $0x11, LASTERR
    jne 2f
    cmpq %rbx, LASTRIP
    jne 2f
    cmpq %rbx, LASTCR2
2:  CHECK nx-fetch
    movq $0x102003, PTE(0x102000)
    invlpg 0x102000
    movq $-1, LASTVEC
    call *%rbx
    cmpq $-1, LASTVEC
    CHECK nx-off-runs

    // WP: without it the supervisor writes a read-only page.
    movq $0x103001, PTE(0x103000)
    invlpg 0x103000
    movq $-1, LASTVEC
    movl $1, 0x103000
    cmpq $-1, LASTVEC
    CHECK wp-off-writes
    movq %cr0, %rax
    orq $0x10000, %rax
    movq %rax, %cr0
    EXPECTPF wp-fault, 3, $0x103000, movl $2, 0x103000
    cmpl $1, 0x103000
    CHECK wp-unchanged

    // Accessed on a read, dirty only on a write.
    movq $0x106003, PTE(0x106000)
    invlpg 0x106000
    movl 0x106000, %eax
    movq PTE(0x106000), %rax
    andl $0x60, %eax
    cmpl $0x20, %eax
    CHECK accessed
    movl $1, 0x106000
    movq PTE(0x106000), %rax
    andl $0x60, %eax
    cmpl $0x60, %eax
    CHECK dirty
    movl $0x100000 + 3, %eax
    movq %rax, PTE(0x106000)
    invlpg 0x106000
    movl $1, 0x106000
    movq PTE(0x106000), %rax
    andl $0x60, %eax
    cmpl $0x60, %eax
    CHECK accessed-dirty-at-once

    // A translation is kept, so a changed entry is not seen until INVLPG.
    movl $0xaaaa, ALIAS + 0x100000
    movl $0xbbbb, ALIAS + 0x101000
    movq $0x100003, PTE(0x104000)
    invlpg 0x104000
    cmpl $0xaaaa, 0x104000
    CHECK before-change
    movq $0x101003, PTE(0x104000)
    cmpl $0xaaaa, 0x104000
    CHECK stale-entry
    invlpg 0x104000
    cmpl $0xbbbb, 0x104000
    CHECK invlpg
    // CR3 forgets all but global pages; INVLPG those too.
    movq %cr4, %rax
    orq $0x80, %rax
    movq %rax, %cr4
    movq $0x100103, PTE(0x104000)
    invlpg 0x104000
    cmpl $0xaaaa, 0x104000
    CHECK global-read
    movq $0x101003, PTE(0x104000)
    movq %cr3, %rax
    movq %rax, %cr3
    cmpl $0xaaaa, 0x104000
    CHECK global-kept
    invlpg 0x104000
    cmpl $0xbbbb, 0x104000
    CHECK global-invlpg
    movq $0x100003, PTE(0x104000)
    movq %cr3, %rax
    movq %rax, %cr3
    cmpl $0xaaaa, 0x104000
    CHECK cr3-forgets

    // SMEP and SMAP: the supervisor at a user page.
    movb $0xc3, ALIAS + 0x105000
    movq $0x105007, PTE(0x105000)
    invlpg 0x105000
    movl $0x105000, %ebx
    call *%rbx
    movq %cr4, %rax
    orq $0x100000, %rax
    movq %rax, %cr4
    movq %rsp, %rbp
    movq $-1, LASTVEC
    movq $A(1f), RESUME
    call *%rbx
1:  movq %rbp, %rsp
    cmpq $14, LASTVEC
    jne 2f
    cmpq $0x11, LASTERR
    jne 2f
    cmpq %rbx, LASTRIP
    jne 2f
    cmpq %rbx, LASTCR2
2:  CHECK smep
    movl 0x105000, %eax
    cmpb $0xc3, %al
    CHECK smap-off-reads
    movq %cr4, %rax
    orq $0x200000, %rax
    movq %rax, %cr4
    EXPECTPF smap-read, 1, $0x105000, movl 0x105000, %eax
    EXPECTPF smap-write, 3, $0x105004, movl %eax, 0x105004
    stac
    movq $-1, LASTVEC
    movl %eax, 0x105004
    movl 0x105004, %eax
    cmpq $-1, LASTVEC
    CHECK stac
    clac
    EXPECTPF clac, 1, $0x105000, movl 0x105000, %eax
    jmp Ldone
