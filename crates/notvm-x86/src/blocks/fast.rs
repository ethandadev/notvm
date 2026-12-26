//! The commonest instructions of 64-bit code, run without what [`execute`](crate::execute) sets up to
//! run any instruction: the same arithmetic, on the same memory, in the same order.
//!
//! Each does all that can fault before it changes a register or a flag. What would need more than
//! this to be said is not taken here: it is `execute`'s.

use crate::flags::{self, extend, mask, Shift, CF, RF, STATUS};
use crate::insn::{Insn, MemRef, Op, Operand};
use crate::mmu::{Mmu, Physical};
use crate::state::{Access, Cpu, Fault, Memory, RSP, SS};
use crate::sys::canonical;

/// The arithmetic and logic of two operands.
#[derive(Clone, Copy)]
pub(super) enum Alu {
    Add,
    Adc,
    Sub,
    Sbb,
    Cmp,
    And,
    Or,
    Xor,
    Test,
}

#[derive(Clone, Copy)]
pub(super) enum From {
    Reg(u8),
    Imm(u64),
    Mem(MemRef),
}

#[derive(Clone, Copy)]
pub(super) enum To {
    Reg(u8),
    Mem(MemRef),
}

/// What an instruction does, where it is one of these.
#[derive(Clone, Copy)]
pub(super) enum Fast {
    No,
    Nothing,
    /// MOV, and with `from` narrower than the instruction MOVZX.
    Move {
        to: To,
        from: From,
        narrow: u8,
    },
    /// MOVSX and MOVSXD from `narrow` bytes.
    Extend {
        to: u8,
        from: From,
        narrow: u8,
    },
    Alu {
        op: Alu,
        to: To,
        from: From,
    },
    /// INC, or DEC if `down`.
    Count {
        to: u8,
        down: bool,
    },
    Shift {
        kind: Shift,
        to: u8,
        by: From,
    },
    Lea {
        to: u8,
        at: MemRef,
    },
    Push {
        from: From,
    },
    Pop {
        to: u8,
    },
    Jump {
        by: i64,
    },
    Branch {
        cc: u8,
        by: i64,
    },
    Call {
        by: i64,
    },
    Return,
}

fn source(operand: Operand, size: u8) -> Option<(From, u8)> {
    match operand {
        Operand::Reg { n, size } => Some((From::Reg(n), size)),
        Operand::Imm(v) => Some((From::Imm(v & mask(size.max(1))), size)),
        Operand::Mem { at, size } => Some((From::Mem(at), size)),
        _ => None,
    }
}

fn destination(operand: Operand) -> Option<(To, u8)> {
    match operand {
        Operand::Reg { n, size } => Some((To::Reg(n), size)),
        Operand::Mem { at, size } => Some((To::Mem(at), size)),
        _ => None,
    }
}

/// What a decoded instruction of 64-bit code is.
pub(super) fn classify(insn: &Insn) -> Fast {
    use Op::*;
    // LOCK changes nothing with one processor, but on an instruction that refuses it the decoder has
    // already said so.
    let size = insn.opsize;
    let [first, second, third] = insn.operands;
    // A register or memory of the instruction's own width.
    let same = |o| destination(o).filter(|&(_, s)| s == size).map(|(to, _)| to);
    let register = |o| match same(o) {
        Some(To::Reg(n)) => Some(n),
        _ => None,
    };
    let operand = |o| source(o, size).filter(|&(_, s)| s == size).map(|(from, _)| from);
    let near = match first {
        Operand::Rel(by) if size == 8 => Some(by),
        _ => None,
    };
    let fast = match insn.op {
        Nop | Pause | Hint => Some(Fast::Nothing),
        Mov => same(first).zip(operand(second)).map(|(to, from)| Fast::Move { to, from, narrow: size }),
        Movzx => register(first).zip(source(second, size)).map(|(to, (from, narrow))| Fast::Move {
            to: To::Reg(to),
            from,
            narrow,
        }),
        Movsx | Movsxd => {
            register(first).zip(source(second, size)).map(|(to, (from, narrow))| Fast::Extend { to, from, narrow })
        }
        Add | Adc | Sub | Sbb | Cmp | And | Or | Xor | Test => {
            let op = match insn.op {
                Add => Alu::Add,
                Adc => Alu::Adc,
                Sub => Alu::Sub,
                Sbb => Alu::Sbb,
                Cmp => Alu::Cmp,
                And => Alu::And,
                Or => Alu::Or,
                Xor => Alu::Xor,
                _ => Alu::Test,
            };
            same(first).zip(operand(second)).map(|(to, from)| Fast::Alu { op, to, from })
        }
        Inc | Dec => register(first).map(|to| Fast::Count { to, down: insn.op == Dec }),
        Shl | Shr | Sar => {
            let kind = match insn.op {
                Shl => Shift::Shl,
                Shr => Shift::Shr,
                _ => Shift::Sar,
            };
            let by = match second {
                Operand::Imm(n) => Some(From::Imm(n)),
                Operand::Reg { n: 1, size: 1 } => Some(From::Reg(1)),
                _ => None,
            };
            register(first).zip(by).map(|(to, by)| Fast::Shift { kind, to, by })
        }
        Lea => match (register(first), second) {
            (Some(to), Operand::Mem { at, .. }) => Some(Fast::Lea { to, at }),
            _ => None,
        },
        Push if size == 8 => operand(first).filter(|f| !matches!(f, From::Mem(_))).map(|from| Fast::Push { from }),
        Pop if size == 8 => register(first).map(|to| Fast::Pop { to }),
        Jmp => near.map(|by| Fast::Jump { by }),
        Jcc => near.map(|by| Fast::Branch { cc: insn.cc, by }),
        Call => near.map(|by| Fast::Call { by }),
        Ret if size == 8 && first == Operand::None => Some(Fast::Return),
        _ => None,
    };
    match third {
        Operand::None => fast.unwrap_or(Fast::No),
        _ => Fast::No,
    }
}

/// The instruction in hand.
struct Now<'a, P> {
    cpu: &'a mut Cpu,
    mem: &'a mut Mmu<P>,
    insn: &'a Insn,
    next: u64,
}

impl<P: Physical> Now<'_, P> {
    fn reg(&self, n: u8, size: u8) -> u64 {
        self.cpu.gpr[usize::from(n)] & mask(size)
    }

    fn set_reg(&mut self, n: u8, size: u8, value: u64) {
        let value = value & mask(size);
        let r = &mut self.cpu.gpr[usize::from(n)];
        *r = if size >= 4 { value } else { *r & !mask(size) | value };
    }

    fn offset(&self, m: &MemRef) -> u64 {
        let mut a = m.disp as u64;
        if let Some(b) = m.base {
            a = a.wrapping_add(self.cpu.gpr[usize::from(b)]);
        }
        if let Some(i) = m.index {
            a = a.wrapping_add(self.cpu.gpr[usize::from(i)].wrapping_mul(u64::from(m.scale)));
        }
        if m.rip {
            a = a.wrapping_add(self.next);
        }
        a & mask(self.insn.adsize)
    }

    /// The linear address of a memory operand, which #SS or #GP refuses if it is not canonical.
    fn address(&self, m: &MemRef, size: u8) -> Result<u64, Fault> {
        let offset = self.offset(m);
        let at = if m.seg < 4 { offset } else { self.cpu.seg[usize::from(m.seg)].base.wrapping_add(offset) };
        within(at, size, usize::from(m.seg) == SS)
    }

    fn load(&mut self, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        self.mem.read(self.cpu, at, size, why)
    }

    fn get(&mut self, from: From, size: u8) -> Result<u64, Fault> {
        Ok(match from {
            From::Reg(n) => self.reg(n, size),
            From::Imm(v) => v,
            From::Mem(m) => {
                let at = self.address(&m, size)?;
                self.load(at, size, Access::Read)?
            }
        })
    }

    fn put(&mut self, to: To, size: u8, value: u64) -> Result<(), Fault> {
        match to {
            To::Reg(n) => self.set_reg(n, size, value),
            To::Mem(m) => {
                let at = self.address(&m, size)?;
                self.mem.write(self.cpu, at, size, value & mask(size), Access::Write)?;
            }
        }
        Ok(())
    }

    fn push(&mut self, value: u64) -> Result<(), Fault> {
        let sp = self.cpu.gpr[RSP].wrapping_sub(8);
        let at = within(sp, 8, true)?;
        self.mem.write(self.cpu, at, 8, value, Access::Write)?;
        self.cpu.gpr[RSP] = sp;
        Ok(())
    }

    fn top(&mut self) -> Result<u64, Fault> {
        let at = within(self.cpu.gpr[RSP], 8, true)?;
        self.load(at, 8, Access::Read)
    }

    fn jump(&mut self, to: u64) -> Result<(), Fault> {
        self.next = within(to, 1, false)?;
        Ok(())
    }

    fn alu(&mut self, op: Alu, to: To, from: From) -> Result<(), Fault> {
        let size = self.insn.opsize;
        let writes = !matches!(op, Alu::Cmp | Alu::Test);
        let a = match to {
            To::Reg(n) => self.reg(n, size),
            To::Mem(m) => {
                let at = self.address(&m, size)?;
                self.load(at, size, if writes { Access::ReadForWrite } else { Access::Read })?
            }
        };
        let b = self.get(from, size)?;
        let carry = self.cpu.flags & CF != 0;
        let (r, f) = match op {
            Alu::Add => flags::add(a, b, false, size),
            Alu::Adc => flags::add(a, b, carry, size),
            Alu::Sub | Alu::Cmp => flags::sub(a, b, false, size),
            Alu::Sbb => flags::sub(a, b, carry, size),
            Alu::Or => (a | b, flags::logic(a | b, size)),
            Alu::Xor => (a ^ b, flags::logic(a ^ b, size)),
            Alu::And | Alu::Test => (a & b, flags::logic(a & b, size)),
        };
        if writes {
            self.put(to, size, r)?;
        }
        flags::put(&mut self.cpu.flags, STATUS, f);
        Ok(())
    }

    #[inline]
    fn run(&mut self, fast: Fast) -> Result<(), Fault> {
        let size = self.insn.opsize;
        match fast {
            // `run` does not take it.
            Fast::No | Fast::Nothing => {}
            Fast::Move { to, from, narrow } => {
                let v = self.get(from, narrow)?;
                self.put(to, size, v)?;
            }
            Fast::Extend { to, from, narrow } => {
                let v = self.get(from, narrow)?;
                self.set_reg(to, size, extend(v, narrow) as u64);
            }
            Fast::Alu { op, to, from } => self.alu(op, to, from)?,
            Fast::Count { to, down } => {
                let a = self.reg(to, size);
                let (r, f) = if down { flags::sub(a, 1, false, size) } else { flags::add(a, 1, false, size) };
                self.set_reg(to, size, r);
                flags::put(&mut self.cpu.flags, STATUS & !CF, f);
            }
            Fast::Shift { kind, to, by } => {
                let count = match by {
                    From::Reg(n) => self.reg(n, 1),
                    From::Imm(n) => n,
                    From::Mem(_) => 0,
                };
                let carry = self.cpu.flags & CF != 0;
                let s = flags::shift(kind, self.reg(to, size), count, carry, size);
                self.set_reg(to, size, s.value);
                flags::put(&mut self.cpu.flags, s.changed, s.flags);
            }
            Fast::Lea { to, at } => self.set_reg(to, size, self.offset(&at)),
            Fast::Push { from } => {
                let v = self.get(from, 8)?;
                self.push(v)?;
            }
            Fast::Pop { to } => {
                let v = self.top()?;
                // POP RSP keeps what it popped.
                self.cpu.gpr[RSP] = self.cpu.gpr[RSP].wrapping_add(8);
                self.set_reg(to, 8, v);
            }
            Fast::Jump { by } => self.jump(self.next.wrapping_add(by as u64))?,
            Fast::Branch { cc, by } => {
                if flags::condition(cc, self.cpu.flags) {
                    self.jump(self.next.wrapping_add(by as u64))?;
                }
            }
            Fast::Call { by } => {
                let back = self.next;
                self.jump(back.wrapping_add(by as u64))?;
                self.push(back)?;
            }
            Fast::Return => {
                let to = self.top()?;
                self.jump(to)?;
                self.cpu.gpr[RSP] = self.cpu.gpr[RSP].wrapping_add(8);
            }
        }
        Ok(())
    }
}

/// `at`, if `size` bytes there are at canonical addresses.
fn within(at: u64, size: u8, stack: bool) -> Result<u64, Fault> {
    match canonical(at) && canonical(at.wrapping_add(u64::from(size) - 1)) {
        true => Ok(at),
        false if stack => Err(Fault::Ss(0)),
        false => Err(Fault::Gp(0)),
    }
}

/// Run one of these, which is at RIP in 64-bit code, and leave RIP, the flags and the time-stamp
/// counter as `execute` does.
#[inline]
pub(super) fn run<P: Physical>(cpu: &mut Cpu, mem: &mut Mmu<P>, insn: &Insn, fast: Fast) -> Result<(), Fault> {
    let next = cpu.rip.wrapping_add(u64::from(insn.len));
    let mut now = Now { cpu, mem, insn, next };
    now.run(fast)?;
    let next = now.next;
    cpu.rip = next;
    cpu.sys.inhibit = false;
    cpu.sys.tsc = cpu.sys.tsc.wrapping_add(1);
    cpu.flags &= !RF;
    Ok(())
}
