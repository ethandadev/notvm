//! System registers, barriers, hints and the ways into an exception level.

use super::*;

ops!(
    /// How far a DMB or DSB reaches, and which accesses it orders.
    Barrier {
        Oshld = 1, Oshst = 2, Osh = 3, Nshld = 5, Nshst = 6, Nsh = 7,
        Ishld = 9, Ishst = 10, Ish = 11, Ld = 13, St = 14, Sy = 15,
    }
);
ops!(
    /// Hints: what a waiting processor says.
    Hint { Nop = 0, Yield = 1, Wfe = 2, Wfi = 3, Sev = 4, Sevl = 5 }
);
ops!(
    /// Instructions that raise an exception, with a number for the handler.
    Trap { Svc = 0xd400_0001, Hvc = 0xd400_0002, Smc = 0xd400_0003, Brk = 0xd420_0000, Hlt = 0xd440_0000 }
);
ops!(
    /// The fields of PSTATE that MSR writes from a number: op1 and op2.
    Pstate { Spsel = 5, Daifset = 3 << 3 | 6, Daifclr = 3 << 3 | 7, Pan = 4, Uao = 3, Dit = 3 << 3 | 2 }
);
/// Marks in [`Maintenance`] the operations that take a register.
const REG: u32 = 1 << 31;

ops!(
    /// Cache, address translation and TLB maintenance: op1, CRn, CRm and op2 of SYS.
    Maintenance {
        IcIalluis = sys(0, 7, 1, 0), IcIallu = sys(0, 7, 5, 0), IcIvau = sys(3, 7, 5, 1) | REG,
        DcIvac = sys(0, 7, 6, 1) | REG, DcCvac = sys(3, 7, 10, 1) | REG,
        DcCvau = sys(3, 7, 11, 1) | REG, DcCivac = sys(3, 7, 14, 1) | REG,
        DcZva = sys(3, 7, 4, 1) | REG,
        AtS1e1r = sys(0, 7, 8, 0) | REG, AtS1e1w = sys(0, 7, 8, 1) | REG,
        AtS1e0r = sys(0, 7, 8, 2) | REG, AtS1e0w = sys(0, 7, 8, 3) | REG,
        TlbiVmalle1 = sys(0, 8, 7, 0), TlbiVmalle1is = sys(0, 8, 3, 0),
        TlbiVae1 = sys(0, 8, 7, 1) | REG, TlbiVae1is = sys(0, 8, 3, 1) | REG,
        TlbiAside1 = sys(0, 8, 7, 2) | REG, TlbiAside1is = sys(0, 8, 3, 2) | REG,
        TlbiVaae1 = sys(0, 8, 7, 3) | REG, TlbiVaae1is = sys(0, 8, 3, 3) | REG,
        TlbiVale1 = sys(0, 8, 7, 5) | REG, TlbiVale1is = sys(0, 8, 3, 5) | REG,
    }
);

/// The op1, CRn, CRm and op2 fields where SYS and MRS keep them.
const fn sys(op1: u32, crn: u32, crm: u32, op2: u32) -> u32 {
    op1 << 16 | crn << 12 | crm << 8 | op2 << 5
}

/// A system register, and whether it may be read and written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysReg {
    fields: u32,
    read: bool,
    write: bool,
}

impl SysReg {
    /// Any register by its numbers. `op0` is 2 or 3; `op1` and `op2` are below 8, `crn` and `crm` below 16.
    pub const fn new(op0: u32, op1: u32, crn: u32, crm: u32, op2: u32) -> Option<SysReg> {
        if (op0 == 2 || op0 == 3) && op1 < 8 && crn < 16 && crm < 16 && op2 < 8 {
            Some(SysReg { fields: (op0 - 2) << 19 | sys(op1, crn, crm, op2), read: true, write: true })
        } else {
            None
        }
    }
}

macro_rules! registers {
    ($($name:ident = $op0:literal $op1:literal $crn:literal $crm:literal $op2:literal $read:literal $write:literal;)*) => {
        impl SysReg {
            $(pub const $name: SysReg =
                SysReg { fields: ($op0 - 2) << 19 | sys($op1, $crn, $crm, $op2), read: $read, write: $write };)*

            /// The registers with a name here.
            pub const NAMED: &'static [(&'static str, SysReg)] = &[$((stringify!($name), SysReg::$name)),*];
        }
    };
}

registers! {
    NZCV = 3 3 4 2 0 true true;
    DAIF = 3 3 4 2 1 true true;
    FPCR = 3 3 4 4 0 true true;
    FPSR = 3 3 4 4 1 true true;
    TPIDR_EL0 = 3 3 13 0 2 true true;
    TPIDRRO_EL0 = 3 3 13 0 3 true true;
    CNTFRQ_EL0 = 3 3 14 0 0 true true;
    CNTVCT_EL0 = 3 3 14 0 2 true false;
    CNTV_TVAL_EL0 = 3 3 14 3 0 true true;
    CNTV_CTL_EL0 = 3 3 14 3 1 true true;
    CNTV_CVAL_EL0 = 3 3 14 3 2 true true;
    CTR_EL0 = 3 3 0 0 1 true false;
    DCZID_EL0 = 3 3 0 0 7 true false;
    CURRENTEL = 3 0 4 2 2 true false;
    SPSEL = 3 0 4 2 0 true true;
    SP_EL0 = 3 0 4 1 0 true true;
    MPIDR_EL1 = 3 0 0 0 5 true false;
    ID_AA64PFR0_EL1 = 3 0 0 4 0 true false;
    ID_AA64ISAR0_EL1 = 3 0 0 6 0 true false;
    ID_AA64ISAR1_EL1 = 3 0 0 6 1 true false;
    ID_AA64MMFR0_EL1 = 3 0 0 7 0 true false;
    ID_AA64MMFR1_EL1 = 3 0 0 7 1 true false;
    SCTLR_EL1 = 3 0 1 0 0 true true;
    ACTLR_EL1 = 3 0 1 0 1 true true;
    CPACR_EL1 = 3 0 1 0 2 true true;
    TTBR0_EL1 = 3 0 2 0 0 true true;
    TTBR1_EL1 = 3 0 2 0 1 true true;
    TCR_EL1 = 3 0 2 0 2 true true;
    SPSR_EL1 = 3 0 4 0 0 true true;
    ELR_EL1 = 3 0 4 0 1 true true;
    ESR_EL1 = 3 0 5 2 0 true true;
    FAR_EL1 = 3 0 6 0 0 true true;
    PAR_EL1 = 3 0 7 4 0 true true;
    MAIR_EL1 = 3 0 10 2 0 true true;
    VBAR_EL1 = 3 0 12 0 0 true true;
    CONTEXTIDR_EL1 = 3 0 13 0 1 true true;
    TPIDR_EL1 = 3 0 13 0 4 true true;
}

impl Asm {
    pub fn mrs(&mut self, t: impl RegZr, register: SysReg) -> Result {
        check(register.read, Error::Register)?;
        self.word(0xd530_0000 | register.fields | t.field());
        Ok(())
    }

    pub fn msr(&mut self, register: SysReg, t: impl RegZr) -> Result {
        check(register.write, Error::Register)?;
        self.word(0xd510_0000 | register.fields | t.field());
        Ok(())
    }

    /// MSR of a number into PSTATE: 0 to 15 for DAIFSet and DAIFClr, 0 or 1 for the single bits.
    pub fn msr_imm(&mut self, field: Pstate, value: u32) -> Result {
        let limit = match field {
            Pstate::Daifset | Pstate::Daifclr => 16,
            _ => 2,
        };
        check(value < limit, Error::Immediate)?;
        let (op1, op2) = (field.code() >> 3, field.code() & 7);
        self.word(0xd500_401f | op1 << 16 | value << 8 | op2 << 5);
        Ok(())
    }

    /// A cache, translation or TLB operation. One that takes no register must be given [`ZR`].
    pub fn maintain(&mut self, op: Maintenance, t: impl RegZr) -> Result {
        check(op.code() & REG != 0 || t.field() == 31, Error::Register)?;
        self.word(0xd508_0000 | op.code() & !REG | t.field());
        Ok(())
    }

    pub fn dmb(&mut self, reach: Barrier) {
        self.word(0xd503_30bf | reach.code() << 8);
    }

    pub fn dsb(&mut self, reach: Barrier) {
        self.word(0xd503_309f | reach.code() << 8);
    }

    pub fn isb(&mut self) {
        self.word(0xd503_3fdf);
    }

    /// The speculation barrier.
    pub fn sb(&mut self) {
        self.word(0xd503_30ff);
    }

    /// Gives up the exclusive monitor.
    pub fn clrex(&mut self) {
        self.word(0xd503_3f5f);
    }

    pub fn hint(&mut self, hint: Hint) {
        self.word(0xd503_201f | hint.code() << 5);
    }

    pub fn nop(&mut self) {
        self.hint(Hint::Nop);
    }

    pub fn trap(&mut self, trap: Trap, number: u32) -> Result {
        check(number <= 0xffff, Error::Immediate)?;
        self.word(trap.code() | number << 5);
        Ok(())
    }

    /// The permanently undefined instruction.
    pub fn udf(&mut self, number: u32) -> Result {
        check(number <= 0xffff, Error::Immediate)?;
        self.word(number);
        Ok(())
    }

    pub fn eret(&mut self) {
        self.word(0xd69f_03e0);
    }
}
