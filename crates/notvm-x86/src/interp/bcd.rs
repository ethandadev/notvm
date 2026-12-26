//! DAA, DAS, AAA, AAS, AAM and AAD, after the pseudocode in volume 2 of Intel's manual. Flags it
//! leaves undefined are cleared.

use super::{Done, Step};
use crate::flags::{self, AF, CF, STATUS};
use crate::insn::{Op, Operand};
use crate::state::{Fault, RAX};

impl Step<'_> {
    pub(super) fn bcd(&mut self) -> Option<Done> {
        Some(match self.insn.op {
            Op::Daa | Op::Das => {
                self.decimal_adjust();
                Ok(())
            }
            Op::Aaa | Op::Aas => {
                self.unpacked_adjust();
                Ok(())
            }
            Op::Aam => self.split_byte(),
            Op::Aad => {
                self.join_digits();
                Ok(())
            }
            _ => return None,
        })
    }

    /// Put a result in AL, with ZF, SF and PF of it and the carries given.
    fn result_in_al(&mut self, al: u64, carries: u64) {
        self.set_reg(RAX, 1, al);
        flags::put(&mut self.cpu.flags, STATUS, flags::result(al, 1) | carries);
    }

    /// After adding or subtracting two bytes of two decimal digits each.
    fn decimal_adjust(&mut self) {
        let subtract = self.insn.op == Op::Das;
        let old = self.reg(RAX, 1);
        let carry = self.flag(CF);
        let adjust = |v: u64, by: u64| if subtract { v.wrapping_sub(by) } else { v + by } & 0xff;
        let (mut al, mut carries) = (old, 0);
        if old & 15 > 9 || self.flag(AF) {
            al = adjust(al, 6);
            carries |= AF;
            // DAS keeps the borrow of this step; DAA's carry is settled by the next one.
            if subtract && (carry || old < 6) {
                carries |= CF;
            }
        }
        if old > 0x99 || carry {
            al = adjust(al, 0x60);
            carries |= CF;
        }
        self.result_in_al(al, carries);
    }

    /// After adding or subtracting two unpacked decimal digits.
    fn unpacked_adjust(&mut self) {
        let mut ax = self.reg(RAX, 2);
        let adjust = ax & 15 > 9 || self.flag(AF);
        if adjust {
            ax = if self.insn.op == Op::Aaa { ax.wrapping_add(0x106) } else { ax.wrapping_sub(6).wrapping_sub(0x100) };
        }
        self.set_reg(RAX, 2, ax & 0xff0f);
        let carries = if adjust { AF | CF } else { 0 };
        flags::put(&mut self.cpu.flags, STATUS, flags::result(ax & 15, 1) | carries);
    }

    /// AAM: AH is AL divided by the base, AL the remainder.
    fn split_byte(&mut self) -> Done {
        let Operand::Imm(base) = self.insn.operands[0] else { return Err(Fault::Ud.into()) };
        let al = self.reg(RAX, 1);
        let high = al.checked_div(base).ok_or(Fault::De)?;
        self.set_reg(RAX, 2, high << 8);
        self.result_in_al(al % base, 0);
        Ok(())
    }

    /// AAD: AL is AH times the base plus AL, and AH is zero.
    fn join_digits(&mut self) {
        let Operand::Imm(base) = self.insn.operands[0] else { return };
        let ax = self.reg(RAX, 2);
        let al = (ax & 0xff) + (ax >> 8) * base;
        self.set_reg(RAX, 2, 0);
        self.result_in_al(al & 0xff, 0);
    }
}
