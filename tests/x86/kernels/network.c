// The e1000 in slot 1 with the network of notvm's machines behind it, as a driver uses it. Frames come in while the
// processor sleeps; the test lets all that are on their way come before it goes on.

#include "devices.h"

#define SLOT 1
#define LINE 16
#define NET 0 // The vector's number.

#define TX_RING 0x100000
#define RX_RING 0x101000
#define SEND 0x110000
#define BUFFERS 0x200000 // One of 4 KiB for each descriptor.
#define CODE 0x300000
#define ENTRIES 8

#define CTRL 0x0
#define STATUS 0x8
#define ICR 0xc0
#define ICS 0xc8
#define IMS 0xd0
#define IMC 0xd8
#define RCTL 0x100
#define TCTL 0x400
#define RDBAL 0x2800
#define TDBAL 0x3800
#define RAL 0x5400

#define TX_TAIL R32(0x7000)

static void descriptor(u64 ring, u32 n, u64 at) {
    R64(ring + 16 * n) = at;
    R64(ring + 16 * n + 8) = 0;
}

static void ring(u64 regs, u64 low, u64 ring) {
    R32(regs + low) = (u32)ring;
    R32(regs + low + 4) = 0;
    R32(regs + low + 8) = 16 * ENTRIES;
    R32(regs + low + 0x10) = 0;
    R32(regs + low + 0x18) = 0;
}

static void put16(u64 at, u16 v) { R8(at) = v >> 8, R8(at + 1) = (u8)v; }

static u16 sum(u64 at, u32 bytes) {
    u32 s = 0;
    for (u32 i = 0; i < bytes; i += 2)
        s += R8(at + i) << 8 | R8(at + i + 1);
    while (s >> 16)
        s = (s & 0xffff) + (s >> 16);
    return ~s;
}

static void addresses(u64 at) {
    for (int i = 0; i < 6; i++) {
        R8(at + i) = 0xff;
        R8(at + 6 + i) = i == 0 ? 2 : i == 5 ? 1 : 0;
    }
}

// 10.0.2.x
static void address(u64 at, u8 x) { R8(at) = 10, R8(at + 1) = 0, R8(at + 2) = 2, R8(at + 3) = x; }

static u32 arp(u64 at) {
    clear(at, 64);
    addresses(at);
    put16(at + 12, 0x0806);
    put16(at + 14, 1);
    put16(at + 16, 0x0800);
    put16(at + 18, 0x0604);
    put16(at + 20, 1);
    for (int i = 0; i < 6; i++)
        R8(at + 22 + i) = R8(at + 6 + i);
    address(at + 28, 15);
    address(at + 38, 2);
    return 42;
}

// Ask the gateway for an echo of `bytes`, an even number, that begin with a function that answers `n`.
static u32 echo(u64 at, u32 n, u32 bytes) {
    clear(at, 64);
    addresses(at);
    put16(at + 12, 0x0800);
    R8(at + 14) = 0x45;
    put16(at + 16, 28 + bytes);
    R8(at + 22) = 64;
    R8(at + 23) = 1;
    address(at + 26, 15);
    address(at + 30, 2);
    put16(at + 24, sum(at + 14, 20));
    R8(at + 34) = 8;
    put16(at + 40, n);
    for (u32 i = 0; i < bytes; i++)
        R8(at + 42 + i) = (u8)(i + n);
    // mov eax, n; ret
    R8(at + 42) = 0xb8;
    for (int i = 0; i < 4; i++)
        R8(at + 43 + i) = n >> 8 * i;
    R8(at + 47) = 0xc3;
    put16(at + 36, sum(at + 34, 8 + bytes));
    return 42 + bytes;
}

// Give the card a frame to send, in two pieces.
static void send(u64 regs, u64 at, u32 bytes) {
    for (int half = 0; half < 2; half++) {
        u32 n = TX_TAIL;
        descriptor(TX_RING, n, half ? at + 20 : at);
        // The last of the frame, with a report.
        R32(TX_RING + 16 * n + 8) = half ? (bytes - 20) | 0x0b000000 : 20 | 0x02000000;
        TX_TAIL = (n + 1) % ENTRIES;
    }
    R32(regs + TDBAL + 0x18) = TX_TAIL;
}

static void idle(void) { __asm__ volatile("sti; hlt; cli" : : : "memory"); }

static int is_echo(u32 n, u32 number, u32 bytes) {
    u64 at = R64(RX_RING + 16 * n);
    int ok = (R64(RX_RING + 16 * n + 8) & 0x3ffffffff) == ((3ul << 32) | (42 + bytes)) && R8(at + 34) == 0 &&
             R8(at + 41) == number && R8(at + 33) == 15;
    for (u32 i = 6; i < bytes; i++)
        ok &= R8(at + 42 + i) == (u8)(i + number);
    return ok;
}

static u32 call(u64 at) {
    u32 all = 0;
    for (int i = 0; i < 200; i++) {
        u32 v;
        __asm__ volatile("call *%1" : "=a"(v) : "r"(at) : "rcx", "rdx", "memory", "cc");
        all += v;
    }
    return all;
}

void run(void) {
    apic_on();
    check("card", R32(CONFIG(SLOT, 0)) == 0x100e8086 && (R32(CONFIG(SLOT, 8)) >> 8) == 0x020000);
    R32(CONFIG(SLOT, 4)) = 7;
    u64 regs = bar(SLOT, 0);
    u16 ports = (u16)R32(CONFIG(SLOT, 0x18)) & ~3;
    check("address", R32(regs + RAL) == 2 && (R32(regs + RAL + 4) & 0xffff) == 0x0100);
    out32(ports, STATUS);
    check("ports", in32(ports) == STATUS && in32(ports + 4) == R32(regs + STATUS) && (R32(regs + STATUS) & 2));

    CAUSE_AT(NET) = regs + ICR;
    line_on(LINE, NET);
    // A cause that is not enabled waits, one that is comes once, as the handler reads it away.
    R32(regs + ICS) = 4;
    let_in();
    int ok = COUNT(NET) == 0;
    R32(regs + IMS) = 4;
    ok &= R32(regs + IMS) == 4;
    let_in();
    check("line", ok && COUNT(NET) == 1 && CAUSES(NET) == 4 && R32(regs + ICR) == 0);
    R32(regs + IMC) = 4;
    R32(regs + ICS) = 4;
    let_in();
    check("masked", COUNT(NET) == 1 && R32(regs + ICR) == 4);

    TX_TAIL = 0;
    clear(TX_RING, 16 * ENTRIES);
    ring(regs, TDBAL, TX_RING);
    ring(regs, RDBAL, RX_RING);
    for (u32 i = 0; i < ENTRIES; i++) {
        descriptor(RX_RING, i, BUFFERS + 0x1000 * i);
        // Left over from somebody: not to be taken for a frame.
        R8(RX_RING + 16 * i + 12) = 3;
    }
    R32(regs + TCTL) = 2;
    R32(regs + RCTL) = 1 << 26 | 1 << 15 | 2;
    R32(regs + RDBAL + 0x18) = 3;
    R32(regs + IMS) = 0x80;

    CAUSES(NET) = 0;
    send(regs, SEND, arp(SEND));
    check("sent", (R8(TX_RING + 12) & 1) == 0 && (R8(TX_RING + 16 + 12) & 1) && (R32(regs + ICR) & 1));
    check("not-yet", R32(regs + RDBAL + 0x10) == 0);
    idle();
    check("arp", (CAUSES(NET) & 0x80) && R32(regs + RDBAL + 0x10) == 1 && R8(RX_RING + 12) == 3 &&
          R8(BUFFERS + 21) == 2 && R8(BUFFERS + 31) == 2 && R8(BUFFERS + 22) == 0x52);

    // Five answers, with room for two: the others come when there is more.
    for (u32 i = 0; i < 5; i++)
        send(regs, SEND, echo(SEND, 10 + i, 600));
    idle();
    ok = R32(regs + RDBAL + 0x10) == 3 && is_echo(1, 10, 600) && is_echo(2, 11, 600);
    R32(regs + RDBAL + 0x18) = 7;
    idle();
    check("no-room", ok && R32(regs + RDBAL + 0x10) == 6 && is_echo(3, 12, 600) && is_echo(4, 13, 600) &&
          is_echo(5, 14, 600));

    // Into a page whose code has run, round the end of the ring.
    ok = 1;
    for (u32 i = 0; i < 6; i++) {
        u32 n = (6 + i) % ENTRIES;
        descriptor(RX_RING, n, CODE);
        R32(regs + RDBAL + 0x18) = (n + 1) % ENTRIES;
        send(regs, SEND, echo(SEND, 1 + i, 20));
        idle();
        ok &= is_echo(n, 1 + i, 20) && call(CODE + 42) == 200 * (1 + i);
    }
    check("new-code", ok);

    // Frames longer than the buffers: 512 bytes each.
    R32(regs + RCTL) = 1 << 26 | 1 << 15 | 2 << 16 | 2;
    for (u32 i = 0; i < 3; i++)
        descriptor(RX_RING, (4 + i) % ENTRIES, BUFFERS + 0x1000 * i);
    R32(regs + RDBAL + 0x18) = 7;
    send(regs, SEND, echo(SEND, 77, 1000));
    idle();
    ok = R32(regs + RDBAL + 0x10) == 7;
    for (u32 i = 0; i < 3; i++)
        ok &= R8(RX_RING + 16 * (4 + i) + 12) == (i == 2 ? 3 : 1) &&
              R32(RX_RING + 16 * (4 + i) + 8) == (i == 2 ? 1042 - 1024 : 512);
    check("long", ok && R8(BUFFERS + 0x1000) == (u8)(512 - 42 + 77) && R8(BUFFERS + 0x2000) == (u8)(1024 - 42 + 77));

    // After a reset nothing is left of the rings, and a new one works.
    R32(regs + CTRL) = 1 << 26;
    check("reset", !R32(regs + IMS) && !R32(regs + RDBAL + 0x10) && !R32(regs + RDBAL + 0x18) &&
          R32(regs + RAL) == 2);
    TX_TAIL = 0;
    ring(regs, TDBAL, TX_RING);
    ring(regs, RDBAL, RX_RING);
    for (u32 i = 0; i < ENTRIES; i++)
        descriptor(RX_RING, i, BUFFERS + 0x1000 * i);
    R32(regs + RCTL) = 1 << 26 | 1 << 15 | 2;
    R32(regs + RDBAL + 0x18) = 4;
    R32(regs + IMS) = 0x80;
    send(regs, SEND, echo(SEND, 9, 100));
    idle();
    check("again", R32(regs + RDBAL + 0x10) == 1 && is_echo(0, 9, 100));
    line_off(LINE);
}
