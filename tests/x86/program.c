// A small static program for the interpreter: integer work of a few kinds, then write and exit by
// system call. No libraries, no constants outside the code and no SIMD, so that its .text is the
// whole program. scripts/x86-record.sh builds it into tests/x86/recorded/program.bin.

typedef unsigned long u64;
typedef unsigned int u32;
typedef unsigned char u8;

#define N 4096

static u64 system_call(u64 number, u64 a, u64 b, u64 c);
static void run(u8 *memory);

#ifdef __x86_64__
// The first byte of .text: RSP and RDI are the caller's, the latter 64 KiB of scratch memory.
void start(u8 *memory) {
    run(memory);
    system_call(60, 0, 0, 0);
    __builtin_unreachable();
}

static u64 system_call(u64 number, u64 a, u64 b, u64 c) {
    u64 result;
    __asm__ volatile("syscall" : "=a"(result) : "a"(number), "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory");
    return result;
}
#else
// Built for the Mac itself, the same work prints what the interpreter must.
#include <unistd.h>

static u64 system_call(u64 number, u64 a, u64 b, u64 c) {
    return number == 1 ? (u64)write((int)a, (const void *)b, c) : 0;
}

int main(void) {
    static u8 memory[65536];
    run(memory);
}
#endif

static u64 sieve(u8 *mark) {
    u64 found = 0;
    for (u64 i = 0; i < N; i++) mark[i] = 0;
    for (u64 i = 2; i < N; i++) {
        if (mark[i]) continue;
        found++;
        for (u64 j = i * i; j < N; j += i) mark[j] = 1;
    }
    return found;
}

static u32 crc32(const u8 *data, u64 length) {
    u32 crc = ~0u;
    for (u64 i = 0; i < length; i++) {
        crc ^= data[i];
        for (int k = 0; k < 8; k++) crc = crc >> 1 ^ (0xedb88320u & -(crc & 1));
    }
    return ~crc;
}

static void sort(u32 *v, long n) {
    for (long gap = n / 2; gap > 0; gap /= 2)
        for (long i = gap; i < n; i++) {
            u32 x = v[i];
            long j = i;
            for (; j >= gap && v[j - gap] > x; j -= gap) v[j] = v[j - gap];
            v[j] = x;
        }
}

__attribute__((noinline)) static u64 fibonacci(u64 n) {
    return n < 2 ? n : fibonacci(n - 1) + fibonacci(n - 2);
}

static u64 arithmetic(u64 seed) {
    u64 sum = 0;
    for (u64 i = 1; i < 2000; i++) {
        seed = seed * 6364136223846793005ul + 1442695040888963407ul;
        long s = (long)seed;
        sum += seed / i + seed % (i + 7) + (u64)(s / (long)(i + 3)) + (u64)((__uint128_t)seed * i >> 64);
        sum ^= (u64)(int)seed * (u64)(short)(seed >> 7) + __builtin_popcountl(seed) + __builtin_ctzl(seed | 1ul << 40);
        sum = sum << (i & 63) | sum >> (-i & 63);
    }
    return sum;
}

static void run(u8 *memory) {
    u32 *words = (u32 *)(memory + 8192);
    u64 primes = sieve(memory);
    u64 x = 0x123456789abcdefu;
    for (int i = 0; i < 1000; i++) {
        x ^= x << 13, x ^= x >> 7, x ^= x << 17;
        words[i] = (u32)x;
    }
    sort(words, 1000);
    u64 answer[5] = {primes, crc32((u8 *)words, 4000), words[0] ^ (u64)words[999] << 32, fibonacci(18), arithmetic(x)};

    char line[96];
    u64 at = 0;
    for (int i = 0; i < 5; i++) {
        u64 v = answer[i];
        for (int d = 60; d >= 0; d -= 4) {
            u32 digit = v >> d & 15;
            line[at++] = digit < 10 ? '0' + digit : 'a' + digit - 10;
        }
        line[at++] = i == 4 ? '\n' : ' ';
    }
    system_call(1, 1, (u64)line, at);
}
