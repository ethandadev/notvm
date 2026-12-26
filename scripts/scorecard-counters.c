// The counters `scripts/scorecard.sh` cannot read from a shell, as a small static arm64 Linux program that needs no
// library (scripts/build-scorecard-counters.sh). Prints one line of `key=value` words:
//   freq     the generic timer's frequency (CNTFRQ_EL0), Hz
//   count    the virtual counter (CNTVCT_EL0) in whole seconds at that frequency
//   boot     the seconds since the kernel started (CLOCK_BOOTTIME)
//   read_ns  one read of the counter
// and, given a file and a number of reads, call_ns (a read of 4 bytes of /dev/zero) and file_ns (the same of the file).

typedef unsigned long u64;

static long syscall4(long number, long a, long b, long c, long d) {
    register long x8 __asm__("x8") = number;
    register long x0 __asm__("x0") = a;
    register long x1 __asm__("x1") = b;
    register long x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3) : "memory");
    return x0;
}

static u64 counter(void) {
    u64 value;
    __asm__ volatile("isb; mrs %0, cntvct_el0" : "=r"(value));
    return value;
}

static void word(const char *key, u64 value) {
    char out[64];
    int end = sizeof out, at = end;
    out[--at] = ' ';
    do {
        out[--at] = '0' + value % 10;
        value /= 10;
    } while (value);
    out[--at] = '=';
    int name = 0;
    while (key[name]) name++;
    while (name) out[--at] = key[--name];
    syscall4(64 /* write */, 1, (long)(out + at), end - at, 0);
}

// Nanoseconds per read of 4 bytes at the start of `path`, or 0 if it cannot be opened.
static u64 reads(const char *path, u64 times, u64 freq) {
    long fd = syscall4(56 /* openat */, -100 /* AT_FDCWD */, (long)path, 0, 0);
    if (fd < 0 || times == 0) return 0;
    char four[4];
    u64 start = counter();
    for (u64 i = 0; i < times; i++) syscall4(67 /* pread64 */, fd, (long)four, 4, 0);
    u64 ticks = counter() - start;
    syscall4(57 /* close */, fd, 0, 0, 0);
    return ticks * 1000000000 / freq / times;
}

__attribute__((used)) static void run(u64 *stack) {
    u64 argc = stack[0];
    char **argv = (char **)(stack + 1);
    u64 freq;
    __asm__ volatile("mrs %0, cntfrq_el0" : "=r"(freq));
    long now[2] = {0, 0};
    syscall4(113 /* clock_gettime */, 7 /* CLOCK_BOOTTIME */, (long)now, 0, 0);
    u64 count = counter();
    if (freq) {
        word("freq", freq);
        word("count", count / freq);
        word("boot", (u64)now[0]);
        u64 start = counter();
        for (int i = 0; i < 100000; i++) (void)counter();
        word("read_ns", (counter() - start) * 1000000000 / freq / 100000);
        if (argc > 2) {
            u64 times = 0;
            for (const char *p = argv[2]; *p >= '0' && *p <= '9'; p++) times = times * 10 + (u64)(*p - '0');
            word("call_ns", reads("/dev/zero", times, freq));
            word("file_ns", reads(argv[1], times, freq));
        }
    }
    syscall4(64, 1, (long)"\n", 1, 0);
    syscall4(93 /* exit */, 0, 0, 0, 0);
}

__asm__(".global _start\n_start:\n  mov x0, sp\n  and sp, x0, #-16\n  bl run\n");
