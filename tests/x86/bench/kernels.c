// The seven kernels of docs/x86-emulation-plan.md: small pieces of ordinary integer code, to measure how fast
// an engine of the PC runs them against the Mac's own code. One source for both sides.
//
// For the PC it is a flat binary, entered at its first byte with the kernel's number in RDI, scratch memory in
// RSI and the size in RDX, and a stack: it leaves the result in RAX and halts. With -DNATIVE it is a program of
// the Mac: `kernels NUMBER SIZE RUNS` prints the result and the best time of a run in nanoseconds.
//
// Every kernel fills what it reads before it reads it, so a run does not depend on what the memory held.

typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long u64;

#define NOINLINE __attribute__((noinline))
#define ROTR(x, n) (((x) >> (n)) | ((x) << (32 - (n))))

// The primes below `n`.
static u64 sieve(u8 *is_prime, u64 n) {
    u64 count = 0;
    for (u64 i = 2; i < n; i++)
        is_prime[i] = 1;
    for (u64 i = 2; i < n; i++) {
        if (!is_prime[i])
            continue;
        count++;
        for (u64 j = i * i; j < n; j += i)
            is_prime[j] = 0;
    }
    return count;
}

// Heapsort of `n` pseudo-random words.
static u64 heap(u8 *memory, u64 n) {
    u32 *a = (u32 *)memory;
    u32 seed = 12345;
    for (u64 i = 0; i < n; i++) {
        seed = seed * 1103515245u + 12345u;
        a[i] = seed;
    }
    for (u64 start = n / 2, end = n; end > 1;) {
        u32 v;
        if (start) {
            v = a[--start];
        } else {
            end--;
            v = a[end];
            a[end] = a[0];
            if (end == 1) {
                a[0] = v;
                break;
            }
        }
        u64 root = start;
        for (;;) {
            u64 child = 2 * root + 1;
            if (child >= end)
                break;
            if (child + 1 < end && a[child] < a[child + 1])
                child++;
            if (a[child] <= v)
                break;
            a[root] = a[child];
            root = child;
        }
        a[root] = v;
    }
    u64 hash = 0;
    for (u64 i = 1; i < n; i++)
        hash = hash * 31 + a[i] + (a[i - 1] > a[i]);
    return hash;
}

// CRC-32 of `n` bytes, eight times over, a byte at a time from a table.
static u64 crc(u8 *memory, u64 n) {
    u32 *table = (u32 *)memory;
    u8 *data = memory + 1024;
    for (u32 i = 0; i < 256; i++) {
        u32 c = i;
        for (int k = 0; k < 8; k++)
            c = c & 1 ? 0xedb88320u ^ (c >> 1) : c >> 1;
        table[i] = c;
    }
    for (u64 i = 0; i < n; i++)
        data[i] = (u8)(i * 7);
    u32 c = ~0u;
    for (int round = 0; round < 8; round++)
        for (u64 i = 0; i < n; i++)
            c = table[(c ^ data[i]) & 255] ^ (c >> 8);
    return ~c;
}

// The compression function of SHA-256 over `n` made-up blocks, with made-up constants.
static u64 sha(u8 *memory, u64 n) {
    u32 *w = (u32 *)memory;
    u32 *k = w + 64;
    u32 h[8];
    u32 seed = 7;
    for (int i = 0; i < 64; i++) {
        seed = seed * 69069u + 1;
        k[i] = seed;
    }
    for (int i = 0; i < 8; i++) {
        seed = seed * 69069u + 1;
        h[i] = seed;
    }
    for (u64 block = 0; block < n; block++) {
        for (int i = 0; i < 16; i++)
            w[i] = (u32)block * i + h[i & 7];
        for (int i = 16; i < 64; i++) {
            u32 x = w[i - 15], y = w[i - 2];
            w[i] = w[i - 16] + (ROTR(x, 7) ^ ROTR(x, 18) ^ (x >> 3)) + w[i - 7] +
                   (ROTR(y, 17) ^ ROTR(y, 19) ^ (y >> 10));
        }
        u32 a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], last = h[7];
        for (int i = 0; i < 64; i++) {
            u32 t1 = last + (ROTR(e, 6) ^ ROTR(e, 11) ^ ROTR(e, 25)) + ((e & f) ^ (~e & g)) + k[i] + w[i];
            u32 t2 = (ROTR(a, 2) ^ ROTR(a, 13) ^ ROTR(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
            last = g;
            g = f;
            f = e;
            e = d + t1;
            d = c;
            c = b;
            b = a;
            a = t1 + t2;
        }
        h[0] += a;
        h[1] += b;
        h[2] += c;
        h[3] += d;
        h[4] += e;
        h[5] += f;
        h[6] += g;
        h[7] += last;
    }
    return h[0] ^ ((u64)h[5] << 32);
}

// A small LZ77 packer over `n` bytes that repeat in places, with a table of 65536 last places.
static u64 lz(u8 *memory, u64 n) {
    u32 *last = (u32 *)memory;
    u8 *source = memory + 65536 * 4;
    u8 *out = source + n + 64;
    u32 seed = 99;
    for (u64 i = 0; i < n; i++) {
        if (i % 97 == 0)
            seed = seed * 1664525u + 1013904223u;
        source[i] = (u8)((seed >> ((i & 3) * 8)) & 15) + (i & 7);
    }
    for (int i = 0; i < 65536; i++)
        last[i] = 0;
    u64 i = 0, q = 0;
    while (i + 8 < n) {
        u32 v = *(u32 *)(source + i);
        u32 slot = (v * 2654435761u) >> 16;
        u32 c = last[slot];
        last[slot] = (u32)i;
        if (c && c < i && i - c < 65535 && *(u32 *)(source + c) == v) {
            u64 length = 4;
            while (i + length < n && source[c + length] == source[i + length])
                length++;
            out[q++] = (u8)length;
            out[q++] = (u8)(i - c);
            out[q++] = (u8)((i - c) >> 8);
            i += length;
        } else {
            out[q++] = source[i++];
        }
    }
    u64 hash = q;
    for (u64 j = 0; j < q; j++)
        hash = hash * 131 + out[j];
    return hash;
}

// The `n`th Fibonacci number by calling itself: calls and returns.
static NOINLINE u64 fib(u64 n) {
    return n < 2 ? n : fib(n - 1) + fib(n - 2);
}

static NOINLINE void sort(u32 *a, long left, long right) {
    while (left < right) {
        u32 pivot = a[(left + right) / 2];
        long i = left, j = right;
        while (i <= j) {
            while (a[i] < pivot)
                i++;
            while (a[j] > pivot)
                j--;
            if (i <= j) {
                u32 t = a[i];
                a[i] = a[j];
                a[j] = t;
                i++;
                j--;
            }
        }
        // Into the smaller half, on with the larger.
        if (j - left < right - i) {
            sort(a, left, j);
            left = i;
        } else {
            sort(a, i, right);
            right = j;
        }
    }
}

// Quicksort of `n` pseudo-random words.
static u64 quicksort(u8 *memory, u64 n) {
    u32 *a = (u32 *)memory;
    u32 seed = 5;
    for (u64 i = 0; i < n; i++) {
        seed = seed * 1103515245u + 12345u;
        a[i] = seed;
    }
    sort(a, 0, (long)n - 1);
    u64 hash = 0;
    for (u64 i = 0; i < n; i++)
        hash = hash * 31 + a[i];
    return hash;
}

// In the order of `KERNELS` in crates/notvm-native/examples/kernels.rs.
NOINLINE u64 run(u64 kernel, u8 *memory, u64 n) {
    if (kernel == 0)
        return sieve(memory, n);
    if (kernel == 1)
        return heap(memory, n);
    if (kernel == 2)
        return crc(memory, n);
    if (kernel == 3)
        return sha(memory, n);
    if (kernel == 4)
        return lz(memory, n);
    if (kernel == 5)
        return fib(n);
    if (kernel == 6)
        return quicksort(memory, n);
    return ~0ul;
}

#ifndef NATIVE

// The first byte of the binary. RSP is 16 bytes aligned, so the call leaves it as C expects.
__asm__(".globl _start\n_start:\n    call _run\n    hlt\n");

#else

#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <pthread.h>

int main(int argc, char **argv) {
    if (argc != 4)
        return 2;
    // The performance cores, as an engine's thread gets them.
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    u64 kernel = strtoul(argv[1], 0, 10), n = strtoul(argv[2], 0, 10), runs = strtoul(argv[3], 0, 10);
    u8 *memory = calloc(4, 1 << 20);
    u64 result = 0, best = ~0ul;
    for (u64 i = 0; i < runs && memory; i++) {
        u64 start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
        // Kept from being done once for all runs.
        __asm__ volatile("" : "+r"(kernel), "+r"(n));
        result = run(kernel, memory, n);
        __asm__ volatile("" : "+r"(result) : : "memory");
        u64 took = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start;
        if (took < best)
            best = took;
    }
    printf("%lu %lu\n", result, best);
    return !memory;
}

#endif
