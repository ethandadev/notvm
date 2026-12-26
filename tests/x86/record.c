// Runs recorded-case inputs on an x86-64 processor (Rosetta on this Mac, or a real one on Linux) and
// writes what came out. scripts/x86-record.sh builds and runs it. The layout is Record in
// crates/notvm-x86/tests/reference.rs.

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
    uint8_t code[47];
    uint64_t in_gpr[16], in_flags;
    uint8_t in_mem[64];
    uint64_t out_gpr[16], out_flags;
    uint8_t out_mem[64];
};

uint64_t in_gpr[16], out_gpr[16], in_flags, out_flags, host_rsp, code_at = CODE;

void run_case(void);
void after_case(void);

__asm__(".text\n"
        ".globl " SYM(run_case) "\n" SYM(run_case) ":\n"
        "  pushq %rbp; pushq %rbx; pushq %r12; pushq %r13; pushq %r14; pushq %r15\n"
        "  movq %rsp, " SYM(host_rsp) "(%rip)\n"
        "  pushq " SYM(in_flags) "(%rip); popfq\n"
        "  movq " SYM(in_gpr) "+0(%rip), %rax\n"
        "  movq " SYM(in_gpr) "+8(%rip), %rcx\n"
        "  movq " SYM(in_gpr) "+16(%rip), %rdx\n"
        "  movq " SYM(in_gpr) "+24(%rip), %rbx\n"
        "  movq " SYM(in_gpr) "+40(%rip), %rbp\n"
        "  movq " SYM(in_gpr) "+48(%rip), %rsi\n"
        "  movq " SYM(in_gpr) "+56(%rip), %rdi\n"
        "  movq " SYM(in_gpr) "+64(%rip), %r8\n"
        "  movq " SYM(in_gpr) "+72(%rip), %r9\n"
        "  movq " SYM(in_gpr) "+80(%rip), %r10\n"
        "  movq " SYM(in_gpr) "+88(%rip), %r11\n"
        "  movq " SYM(in_gpr) "+96(%rip), %r12\n"
        "  movq " SYM(in_gpr) "+104(%rip), %r13\n"
        "  movq " SYM(in_gpr) "+112(%rip), %r14\n"
        "  movq " SYM(in_gpr) "+120(%rip), %r15\n"
        "  movq " SYM(in_gpr) "+32(%rip), %rsp\n"
        "  jmpq *" SYM(code_at) "(%rip)\n"
        ".globl " SYM(after_case) "\n" SYM(after_case) ":\n"
        "  movq %rax, " SYM(out_gpr) "+0(%rip)\n"
        "  movq %rcx, " SYM(out_gpr) "+8(%rip)\n"
        "  movq %rdx, " SYM(out_gpr) "+16(%rip)\n"
        "  movq %rbx, " SYM(out_gpr) "+24(%rip)\n"
        "  movq %rsp, " SYM(out_gpr) "+32(%rip)\n"
        "  movq %rbp, " SYM(out_gpr) "+40(%rip)\n"
        "  movq %rsi, " SYM(out_gpr) "+48(%rip)\n"
        "  movq %rdi, " SYM(out_gpr) "+56(%rip)\n"
        "  movq %r8, " SYM(out_gpr) "+64(%rip)\n"
        "  movq %r9, " SYM(out_gpr) "+72(%rip)\n"
        "  movq %r10, " SYM(out_gpr) "+80(%rip)\n"
        "  movq %r11, " SYM(out_gpr) "+88(%rip)\n"
        "  movq %r12, " SYM(out_gpr) "+96(%rip)\n"
        "  movq %r13, " SYM(out_gpr) "+104(%rip)\n"
        "  movq %r14, " SYM(out_gpr) "+112(%rip)\n"
        "  movq %r15, " SYM(out_gpr) "+120(%rip)\n"
        "  movq " SYM(host_rsp) "(%rip), %rsp\n"
        "  pushfq; popq " SYM(out_flags) "(%rip)\n"
        "  cld\n"
        "  popq %r15; popq %r14; popq %r13; popq %r12; popq %rbx; popq %rbp\n"
        "  retq\n");

static size_t at;

static void stopped(int signal) {
    char line[64];
    int n = snprintf(line, sizeof line, "signal %d at case %zu\n", signal, at);
    write(2, line, (size_t)n);
    _exit(1);
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: record inputs results\n");
        return 2;
    }
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "wb");
    int flags = MAP_PRIVATE | MAP_ANON | MAP_FIXED;
    uint8_t *code = mmap((void *)CODE, 0x4000, PROT_READ | PROT_WRITE | PROT_EXEC, flags, -1, 0);
    uint8_t *data = mmap((void *)DATA, 0x4000, PROT_READ | PROT_WRITE, flags, -1, 0);
    if (!in || !out || code != (void *)CODE || data != (void *)DATA) {
        perror("record");
        return 1;
    }
    // The handler needs a stack of its own: a case runs with RSP in its data.
    static uint8_t other[1 << 16];
    stack_t stack = {.ss_sp = other, .ss_size = sizeof other};
    sigaltstack(&stack, NULL);
    struct sigaction action = {.sa_handler = stopped, .sa_flags = SA_ONSTACK};
    sigaction(SIGFPE, &action, NULL);
    sigaction(SIGSEGV, &action, NULL);
    sigaction(SIGBUS, &action, NULL);
    sigaction(SIGILL, &action, NULL);
    sigaction(SIGTRAP, &action, NULL);

    struct record r;
    for (at = 0; fread(&r, sizeof r, 1, in) == 1; at++) {
        // The case's instructions, then JMP [RIP+0] back.
        static const uint8_t jump[6] = {0xff, 0x25, 0, 0, 0, 0};
        uint64_t back = (uint64_t)after_case;
        memcpy(code, r.code, r.length);
        memcpy(code + r.length, jump, sizeof jump);
        memcpy(code + r.length + sizeof jump, &back, sizeof back);
        memcpy(data, r.in_mem, sizeof r.in_mem);
        memcpy(in_gpr, r.in_gpr, sizeof in_gpr);
        in_flags = r.in_flags;
        run_case();
        memcpy(r.out_gpr, out_gpr, sizeof out_gpr);
        r.out_flags = out_flags;
        memcpy(r.out_mem, data, sizeof r.out_mem);
        fwrite(&r, sizeof r, 1, out);
    }
    fclose(out);
    fprintf(stderr, "%zu cases\n", at);
    return 0;
}
