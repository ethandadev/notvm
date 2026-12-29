// The PCI bus and the NVMe drive in slot 1, as a driver uses them: by messages, then by its line. The disk is made
// by the test: block n is filled with 32-bit words n << 16 | index, but for blocks 8 and 16, which begin with a
// function that answers 1 and one that answers 2.

#include "devices.h"

#define SLOT 1
#define LINE 16
#define ADMIN 0 // Vector numbers.
#define IO 1
#define PIN 2

#define ASQ 0x100000
#define ACQ 0x101000
#define SQ 0x102000
#define CQ 0x103000
#define LIST 0x104000
#define SQ2 0x105000
#define DATA 0x200000
#define CODE 0x300000
// Few enough that the queues go round.
#define ENTRIES 8

#define ADMIN_QUEUE 0
#define IO_QUEUE 1
// For each queue: its tail, its head, the phase it waits for, and commands given.
#define TAIL(q) R32(0x7000 + 32 * (q))
#define HEAD(q) R32(0x7004 + 32 * (q))
#define PHASE(q) R32(0x7008 + 32 * (q))
#define GIVEN(q) R32(0x700c + 32 * (q))

static u64 submissions(int q) { return q ? SQ : ASQ; }
static u64 answers(int q) { return q ? CQ : ACQ; }

// Put a command into a queue without telling the drive.
static void put(int q, u32 opcode, u64 prp1, u64 prp2, u32 d10, u32 d11, u32 d12) {
    u64 at = submissions(q) + 64 * TAIL(q);
    clear(at, 64);
    R32(at) = opcode | GIVEN(q)++ << 16;
    R32(at + 4) = opcode == 6 && d10 == 1 ? 0 : 1;
    if (q == ADMIN_QUEUE && opcode != 6)
        R32(at + 4) = 0;
    R64(at + 24) = prp1;
    R64(at + 32) = prp2;
    R32(at + 40) = d10;
    R32(at + 44) = d11;
    R32(at + 48) = d12;
    TAIL(q) = (TAIL(q) + 1) % ENTRIES;
}

static void ring(u64 regs, int q) { R32(regs + 0x1000 + 8 * q) = TAIL(q); }

// Take one answer if there is one: its status, or -1. The number must be that of the oldest command open.
static int answer(u64 regs, int q, u32 number) {
    u64 at = answers(q) + 16 * HEAD(q);
    u32 last = R32(at + 12);
    if ((last >> 16 & 1) != PHASE(q))
        return -1;
    HEAD(q) = (HEAD(q) + 1) % ENTRIES;
    if (!HEAD(q))
        PHASE(q) ^= 1;
    R32(regs + 0x1004 + 8 * q) = HEAD(q);
    return (last & 0xffff) == (number & 0xffff) ? last >> 17 : 0x7fff;
}

static int now(u64 regs, int q) {
    ring(regs, q);
    return answer(regs, q, GIVEN(q) - 1);
}

static int block_is(u64 at, u32 n) {
    for (u32 i = 0; i < 128; i++)
        if (R32(at + 4 * i) != (n << 16 | i))
            return 0;
    return 1;
}

static int blocks_are(u64 at, u32 first, u32 count) {
    for (u32 i = 0; i < count; i++)
        if (!block_is(at + 512 * i, first + i))
            return 0;
    return 1;
}

// Switch the controller off, then on with empty admin queues and one pair of I/O queues.
static int start(u64 regs, u32 vector) {
    R32(regs + 0x14) = 0;
    while (R32(regs + 0x1c) & 1)
        ;
    clear(0x7000, 64);
    clear(ASQ, 0x4000);
    PHASE(0) = PHASE(1) = 1;
    R32(regs + 0x24) = (ENTRIES - 1) << 16 | (ENTRIES - 1);
    R64(regs + 0x28) = ASQ;
    R64(regs + 0x30) = ACQ;
    R32(regs + 0x14) = 4 << 20 | 6 << 16 | 1;
    while (!(R32(regs + 0x1c) & 1))
        ;
    // The completion queue with interrupts, then the submission queue; both in one piece of memory.
    put(ADMIN_QUEUE, 5, CQ, 0, (ENTRIES - 1) << 16 | 1, vector << 16 | 3, 0);
    int ok = now(regs, ADMIN_QUEUE) == 0;
    put(ADMIN_QUEUE, 1, SQ, 0, (ENTRIES - 1) << 16 | 1, 1 << 16 | 1, 0);
    return ok && now(regs, ADMIN_QUEUE) == 0;
}

// Read (2) or write (1) `count` blocks.
static int transfer(u64 regs, u32 opcode, u64 prp1, u64 prp2, u32 block, u32 count) {
    put(IO_QUEUE, opcode, prp1, prp2, block, 0, count - 1);
    return now(regs, IO_QUEUE);
}

static u32 call(u64 at) {
    u32 sum = 0;
    // Often enough to be translated.
    for (int i = 0; i < 200; i++) {
        u32 v;
        __asm__ volatile("call *%1" : "=a"(v) : "r"(at) : "rcx", "rdx", "memory", "cc");
        sum += v;
    }
    return sum;
}

void run(void) {
    apic_on();

    check("bridge", (R32(CONFIG(0, 8)) >> 8) == 0x060000);
    int same = 1;
    for (u32 slot = 0; slot < 32; slot++)
        for (u32 at = 0; at < 0x40; at += 4)
            same &= config_by_port(slot, at) == R32(CONFIG(slot, at));
    check("ports-as-memory", same);
    out32(0xcf8, 0x80000000u | SLOT << 11 | 8);
    check("ports-by-halves", in16(0xcfe) == 0x0108);
    check("drive", (R32(CONFIG(SLOT, 8)) >> 8) == 0x010802);
    check("nothing-there", R32(CONFIG(9, 0)) == ~0u && R32(ECAM + (SLOT << 15) + (1 << 12)) == ~0u);

    u64 regs = bar(SLOT, 0);
    // Sizing, and back.
    u32 low = R32(CONFIG(SLOT, 0x10));
    R32(CONFIG(SLOT, 0x10)) = ~0u;
    check("bar-size", (R32(CONFIG(SLOT, 0x10)) & ~15u) == 0xffffc000);
    R32(CONFIG(SLOT, 0x10)) = low;
    // Moved, the registers are where they went and nowhere else.
    u32 version = R32(regs + 8);
    R32(CONFIG(SLOT, 0x10)) = low + 0x1000000;
    check("bar-moved", version == 0x00010300 && R32(regs + 0x1000000 + 8) == version && R32(regs + 8) == ~0u);
    R32(CONFIG(SLOT, 0x10)) = low;
    R32(CONFIG(SLOT, 4)) = 0;
    check("memory-off", R32(regs + 8) == ~0u);
    R32(CONFIG(SLOT, 4)) = 6;

    // Messages: vector 0 of the drive to ADMIN, 1 to IO.
    u32 msix = capability(SLOT, 0x11);
    u64 table = regs + (R32(CONFIG(SLOT, msix + 4)) & ~7u);
    for (u32 v = 0; v < 2; v++) {
        R32(table + 16 * v) = LAPIC;
        R32(table + 16 * v + 4) = 0;
        R32(table + 16 * v + 8) = BASE_VECTOR + (v ? IO : ADMIN);
        R32(table + 16 * v + 12) = 0;
    }
    R32(CONFIG(SLOT, msix)) = 0x80000000;
    check("starts", start(regs, 1));
    let_in();
    check("admin-message", COUNT(ADMIN) == 1);

    put(ADMIN_QUEUE, 6, DATA, 0, 1, 0, 0);
    check("identify", now(regs, ADMIN_QUEUE) == 0 && R8(DATA + 4) == 'P' && R8(DATA + 5) == 'C');
    let_in();

    check("read", transfer(regs, 2, DATA, 0, 3, 1) == 0 && block_is(DATA, 3));
    check("not-yet", COUNT(IO) == 0);
    wait_for(IO, 1);
    check("message", COUNT(IO) == 1);
    // From the middle of a page over into a second one.
    check("two-pages", transfer(regs, 2, DATA + 0xe00, DATA + 0x5000, 20, 3) == 0 &&
          block_is(DATA + 0xe00, 20) && blocks_are(DATA + 0x5000, 21, 2));
    // 64 KiB by a list of pages that go backwards.
    for (u32 i = 0; i < 15; i++)
        R64(LIST + 8 * i) = DATA + 0x1f000 - 0x1000 * i;
    int listed = transfer(regs, 2, DATA + 0x10000, LIST, 100, 128) == 0 && blocks_are(DATA + 0x10000, 100, 8);
    for (u32 i = 0; i < 15; i++)
        listed &= blocks_are(DATA + 0x1f000 - 0x1000 * i, 108 + 8 * i, 8);
    check("list", listed);
    let_in();

    // Several commands behind one ring of the bell are answered in their order.
    u32 first = GIVEN(IO_QUEUE);
    for (u32 i = 0; i < 5; i++)
        put(IO_QUEUE, 2, DATA + 0x1000 * i, 0, 40 + i, 0, 0);
    ring(regs, IO_QUEUE);
    int order = 1;
    for (u32 i = 0; i < 5; i++)
        order &= answer(regs, IO_QUEUE, first + i) == 0 && block_is(DATA + 0x1000 * i, 40 + i);
    check("in-order", order && answer(regs, IO_QUEUE, 0) == -1);

    // More commands than there is room for answers: the rest come when the first are taken.
    put(ADMIN_QUEUE, 1, SQ2, 0, (ENTRIES - 1) << 16 | 2, 1 << 16 | 1, 0);
    int room = now(regs, ADMIN_QUEUE) == 0;
    let_in();
    first = GIVEN(IO_QUEUE);
    for (u32 i = 0; i < ENTRIES - 1; i++)
        put(IO_QUEUE, 2, DATA + 0x1000 * i, 0, 50 + i, 0, 0);
    // The same commands in a second queue, with the first answers' numbers after theirs.
    for (u32 i = 0; i < 2; i++) {
        clear(SQ2 + 64 * i, 64);
        R32(SQ2 + 64 * i) = 2 | (first + ENTRIES - 1 + i) << 16;
        R32(SQ2 + 64 * i + 4) = 1;
        R64(SQ2 + 64 * i + 24) = DATA + 0x8000 + 0x1000 * i;
        R32(SQ2 + 64 * i + 40) = 60 + i;
    }
    ring(regs, IO_QUEUE);
    R32(regs + 0x1010) = 2;
    R32(DATA + 0x8000) = R32(DATA + 0x9000) = 0;
    room &= R32(DATA + 0x8000) == 0;
    for (u32 i = 0; i < ENTRIES + 1; i++)
        room &= answer(regs, IO_QUEUE, first + i) == 0;
    GIVEN(IO_QUEUE) += 2;
    for (u32 i = 0; i < ENTRIES - 1; i++)
        room &= block_is(DATA + 0x1000 * i, 50 + i);
    check("no-room", room && block_is(DATA + 0x8000, 60) && block_is(DATA + 0x9000, 61));

    // Written, flushed and read back somewhere else.
    for (u32 i = 0; i < 128; i++)
        R32(DATA + 4 * i) = 901u << 16 | i;
    int wrote = transfer(regs, 1, DATA, 0, 900, 1) == 0;
    put(IO_QUEUE, 0, 0, 0, 0, 0, 0);
    wrote &= now(regs, IO_QUEUE) == 0;
    check("write", wrote && transfer(regs, 2, DATA + 0x8000, 0, 900, 1) == 0 && block_is(DATA + 0x8000, 901));
    check("past-the-end", transfer(regs, 2, DATA, 0, 1u << 30, 1) == 0x80);

    // The drive writes over code that has run, once in the page's first bytes and once by a list.
    int fresh = 1;
    for (int i = 0; i < 4; i++) {
        fresh &= transfer(regs, 2, CODE, 0, 8, 1) == 0 && call(CODE) == 200;
        fresh &= transfer(regs, 2, CODE, 0, 16, 1) == 0 && call(CODE) == 400;
    }
    check("new-code", fresh);
    fresh = transfer(regs, 2, CODE, 0, 8, 1) == 0 && call(CODE) == 200;
    R64(LIST) = DATA + 0x1000;
    R64(LIST + 8) = CODE;
    // Blocks 0 to 23: the third page begins with block 16.
    fresh &= transfer(regs, 2, DATA, LIST, 0, 24) == 0 && call(CODE) == 400;
    check("new-code-by-list", fresh);
    let_in();

    // Masked, a message waits.
    u64 before = COUNT(IO);
    R32(table + 16 + 12) = 1;
    transfer(regs, 2, DATA, 0, 1, 1);
    let_in();
    int held = COUNT(IO) == before;
    R32(table + 16 + 12) = 0;
    let_in();
    check("masked-message", held && COUNT(IO) == before + 1);

    // Without messages: the line, which comes again until the drive is told to hold it or the answers are taken.
    R32(CONFIG(SLOT, msix)) = 0;
    R32(regs + 0x0c) = ~0u;
    check("starts-again", start(regs, 0));
    line_on(LINE, PIN);
    let_in();
    check("line-masked", COUNT(PIN) == 0);
    int took = 1;
    for (int q = 0; q < 2; q++)
        while (answer(regs, q, 0) != -1)
            ;
    MASK_AT(PIN) = regs + 0x0c;
    R32(regs + 0x10) = ~0u;
    let_in();
    check("line-quiet", COUNT(PIN) == 0);
    put(IO_QUEUE, 2, DATA, 0, 5, 0, 0);
    ring(regs, IO_QUEUE);
    let_in();
    check("line", COUNT(PIN) == 1);
    R32(regs + 0x10) = 1;
    let_in();
    check("line-again", COUNT(PIN) == 2);
    took &= answer(regs, IO_QUEUE, GIVEN(IO_QUEUE) - 1) == 0 && block_is(DATA, 5);
    R32(regs + 0x10) = 1;
    let_in();
    check("line-ends", took && COUNT(PIN) == 2);
    line_off(LINE);
}
