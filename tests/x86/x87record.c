// Runs x87 cases on an x86-64 processor (Rosetta on this Mac, or a real one on Linux) and writes
// what came out. scripts/x86-record-x87.sh builds and runs it. The layout is that of
// crates/notvm-x86/tests/x87/file.rs.

#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#define CODE 0x300000000ull
#define DATA 0x300010000ull

#ifdef __APPLE__
#define SYM(name) "_" #name
#else
#define SYM(name) #name
#endif

struct record {
    uint8_t length;
    uint8_t code[7];
    uint64_t in_flags;
    uint8_t in_unit[112], in_mem[112]; // FSAVE's 108 bytes, and memory
    uint8_t out_unit[112], out_mem[112];
    uint64_t out_flags, out_ax;
};

uint8_t in_unit[112], out_unit[112];
uint64_t in_flags, out_flags, out_ax, code_at = CODE, data_at = DATA;

void run_case(void);
void after_case(void);

__asm__(".text\n"
        ".globl " SYM(run_case) "\n" SYM(run_case) ":\n"
        "  pushq %rbx\n"
        "  fninit\n"
        "  frstor " SYM(in_unit) "(%rip)\n"
        "  movq " SYM(data_at) "(%rip), %rbx\n"
        "  xorl %eax, %eax\n"
        "  pushq " SYM(in_flags) "(%rip); popfq\n"
        "  jmpq *" SYM(code_at) "(%rip)\n"
        ".globl " SYM(after_case) "\n" SYM(after_case) ":\n"
        "  movq %rax, " SYM(out_ax) "(%rip)\n"
        "  pushfq; popq " SYM(out_flags) "(%rip)\n"
        "  cld\n"
        "  fnsave " SYM(out_unit) "(%rip)\n"
        "  popq %rbx\n"
        "  retq\n");

static sigjmp_buf refused;

// An encoding the processor does not take (SIGILL): the case is left out.
static void stopped(int signal) { siglongjmp(refused, signal); }

static const uint8_t *running;

static void crashed(int signal) {
    char line[64];
    int n = snprintf(line, sizeof line, "signal %d at %02x %02x\n", signal, running[0], running[1]);
    write(2, line, (size_t)n);
    _exit(1);
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: x87record inputs results\n");
        return 2;
    }
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "wb");
    int flags = MAP_PRIVATE | MAP_ANON | MAP_FIXED;
    uint8_t *code = mmap((void *)CODE, 0x4000, PROT_READ | PROT_WRITE | PROT_EXEC, flags, -1, 0);
    uint8_t *data = mmap((void *)DATA, 0x4000, PROT_READ | PROT_WRITE, flags, -1, 0);
    if (!in || !out || code != (void *)CODE || data != (void *)DATA) {
        perror("x87record");
        return 1;
    }
    signal(SIGILL, stopped);
    signal(SIGSEGV, crashed);
    signal(SIGBUS, crashed);
    signal(SIGFPE, crashed);

    struct record r;
    static uint8_t seen[1 << 16];
    size_t at, left_out = 0;
    for (at = 0; fread(&r, sizeof r, 1, in) == 1; at++) {
        // The case's instruction, then JMP [RIP+0] back.
        static const uint8_t jump[6] = {0xff, 0x25, 0, 0, 0, 0};
        uint64_t back = (uint64_t)after_case;
        memcpy(code, r.code, r.length);
        memcpy(code + r.length, jump, sizeof jump);
        memcpy(code + r.length + sizeof jump, &back, sizeof back);
        memcpy(data, r.in_mem, sizeof r.in_mem);
        memcpy(in_unit, r.in_unit, sizeof in_unit);
        in_flags = r.in_flags;
        memset(out_unit, 0, sizeof out_unit);
        if (sigsetjmp(refused, 1) != 0) {
            unsigned op = (unsigned)(r.code[0] << 8 | r.code[1]);
            if (!seen[op]++)
                fprintf(stderr, "refused: %02x %02x\n", r.code[0], r.code[1]);
            left_out++;
            continue;
        }
        running = r.code;
        run_case();
        memcpy(r.out_unit, out_unit, sizeof out_unit);
        memcpy(r.out_mem, data, sizeof r.out_mem);
        r.out_flags = out_flags;
        r.out_ax = out_ax;
        fwrite(&r, sizeof r, 1, out);
    }
    fclose(out);
    fprintf(stderr, "%zu cases, %zu refused\n", at - left_out, left_out);
    return 0;
}
