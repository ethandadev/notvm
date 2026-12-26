// Runs one SIMD instruction at a time, on an x86-64 processor (Rosetta on this Mac, or a real one on
// Linux), on given registers, MXCSR, flags and memory, and writes what came out.
// scripts/x86-record-sse.sh builds and runs it. The layout is Record in
// crates/notvm-x86/tests/sse_reference.rs.

#include <signal.h>
#include <stdint.h>
#include <stdio.h>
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

struct state {
    uint64_t xmm[4][2];  // XMM0, XMM1, XMM2, XMM8
    uint64_t mm[2];
    uint64_t gpr[3];  // RAX, RCX, RDX
    uint32_t mxcsr, flags;
    uint8_t mem[32];
};

struct record {
    uint8_t length;
    uint8_t code[15];
    struct state in, out;
};

struct state in_state, out_state;
uint64_t host_rsp, code_at = CODE, out_flags;
uint32_t host_mxcsr = 0x1f80;

void run_case(void);
void after_case(void);

__asm__(".text\n"
        ".globl " SYM(run_case) "\n" SYM(run_case) ":\n"
        "  pushq %rbp; pushq %rbx; pushq %r12; pushq %r13; pushq %r14; pushq %r15\n"
        "  movq %rsp, " SYM(host_rsp) "(%rip)\n"
        "  leaq " SYM(in_state) "(%rip), %rax\n"
        "  movdqu 0(%rax), %xmm0\n"
        "  movdqu 16(%rax), %xmm1\n"
        "  movdqu 32(%rax), %xmm2\n"
        "  movdqu 48(%rax), %xmm8\n"
        "  movq 64(%rax), %mm0\n"
        "  movq 72(%rax), %mm1\n"
        "  ldmxcsr 104(%rax)\n"
        "  movl 108(%rax), %ebx\n"
        "  pushq %rbx; popfq\n"
        "  movq 88(%rax), %rcx\n"
        "  movq 96(%rax), %rdx\n"
        "  movabsq $0x300010000, %rbx\n"
        "  movq %rbx, %rdi\n"
        "  movq 80(%rax), %rax\n"
        "  jmpq *" SYM(code_at) "(%rip)\n"
        ".globl " SYM(after_case) "\n" SYM(after_case) ":\n"
        "  pushfq; popq " SYM(out_flags) "(%rip)\n"
        "  movq %rax, " SYM(out_state) "+80(%rip)\n"
        "  movq %rcx, " SYM(out_state) "+88(%rip)\n"
        "  movq %rdx, " SYM(out_state) "+96(%rip)\n"
        "  stmxcsr " SYM(out_state) "+104(%rip)\n"
        "  movdqu %xmm0, " SYM(out_state) "+0(%rip)\n"
        "  movdqu %xmm1, " SYM(out_state) "+16(%rip)\n"
        "  movdqu %xmm2, " SYM(out_state) "+32(%rip)\n"
        "  movdqu %xmm8, " SYM(out_state) "+48(%rip)\n"
        "  movq %mm0, " SYM(out_state) "+64(%rip)\n"
        "  movq %mm1, " SYM(out_state) "+72(%rip)\n"
        "  emms\n"
        "  ldmxcsr " SYM(host_mxcsr) "(%rip)\n"
        "  movq " SYM(host_rsp) "(%rip), %rsp\n"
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
        fprintf(stderr, "usage: record_sse inputs results\n");
        return 2;
    }
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "wb");
    int flags = MAP_PRIVATE | MAP_ANON | MAP_FIXED;
    uint8_t *code = mmap((void *)CODE, 0x4000, PROT_READ | PROT_WRITE | PROT_EXEC, flags, -1, 0);
    uint8_t *data = mmap((void *)DATA, 0x4000, PROT_READ | PROT_WRITE, flags, -1, 0);
    if (!in || !out || code != (void *)CODE || data != (void *)DATA) {
        perror("record_sse");
        return 1;
    }
    signal(SIGFPE, stopped);
    signal(SIGSEGV, stopped);
    signal(SIGBUS, stopped);
    signal(SIGILL, stopped);

    struct record r;
    for (at = 0; fread(&r, sizeof r, 1, in) == 1; at++) {
        // The case's instruction, then JMP [RIP+0] back.
        static const uint8_t jump[6] = {0xff, 0x25, 0, 0, 0, 0};
        uint64_t back = (uint64_t)after_case;
        memcpy(code, r.code, r.length);
        memcpy(code + r.length, jump, sizeof jump);
        memcpy(code + r.length + sizeof jump, &back, sizeof back);
        memcpy(data, r.in.mem, sizeof r.in.mem);
        in_state = r.in;
        run_case();
        memcpy(out_state.mem, data, sizeof out_state.mem);
        out_state.flags = (uint32_t)out_flags;
        r.out = out_state;
        fwrite(&r, sizeof r, 1, out);
    }
    fclose(out);
    fprintf(stderr, "%zu cases\n", at);
    return 0;
}
