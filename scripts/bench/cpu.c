// CPU, memory and disk measurements that build and mean the same on macOS and Linux, for comparing a guest with the
// Mac under it. Prints one "name|unit|value|more-is-better" line per measurement. Usage: cpu <directory for files>
#define _GNU_SOURCE
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define SECONDS 3.0
#define THREADS 4

static volatile uint64_t sink;

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void result(const char *name, const char *unit, double value, int more) {
    printf("%s|%s|%.3f|%d\n", name, unit, value, more);
    fflush(stdout);
}

static void *integers(void *out) {
    uint64_t x = 0x9e3779b97f4a7c15u, done = 0;
    double end = now() + SECONDS;
    while (now() < end) {
        for (int i = 0; i < 1000000; i++) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x = x * 0x2545f4914f6cdd1du + i;
        }
        done += 1000000;
    }
    sink = x;
    *(double *)out = done / SECONDS / 1e6;
    return 0;
}

// Two numbers at a time, written out as vectors so that neither compiler has a choice to make.
typedef double pair __attribute__((vector_size(16)));

static void floating(void) {
    pair a[8], times = {0.999999, 0.999999}, plus = {0.000001, 0.000001};
    for (int j = 0; j < 8; j++) a[j] = (pair){j + 1, j + 2};
    double done = 0;
    double end = now() + SECONDS;
    while (now() < end) {
        for (int i = 0; i < 1000000; i++)
            for (int j = 0; j < 8; j++) a[j] = a[j] * times + plus;
        done += 32e6;
    }
    for (int j = 0; j < 8; j++) sink += (uint64_t)(a[j][0] + a[j][1]);
    result("Floating point, one core", "GFLOPS", done / SECONDS / 1e9, 1);
}

// The same instructions on both, where each system's memcpy is its own.
static void copy(void *to, const void *from, size_t bytes) {
    __asm__ volatile("1: ldp q0, q1, [%1], #32\n"
                     "   ldp q2, q3, [%1], #32\n"
                     "   stp q0, q1, [%0], #32\n"
                     "   stp q2, q3, [%0], #32\n"
                     "   subs %2, %2, #64\n"
                     "   b.ne 1b\n"
                     : "+r"(to), "+r"(from), "+r"(bytes)
                     :
                     : "v0", "v1", "v2", "v3", "cc", "memory");
}

static void memory(void) {
    size_t size = 256u << 20;
    char *from = malloc(size), *to = malloc(size);
    memset(from, 1, size);
    memset(to, 2, size);
    double start = now(), copied = 0;
    while (now() - start < SECONDS) {
        copy(to, from, size);
        from[0] = to[size - 1];
        copied += size;
    }
    result("Memory copy", "GB/s", copied / (now() - start) / 1e9, 1);
    free(to);

    // A random walk over 256 MiB, one step at a time: what address translation costs shows here.
    uint64_t *chain = (uint64_t *)from, count = size / 64;
    uint32_t *order = malloc(count * sizeof *order);
    for (uint64_t i = 0; i < count; i++) order[i] = i;
    uint64_t seed = 12345;
    for (uint64_t i = count - 1; i > 0; i--) {
        seed = seed * 6364136223846793005u + 1442695040888963407u;
        uint64_t j = (seed >> 33) % (i + 1);
        uint32_t t = order[i];
        order[i] = order[j];
        order[j] = t;
    }
    for (uint64_t i = 0; i < count; i++) chain[order[i] * 8ull] = order[(i + 1) % count] * 8ull;
    uint64_t at = 0, steps = 0;
    start = now();
    while (now() - start < SECONDS) {
        for (int i = 0; i < 100000; i++) at = chain[at];
        steps += 100000;
    }
    sink = at;
    result("Memory latency, random", "ns", (now() - start) / steps * 1e9, 0);
    free(order);
    free(from);
}

// Past the system's cache: O_DIRECT on Linux, F_NOCACHE on macOS.
static int open_direct(const char *path, int flags) {
#ifdef __APPLE__
    int f = open(path, flags, 0600);
    if (f >= 0) fcntl(f, F_NOCACHE, 1);
#else
    int f = open(path, flags | O_DIRECT, 0600);
#endif
    if (f < 0) {
        perror(path);
        exit(1);
    }
    return f;
}

// A write barrier, which is what notvm ends a guest's flush with.
static void flush(int f) {
#ifdef __APPLE__
    if (fcntl(f, F_BARRIERFSYNC)) fsync(f);
#else
    fdatasync(f);
#endif
}

static void disk(const char *directory) {
    char path[1024];
    snprintf(path, sizeof path, "%s/bench.bin", directory);
    size_t block = 1 << 20, blocks = 1024;
    void *buffer;
    if (posix_memalign(&buffer, 16384, block)) exit(1);
    for (size_t i = 0; i < block; i++) ((unsigned char *)buffer)[i] = i * 31 + (i >> 8);

    int f = open_direct(path, O_WRONLY | O_CREAT | O_TRUNC);
    double start = now();
    for (size_t i = 0; i < blocks; i++)
        if (write(f, buffer, block) != (ssize_t)block) exit(1);
    flush(f);
    result("Disk write, 1 GiB", "MB/s", blocks * block / (now() - start) / 1e6, 1);
    close(f);

    f = open_direct(path, O_RDONLY);
    start = now();
    for (size_t i = 0; i < blocks; i++)
        if (read(f, buffer, block) != (ssize_t)block) exit(1);
    result("Disk read, 1 GiB", "MB/s", blocks * block / (now() - start) / 1e6, 1);

    uint64_t seed = 1, n = 0;
    start = now();
    while (now() - start < SECONDS) {
        seed = seed * 6364136223846793005u + 1;
        if (pread(f, buffer, 4096, ((seed >> 33) % (blocks * 256)) * 4096) != 4096) exit(1);
        n++;
    }
    result("4 KiB disk reads, one at a time", "per second", n / (now() - start), 1);
    close(f);

    f = open_direct(path, O_WRONLY);
    n = 0;
    start = now();
    while (now() - start < SECONDS) {
        if (pwrite(f, buffer, 4096, (n % 1000) * 4096) != 4096) exit(1);
        flush(f);
        n++;
    }
    result("4 KiB disk writes, each flushed", "per second", n / (now() - start), 1);
    close(f);
    unlink(path);
    free(buffer);
}

int main(int argc, char **argv) {
    double rate[THREADS], total = 0;
    integers(&rate[0]);
    result("Integer, one core", "million/s", rate[0], 1);
    pthread_t threads[THREADS];
    for (int i = 0; i < THREADS; i++) pthread_create(&threads[i], 0, integers, &rate[i]);
    for (int i = 0; i < THREADS; i++) {
        pthread_join(threads[i], 0);
        total += rate[i];
    }
    result("Integer, four cores", "million/s", total, 1);
    floating();
    memory();
    disk(argc > 1 ? argv[1] : ".");
}
