// What the kernels that drive devices share: PCI, the two APICs, checks. No data of its own: what lasts is at
// fixed addresses, as the binary is its code section only.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long u64;

#define R8(at) (*(volatile u8 *)(u64)(at))
#define R32(at) (*(volatile u32 *)(u64)(at))
#define R64(at) (*(volatile u64 *)(u64)(at))

#define LAPIC 0xfee00000u
#define IOAPIC 0xfec00000u
#define ECAM 0xe0000000u
#define BASE_VECTOR 0x40

// Kept by devices.src for each vector.
#define COUNT(n) R64(0x6000 + 8 * (n))
#define CAUSE_AT(n) R64(0x6040 + 8 * (n))
#define CAUSES(n) R64(0x6080 + 8 * (n))
#define MASK_AT(n) R64(0x60c0 + 8 * (n))

static inline void out8(u16 port, u8 v) { __asm__ volatile("outb %0, %1" : : "a"(v), "Nd"(port)); }
static inline void out16(u16 port, u16 v) { __asm__ volatile("outw %0, %1" : : "a"(v), "Nd"(port)); }
static inline void out32(u16 port, u32 v) { __asm__ volatile("outl %0, %1" : : "a"(v), "Nd"(port)); }
static inline u32 in32(u16 port) { u32 v; __asm__ volatile("inl %1, %0" : "=a"(v) : "Nd"(port)); return v; }
static inline u16 in16(u16 port) { u16 v; __asm__ volatile("inw %1, %0" : "=a"(v) : "Nd"(port)); return v; }

static void print(const char *s) {
    while (*s)
        out8(0x3f8, *s++);
}

static void check(const char *name, int ok) {
    print(name);
    print(ok ? " ok\n" : " FAIL\n");
}

static void clear(u64 at, u64 bytes) {
    for (u64 i = 0; i < bytes; i += 8)
        R64(at + i) = 0;
}

// Sleep until vector `n` has counted to `count`. Interrupts are on only while asleep.
static void wait_for(int n, u64 count) {
    while (COUNT(n) < count)
        __asm__ volatile("sti; hlt; cli" : : : "memory");
}

// Let what waits arrive, without sleeping.
static void let_in(void) { __asm__ volatile("sti; nop; nop; cli" : : : "memory"); }

#define CONFIG(slot, at) (ECAM + ((slot) << 15) + (at))

// Bus 0 through the ports.
static u32 config_by_port(u32 slot, u32 at) {
    out32(0xcf8, 0x80000000u | slot << 11 | at);
    return in32(0xcfc);
}

static u64 bar(u32 slot, u32 n) {
    u32 low = R32(CONFIG(slot, 0x10 + 4 * n));
    u64 high = (low & 6) == 4 ? R32(CONFIG(slot, 0x14 + 4 * n)) : 0;
    return high << 32 | (low & ~15u);
}

// Where a capability is, or 0.
static u32 capability(u32 slot, u8 id) {
    u32 at = R8(CONFIG(slot, 0x34));
    while (at && R8(CONFIG(slot, at)) != id)
        at = R8(CONFIG(slot, at + 1));
    return at;
}

static void apic_on(void) { R32(LAPIC + 0xf0) = 0x1ff; }

// Send a level-triggered, active low line to vector number `n`.
static void line_on(u32 line, int n) {
    R32(IOAPIC) = 0x11 + 2 * line;
    R32(IOAPIC + 0x10) = 0;
    R32(IOAPIC) = 0x10 + 2 * line;
    R32(IOAPIC + 0x10) = 1 << 15 | 1 << 13 | (BASE_VECTOR + n);
}

static void line_off(u32 line) {
    R32(IOAPIC) = 0x10 + 2 * line;
    R32(IOAPIC + 0x10) = 1 << 16;
}
