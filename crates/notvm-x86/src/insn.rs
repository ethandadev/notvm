//! A decoded instruction.

macro_rules! ops {
    ($($op:ident = $name:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Op { $($op,)* }
        impl Op {
            /// The Intel mnemonic, without operand size or condition.
            pub fn name(self) -> &'static str {
                match self { $(Op::$op => $name,)* }
            }
        }
    };
}

ops! {
    // The first eight are in the order of their opcode field.
    Add = "add", Or = "or", Adc = "adc", Sbb = "sbb", And = "and", Sub = "sub", Xor = "xor", Cmp = "cmp",
    // Group 2, in order (`Sal` is another encoding of `shl`).
    Rol = "rol", Ror = "ror", Rcl = "rcl", Rcr = "rcr", Shl = "shl", Shr = "shr", Sar = "sar",
    Test = "test", Not = "not", Neg = "neg", Mul = "mul", Imul = "imul", Div = "div", Idiv = "idiv",
    Inc = "inc", Dec = "dec", Shld = "shld", Shrd = "shrd",
    Bt = "bt", Bts = "bts", Btr = "btr", Btc = "btc", Bsf = "bsf", Bsr = "bsr",
    Tzcnt = "tzcnt", Lzcnt = "lzcnt", Popcnt = "popcnt", Bswap = "bswap",
    Mov = "mov", Movzx = "movzx", Movsx = "movsx", Movsxd = "movsxd", Movnti = "movnti", Lea = "lea",
    Xchg = "xchg", Xadd = "xadd", Cmpxchg = "cmpxchg", Cmpxchg8b = "cmpxchg8b",
    Cmovcc = "cmov", Setcc = "set", Xlat = "xlatb",
    Cbw = "cbw", Cwd = "cwd", Lahf = "lahf", Sahf = "sahf",
    Clc = "clc", Stc = "stc", Cmc = "cmc", Cld = "cld", Std = "std", Cli = "cli", Sti = "sti",
    Push = "push", Pop = "pop", Pusha = "pusha", Popa = "popa", Pushf = "pushf", Popf = "popf",
    Enter = "enter", Leave = "leave",
    Call = "call", CallFar = "lcall", Jmp = "jmp", JmpFar = "ljmp", Ret = "ret", RetFar = "lret",
    Jcc = "j", Jcxz = "jcxz", Loop = "loop", Loope = "loope", Loopne = "loopne",
    Movs = "movs", Cmps = "cmps", Stos = "stos", Lods = "lods", Scas = "scas", Ins = "ins", Outs = "outs",
    In = "in", Out = "out",
    Int = "int", Int3 = "int3", Into = "into", Bound = "bound", Int1 = "int1", Iret = "iret",
    Syscall = "syscall", Sysret = "sysret", Sysenter = "sysenter", Sysexit = "sysexit",
    Hlt = "hlt", Nop = "nop", Pause = "pause", Fwait = "wait", Cpuid = "cpuid", Rdtsc = "rdtsc",
    Ud1 = "ud1", Ud2 = "ud2",
    // Segments, descriptor tables and the rest of the system. `Hint` is what does nothing here.
    Sldt = "sldt", Str = "str", Lldt = "lldt", Ltr = "ltr", Verr = "verr", Verw = "verw",
    Sgdt = "sgdt", Sidt = "sidt", Lgdt = "lgdt", Lidt = "lidt", Smsw = "smsw", Lmsw = "lmsw",
    Invlpg = "invlpg", Invpcid = "invpcid", Swapgs = "swapgs", Rdtscp = "rdtscp", Clts = "clts", Invd = "invd",
    Wbinvd = "wbinvd", MovCr = "mov", MovDr = "mov", Wrmsr = "wrmsr", Rdmsr = "rdmsr", Rdpmc = "rdpmc",
    Lar = "lar", Lsl = "lsl", Arpl = "arpl", Les = "les", Lds = "lds", Lss = "lss", Lfs = "lfs",
    Lgs = "lgs", Hint = "(hint)", Clac = "clac", Stac = "stac", Wbnoinvd = "wbnoinvd",
    Daa = "daa", Das = "das", Aaa = "aaa", Aas = "aas", Aam = "aam", Aad = "aad",
    // Read for their length only; each has a task of its own in the plan.
    System = "(system)", X87 = "(x87)", Simd = "(simd)", Vex = "(vex)", Other = "(other)",
    // No instruction, or one this processor refuses: #UD.
    Invalid = "(invalid)",
    // An instruction of a feature CPUID does not offer: #UD as well.
    Absent = "(absent)",
    // Longer than 15 bytes: #GP.
    TooLong = "(too long)",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemRef {
    /// The segment register after any override.
    pub seg: u8,
    pub base: Option<u8>,
    pub index: Option<u8>,
    pub scale: u8,
    pub disp: i64,
    /// The address is relative to the next instruction.
    pub rip: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operand {
    #[default]
    None,
    /// A general register, read at the operand's width.
    Reg {
        n: u8,
        size: u8,
    },
    /// AH, CH, DH or BH, by the number of the register they are part of.
    High(u8),
    Mem {
        at: MemRef,
        size: u8,
    },
    /// An immediate, already sign-extended where the instruction does that.
    Imm(u64),
    /// A branch displacement from the next instruction.
    Rel(i64),
    /// A segment register.
    Seg(u8),
    /// An XMM register.
    Xmm(u8),
    /// An MMX register, which is the low half of an x87 register.
    Mmx(u8),
    Far {
        selector: u16,
        offset: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Insn {
    pub op: Op,
    pub operands: [Operand; 3],
    /// 1, 2, 4 or 8.
    pub opsize: u8,
    /// 2, 4 or 8.
    pub adsize: u8,
    /// The condition of `Jcc`, `SETcc` and `CMOVcc`.
    pub cc: u8,
    pub lock: bool,
    /// 0xF2 or 0xF3, the last one given.
    pub rep: Option<u8>,
    /// The segment an override prefix puts in force. In 64-bit code that is only ever FS or GS.
    pub seg: Option<u8>,
    pub len: u8,
    /// Which SIMD instruction an `Op::Simd` is.
    pub vector: Option<crate::decode::sse::Vector>,
}
