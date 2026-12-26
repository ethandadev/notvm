//! Where the flags are.
//!
//! An instruction does not make its flags. It remembers how they can be worked out ([`Recipe`]) from values
//! that are in the guest's registers anyway, or that it puts into [`FIRST`] and [`SECOND`] because they will
//! not be. That is what a fault's row in the table says, and it costs nothing while nothing faults. Only what a
//! later instruction takes as a condition or a carry is made, in NZCV, by the operation itself.
//!
//! [`Emit::save`] works flags out into the saved RFLAGS, for what looks at them there and where code ends.

use alloc::vec::Vec;
use core::mem::offset_of;

use notvm_x86::{Insn, Op};

use super::{context, mask, size, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{remembered, Context, FlagState, Flags, Kind, Place, Recipe, Source, WHOLE};
use crate::x86;
use crate::{Order, Through};

/// The flags NZCV has room for.
pub(super) const NZCV_FLAGS: Flags = Flags(Flags::SF.0 | Flags::ZF.0 | Flags::CF.0 | Flags::OF.0);

const HELD: [(Source, Reg); 2] = [(Source::First, FIRST), (Source::Second, SECOND)];

/// Where a flag is in [`SAVED`].
pub(super) fn saved_bit(flag: Flags) -> u32 {
    FLAGS_AT + flag.bit()
}

fn index_of(flag: Flags) -> usize {
    match flag {
        Flags::CF => 0,
        Flags::PF => 1,
        Flags::AF => 2,
        Flags::ZF => 3,
        Flags::SF => 4,
        _ => 5,
    }
}

impl Recipe {
    fn uses(&self, source: Source) -> bool {
        self.x == source || self.y == source
    }
}

impl Emit {
    /// The flags of the instruction in hand that somebody will look at.
    pub(super) fn wanted(&self) -> Flags {
        let may = self.effect.writes;
        self.after & may
    }

    /// Those that a later instruction takes from NZCV.
    pub(super) fn wanted_soon(&self) -> Flags {
        self.soon & self.effect.writes & NZCV_FLAGS
    }

    pub(super) fn place(&self, flag: Flags) -> Place {
        self.places.0[index_of(flag)]
    }

    pub(super) fn set_place(&mut self, flags: Flags, place: Place) {
        for (at, flag) in Flags::EACH.into_iter().enumerate() {
            if flags.has(flag) {
                self.places.0[at] = place;
                self.cached[at] = match place {
                    Place::Nzcv => Some(false),
                    Place::NzcvInverted => Some(true),
                    _ => None,
                };
            }
        }
    }

    /// NZCV has these flags too, CF the other way round if `inverted`.
    pub(super) fn cache(&mut self, flags: Flags, inverted: bool) {
        for (at, flag) in Flags::EACH.into_iter().enumerate() {
            if flags.has(flag) {
                self.cached[at] = Some(inverted && flag == Flags::CF);
            }
        }
    }

    fn cached(&self, flag: Flags) -> Option<bool> {
        self.cached[index_of(flag)]
    }

    /// Of `flags`, those for which `is` holds.
    fn those(&self, flags: Flags, is: impl Fn(&Emit, Flags) -> bool) -> Flags {
        let each = Flags::EACH.into_iter().filter(|&f| flags.has(f) && is(self, f));
        each.fold(Flags::NONE, |all, f| all | f)
    }

    /// Of `flags`, those worked out from `source`.
    fn users(&self, flags: Flags, source: Source) -> Flags {
        self.those(flags, |e, f| match e.place(f) {
            Place::From(recipe) => recipe.uses(source),
            Place::Before => HELD.iter().any(|&(held, _)| held == source),
            _ => false,
        })
    }

    /// Before an instruction does anything: flags that it reads are where it can, and what it leaves as it was
    /// does not depend on registers that it writes.
    pub(super) fn make_way(&mut self, insn: &Insn) -> Result {
        self.taken = [false; 2];
        let reads = self.effect.reads;
        match insn.op {
            // They ask for a condition themselves.
            Op::Jcc | Op::Cmovcc | Op::Setcc => {}
            Op::Adc | Op::Sbb if self.cached(Flags::CF).is_some() => {}
            Op::Shl | Op::Shr | Op::Sar | Op::Rol | Op::Ror | Op::Shld | Op::Shrd => self.save(reads & self.after)?,
            Op::Rcl | Op::Rcr => self.save(reads & (self.after | Flags::CF))?,
            _ => self.save(reads)?,
        }
        let stay = self.after - self.effect.writes;
        if self.effect.writes != Flags::NONE {
            // Of what the block before left, all or nothing is kept.
            let before = self.those(stay, |e, f| e.place(f) == Place::Before);
            self.save(before)?;
        }
        // Before a fault every flag counts, and what they need must stay where it is.
        let live = if self.effect.faults { Flags::ALL } else { stay };
        let written = x86::written(insn);
        for n in (0..16).filter(|n| written >> n & 1 != 0) {
            let from = Source::Guest(n);
            let users = self.users(stay, from);
            if users == Flags::NONE {
                continue;
            }
            let Some((to, register)) = HELD.into_iter().find(|&(held, _)| self.users(live, held) == Flags::NONE) else {
                self.save(users)?;
                continue;
            };
            self.asm.mov(Size::X, register, GUEST[usize::from(n)]);
            for (at, flag) in Flags::EACH.into_iter().enumerate() {
                if let (true, Place::From(recipe)) = (users.has(flag), &mut self.places.0[at]) {
                    for source in [&mut recipe.x, &mut recipe.y] {
                        if *source == from {
                            *source = to;
                        }
                    }
                }
            }
        }
        // Room for what the instruction will have to remember of its own.
        let held = HELD.map(|(held, _)| self.users(stay, held));
        let free = held.iter().filter(|&&users| users == Flags::NONE).count();
        if self.wanted() != Flags::NONE && free < x86::kept_values(insn) {
            self.save(held[0] | held[1])?;
        }
        self.written = written;
        Ok(())
    }

    /// Where the value now in `r` will be after the instruction in hand: in the guest's register that it is,
    /// unless the instruction writes that, else put away.
    pub(super) fn source(&mut self, r: Reg) -> core::result::Result<Source, Error> {
        if let Some(n) = GUEST.iter().position(|&g| g == r) {
            if self.written >> n & 1 == 0 {
                return Ok(Source::Guest(n as u8));
            }
        }
        let stay = self.after - self.effect.writes;
        for (at, (held, register)) in HELD.into_iter().enumerate() {
            if !self.taken[at] && self.users(stay, held) == Flags::NONE {
                self.taken[at] = true;
                self.asm.mov(Size::X, register, r);
                return Ok(held);
            }
        }
        // `kept_values` says too little.
        Err(Error::Register)
    }

    /// The register that a value was put away in, if it was.
    pub(super) fn taken_value(&self, source: Option<Source>) -> Option<Reg> {
        HELD.into_iter().find(|&(held, _)| Some(held) == source).map(|(_, register)| register)
    }

    /// The same for a number of `bytes`, which most often fits in the recipe.
    pub(super) fn number(&mut self, value: u64, bytes: u8, tmp: Reg) -> core::result::Result<Source, Error> {
        let short = value as i32;
        if (short as u64 ^ value) & mask(bytes) == 0 {
            return Ok(Source::Number(short));
        }
        self.asm.mov_imm(Size::X, tmp, value)?;
        self.source(tmp)
    }

    /// The flags of a logic operation whose result is in `r`, or will be in it when the instruction is done if
    /// it is a guest's.
    pub(super) fn logic_flags(&mut self, r: Reg, bytes: u8) -> Result {
        if self.wanted() == Flags::NONE {
            self.set_place(self.effect.writes, Place::Saved);
            return Ok(());
        }
        let x = match GUEST.iter().position(|&g| g == r) {
            Some(n) => Source::Guest(n as u8),
            None => self.source(r)?,
        };
        self.logic_flags_of(r, x, bytes)
    }

    /// The same, `x` being where the result will be once the instruction is done.
    pub(super) fn logic_flags_of(&mut self, r: Reg, x: Source, bytes: u8) -> Result {
        let writes = self.effect.writes;
        let soon = self.wanted_soon();
        if soon != Flags::NONE {
            self.free_nzcv_for_writes()?;
            self.test_result(r, bytes)?;
        }
        self.set_place(writes, Place::From(Recipe { kind: Kind::And, bytes, x, y: Source::Number(-1) }));
        if soon != Flags::NONE {
            // C and V came out clear.
            self.cache(writes & NZCV_FLAGS, false);
        }
        Ok(())
    }

    // Working flags out.

    /// Make [`SAVED`] ready for flags to be put into it. Nobody looks any more at what the block before left.
    pub(super) fn open(&mut self) -> Result {
        if !self.open {
            self.open = true;
            self.asm.wide(Wide::Movk, Size::X, SAVED, 0, FLAGS_AT)?;
            for place in &mut self.places.0 {
                if *place == Place::Before {
                    *place = Place::Saved;
                }
            }
        }
        Ok(())
    }

    /// The flags that the block before left, all of them, in their bits. T1 to T4, ADDR, ADDR2, FLAG, TAG and
    /// NZCV are lost.
    fn settle(&mut self) -> Result {
        self.asm.ldr(Width::X, ADDR, context(offset_of!(Context, settle)))?;
        self.asm.blr(ADDR);
        self.open = true;
        self.places = FlagState::default();
        self.cached = [None; 6];
        Ok(())
    }

    fn put(&mut self, flag: Flags, from: impl RegZr) -> Result {
        self.open()?;
        self.asm.field(Field::Bfi, Size::X, SAVED, from, saved_bit(flag), 1)
    }

    /// Put these flags in their bits of the saved RFLAGS. NZCV is changed only if one of them has to be worked
    /// out; then T1 to T4, ADDR and ADDR2 are lost too, else only FLAG.
    pub(super) fn save(&mut self, flags: Flags) -> Result {
        if self.those(flags, |e, f| e.place(f) == Place::Before) != Flags::NONE {
            return self.settle();
        }
        let mut rest = Flags::NONE;
        for flag in Flags::EACH {
            if !flags.has(flag) || self.place(flag) == Place::Saved {
                continue;
            }
            if self.cached(flag).is_some() {
                let cond = self.holds(flag);
                self.asm.cset(Size::W, FLAG, cond)?;
                self.put(flag, FLAG)?;
            } else if self.place(flag) == Place::Zero {
                self.put(flag, ZR)?;
            } else {
                rest = rest | flag;
                continue;
            }
            // NZCV still has it.
            self.places.0[index_of(flag)] = Place::Saved;
        }
        for flag in Flags::EACH {
            if let (true, Place::From(recipe)) = (rest.has(flag), self.place(flag)) {
                let same = self.those(rest, |e, f| e.place(f) == Place::From(recipe));
                self.work_out(&recipe, same)?;
                for (at, flag) in Flags::EACH.into_iter().enumerate() {
                    if same.has(flag) {
                        self.places.0[at] = Place::Saved;
                    }
                }
                rest = rest - same;
            }
        }
        Ok(())
    }

    fn value_of(&mut self, source: Source, tmp: Reg) -> core::result::Result<Reg, Error> {
        Ok(match source {
            Source::Guest(n) => GUEST[usize::from(n)],
            Source::First => FIRST,
            Source::Second => SECOND,
            Source::Number(n) => {
                self.asm.mov_imm(Size::X, tmp, n as u64)?;
                tmp
            }
        })
    }

    /// Do the operation again for NZCV, and say where its result is, how far up in the register, and where its
    /// operands are. Only for those whose flags are arm64's.
    fn again(&mut self, recipe: &Recipe) -> core::result::Result<(Reg, u32, Option<Reg>, Reg), Error> {
        let bytes = recipe.bytes;
        let s = size(bytes);
        let shift = if bytes < 4 { 32 - 8 * u32::from(bytes) } else { 0 };
        self.free_nzcv(Flags::ALL)?;
        let x = self.value_of(recipe.x, T1)?;
        let mut y = T2;
        if recipe.kind != Kind::Negated {
            y = self.value_of(recipe.y, T2)?;
        }
        let whole = |e: &mut Emit, how| e.asm.add_sub(how, s, T4, x, y, Shift::Lsl, 0);
        let (how, x) = match recipe.kind {
            Kind::And => {
                self.asm.logic(Logic::And, s, T3, x, y, Shift::Lsl, 0)?;
                self.test_result(T3, bytes)?;
                self.cache_recipe(recipe, false);
                return Ok((T3, 0, None, T2));
            }
            Kind::Add => (AddSub::Adds, Some(x)),
            Kind::Added => {
                whole(self, AddSub::Sub)?;
                (AddSub::Adds, Some(T4))
            }
            Kind::Sub => (AddSub::Subs, Some(x)),
            Kind::Subtracted => {
                whole(self, AddSub::Add)?;
                (AddSub::Subs, Some(T4))
            }
            Kind::Negated => {
                self.asm.add_sub(AddSub::Sub, s, y, ZR, x, Shift::Lsl, 0)?;
                (AddSub::Subs, None)
            }
            _ => return Err(Error::Form),
        };
        match x {
            Some(x) if shift != 0 => {
                self.asm.shift_imm(ShiftImm::Lsl, Size::W, T3, x, shift)?;
                self.asm.add_sub(how, Size::W, T3, T3, y, Shift::Lsl, shift)?;
            }
            Some(x) => self.asm.add_sub(how, s, T3, x, y, Shift::Lsl, 0)?,
            None => self.asm.add_sub(how, s, T3, ZR, y, Shift::Lsl, shift)?,
        }
        self.cache_recipe(recipe, how == AddSub::Subs);
        Ok((T3, shift, x, y))
    }

    /// NZCV has the flags of `recipe`, for all that are worked out from it.
    fn cache_recipe(&mut self, recipe: &Recipe, inverted: bool) {
        let flags = self.those(NZCV_FLAGS, |e, f| e.place(f) == Place::From(*recipe));
        self.cache(flags, inverted);
    }

    /// Work `flags`, all of which have this recipe, out into the saved RFLAGS.
    fn work_out(&mut self, recipe: &Recipe, flags: Flags) -> Result {
        if self.is_arithmetic(recipe) && (flags & NZCV_FLAGS) == Flags::NONE {
            return self.low_flags(recipe, flags);
        }
        let bytes = recipe.bytes;
        let bits = 8 * u32::from(bytes);
        let bit = |e: &mut Emit, d: Reg, from: Reg, at: u32| e.asm.field(Field::Ubfx, Size::X, d, from, at, 1);
        let count = match recipe.y {
            Source::Number(n) => n as u32,
            _ => 0,
        };
        match recipe.kind {
            Kind::Add | Kind::Added | Kind::Sub | Kind::Subtracted | Kind::Negated | Kind::And => {
                let (result, shift, x, y) = self.again(recipe)?;
                for flag in Flags::EACH {
                    if (flags & NZCV_FLAGS).has(flag) {
                        let cond = self.holds(flag);
                        self.asm.cset(Size::W, FLAG, cond)?;
                        self.put(flag, FLAG)?;
                    }
                }
                if flags.has(Flags::PF | Flags::AF) && shift != 0 {
                    self.asm.shift_imm(ShiftImm::Lsr, Size::W, result, result, shift)?;
                }
                if flags.has(Flags::PF) {
                    self.parity(FLAG, result)?;
                    self.put(Flags::PF, FLAG)?;
                }
                if flags.has(Flags::AF) {
                    if recipe.kind == Kind::And {
                        return self.put(Flags::AF, ZR);
                    }
                    self.asm.logic(Logic::Eor, Size::W, FLAG, y, result, Shift::Lsl, 0)?;
                    if let Some(x) = x {
                        self.asm.logic(Logic::Eor, Size::W, FLAG, FLAG, x, Shift::Lsl, 0)?;
                    }
                    self.asm.shift_imm(ShiftImm::Lsr, Size::W, FLAG, FLAG, 4)?;
                    self.put(Flags::AF, FLAG)?;
                }
                Ok(())
            }
            Kind::Shl | Kind::Shr | Kind::Sar => {
                let (value, result) = (T1, T3);
                let x = self.value_of(recipe.x, T1)?;
                let how = match recipe.kind {
                    Kind::Shl => ShiftImm::Lsl,
                    Kind::Shr => ShiftImm::Lsr,
                    _ => ShiftImm::Asr,
                };
                if recipe.kind == Kind::Sar {
                    self.sign_extend(value, x, bytes)?;
                } else {
                    self.zero_extend(value, x, bytes)?;
                }
                self.asm.shift_imm(how, Size::X, result, value, count)?;
                if flags.has(Flags::CF | Flags::OF) {
                    // CF in T2, OF in T4.
                    match recipe.kind {
                        Kind::Shl if count <= bits => bit(self, T2, value, bits - count)?,
                        Kind::Shl => self.asm.mov_imm(Size::X, T2, 0)?,
                        _ => bit(self, T2, value, count - 1)?,
                    }
                    if flags.has(Flags::CF) {
                        self.put(Flags::CF, T2)?;
                    }
                    if flags.has(Flags::OF) {
                        match recipe.kind {
                            Kind::Shl => {
                                bit(self, T4, result, bits - 1)?;
                                self.asm.logic(Logic::Eor, Size::X, T4, T4, T2, Shift::Lsl, 0)?;
                            }
                            Kind::Shr => bit(self, T4, value, bits - 1)?,
                            _ => self.asm.mov_imm(Size::X, T4, 0)?,
                        }
                        self.put(Flags::OF, T4)?;
                    }
                }
                self.put_result(result, bytes, flags)
            }
            Kind::Rol | Kind::Ror => {
                let x = self.value_of(recipe.x, T1)?;
                let (carry, other) = if recipe.kind == Kind::Rol { (0, bits - 1) } else { (bits - 1, bits - 2) };
                bit(self, T2, x, carry)?;
                if flags.has(Flags::CF) {
                    self.put(Flags::CF, T2)?;
                }
                if flags.has(Flags::OF) {
                    bit(self, T4, x, other)?;
                    self.asm.logic(Logic::Eor, Size::X, T4, T4, T2, Shift::Lsl, 0)?;
                    self.put(Flags::OF, T4)?;
                }
                Ok(())
            }
            Kind::MulSigned | Kind::MulUnsigned => {
                self.free_nzcv(Flags::ALL)?;
                let signed = recipe.kind == Kind::MulSigned;
                let x = self.value_of(recipe.x, T2)?;
                let y = self.value_of(recipe.y, T4)?;
                self.product(x, y, bytes, signed)?;
                self.product_over(signed, bytes, T1)?;
                for flag in [Flags::CF, Flags::OF] {
                    if flags.has(flag) {
                        self.put(flag, T4)?;
                    }
                }
                Ok(())
            }
            Kind::Zero => {
                let x = self.value_of(recipe.x, T1)?;
                self.put_result(x, bytes, flags)
            }
            Kind::Carried => {
                let x = self.value_of(recipe.x, T1)?;
                let y = self.value_of(recipe.y, T2)?;
                if flags.has(Flags::PF) {
                    self.parity(FLAG, x)?;
                    self.put(Flags::PF, FLAG)?;
                }
                if flags.has(Flags::AF) {
                    self.asm.logic(Logic::Eor, Size::W, FLAG, x, y, Shift::Lsl, 0)?;
                    self.asm.shift_imm(ShiftImm::Lsr, Size::W, FLAG, FLAG, 4)?;
                    self.put(Flags::AF, FLAG)?;
                }
                Ok(())
            }
        }
    }

    /// PF and AF of an operation whose other flags are elsewhere. NZCV stays.
    fn low_flags(&mut self, recipe: &Recipe, flags: Flags) -> Result {
        let x = self.value_of(recipe.x, T1)?;
        let y = self.value_of(recipe.y, T2)?;
        // The value that is not there: the result, or what it was made from.
        let other = |e: &mut Emit, how| e.asm.add_sub(how, Size::W, T4, x, y, Shift::Lsl, 0);
        let mut result = x;
        match recipe.kind {
            Kind::And if recipe.y == Source::Number(-1) => {}
            Kind::And => {
                self.asm.logic(Logic::And, Size::W, T4, x, y, Shift::Lsl, 0)?;
                result = T4;
            }
            Kind::Add | Kind::Sub => {
                other(self, if recipe.kind == Kind::Add { AddSub::Add } else { AddSub::Sub })?;
                result = T4;
            }
            _ if !flags.has(Flags::AF) => {}
            Kind::Added => other(self, AddSub::Sub)?,
            Kind::Subtracted => other(self, AddSub::Add)?,
            // Zero, and what was taken from it.
            _ => self.asm.add_sub(AddSub::Sub, Size::W, T4, ZR, x, Shift::Lsl, 0)?,
        }
        if flags.has(Flags::PF) {
            self.parity(FLAG, result)?;
            self.put(Flags::PF, FLAG)?;
        }
        if flags.has(Flags::AF) {
            if recipe.kind == Kind::And {
                return self.put(Flags::AF, ZR);
            }
            self.asm.logic(Logic::Eor, Size::W, FLAG, T4, x, Shift::Lsl, 0)?;
            if recipe.kind != Kind::Negated {
                self.asm.logic(Logic::Eor, Size::W, FLAG, FLAG, y, Shift::Lsl, 0)?;
            }
            self.asm.shift_imm(ShiftImm::Lsr, Size::W, FLAG, FLAG, 4)?;
            self.put(Flags::AF, FLAG)?;
        }
        Ok(())
    }

    fn is_arithmetic(&self, recipe: &Recipe) -> bool {
        use Kind::*;
        matches!(recipe.kind, Add | Added | Sub | Subtracted | Negated | And)
    }

    /// Whether [`save`](Emit::save) would have to work one of these out in NZCV.
    pub(super) fn saving_takes_nzcv(&self, flags: Flags) -> bool {
        let takes = |e: &Emit, f| match e.place(f) {
            Place::From(recipe) if e.cached(f).is_none() => match recipe.kind {
                Kind::MulSigned | Kind::MulUnsigned => true,
                Kind::Shl | Kind::Shr | Kind::Sar | Kind::Zero => f == Flags::ZF,
                _ => e.is_arithmetic(&recipe) && NZCV_FLAGS.has(f),
            },
            _ => false,
        };
        self.those(flags, takes) != Flags::NONE
    }

    /// PF, ZF and SF of a result, and AF clear.
    fn put_result(&mut self, r: Reg, bytes: u8, flags: Flags) -> Result {
        if flags.has(Flags::AF) {
            self.put(Flags::AF, ZR)?;
        }
        if flags.has(Flags::PF) {
            self.parity(FLAG, r)?;
            self.put(Flags::PF, FLAG)?;
        }
        if flags.has(Flags::SF) {
            self.asm.field(Field::Ubfx, Size::X, FLAG, r, 8 * u32::from(bytes) - 1, 1)?;
            self.put(Flags::SF, FLAG)?;
        }
        if flags.has(Flags::ZF) {
            self.free_nzcv(Flags::ALL)?;
            self.test_result(r, bytes)?;
            self.asm.cset(Size::W, FLAG, Cond::Eq)?;
            self.put(Flags::ZF, FLAG)?;
        }
        Ok(())
    }

    /// PF of the low byte of `from`, in bit 0 of `d`; the bits above are to be ignored.
    pub(super) fn parity(&mut self, d: Reg, from: Reg) -> Result {
        self.asm.logic(Logic::Eor, Size::W, d, from, from, Shift::Lsr, 4)?;
        self.asm.logic(Logic::Eor, Size::W, d, d, d, Shift::Lsr, 2)?;
        // Not the parity: PF is set for an even number of ones.
        self.asm.logic(Logic::Eon, Size::W, d, d, d, Shift::Lsr, 1)
    }

    /// The condition on NZCV that is true when a flag held there is set.
    fn holds(&self, flag: Flags) -> Cond {
        match (flag, self.cached(flag)) {
            (Flags::SF, _) => Cond::Mi,
            (Flags::ZF, _) => Cond::Eq,
            (Flags::OF, _) => Cond::Vs,
            (_, Some(true)) => Cond::Lo,
            _ => Cond::Hs,
        }
    }

    /// NZCV is about to be overwritten: save what is nowhere else and still wanted.
    pub(super) fn free_nzcv(&mut self, keep: Flags) -> Result {
        let held = self.those(Flags::ALL, |e, f| matches!(e.place(f), Place::Nzcv | Place::NzcvInverted));
        // A fault later in this instruction wants every flag as it was before it.
        let keep = if self.effect.faults { Flags::ALL } else { keep };
        self.save(held & keep)?;
        self.set_place(held, Place::Saved);
        self.cached = [None; 6];
        Ok(())
    }

    /// Before an instruction that sets all of NZCV: what it does not write itself must survive.
    pub(super) fn free_nzcv_for_writes(&mut self) -> Result {
        let keep = self.after - self.effect.writes;
        self.free_nzcv(keep)
    }

    /// CF as 0 or 1 in `d`, leaving NZCV alone.
    pub(super) fn carry_value(&mut self, d: Reg) -> Result {
        if self.cached(Flags::CF).is_some() {
            let cond = self.holds(Flags::CF);
            return self.asm.cset(Size::W, d, cond);
        }
        match self.place(Flags::CF) {
            Place::Zero => self.asm.mov_imm(Size::W, d, 0),
            Place::Saved => self.asm.field(Field::Ubfx, Size::X, d, SAVED, saved_bit(Flags::CF), 1),
            // `make_way` has seen to it.
            _ => Err(Error::Form),
        }
    }

    /// Have CF in C, as it is or (`inverted`) the other way round. The rest of NZCV stays.
    pub(super) fn carry_to_c(&mut self, inverted: bool) -> Result {
        let now = match self.cached(Flags::CF) {
            Some(now) => now,
            None => {
                match self.place(Flags::CF) {
                    Place::Zero => self.asm.rmif(ZR, 0, 0b0010)?,
                    // Turned right by this, CF lands on C, which is bit 1.
                    Place::Saved => self.asm.rmif(SAVED, FLAGS_AT - 1, 0b0010)?,
                    _ => return Err(Error::Form),
                }
                false
            }
        };
        if now != inverted {
            self.asm.cfinv();
        }
        let at = index_of(Flags::CF);
        self.cached[at] = Some(inverted);
        if matches!(self.places.0[at], Place::Nzcv | Place::NzcvInverted) {
            self.places.0[at] = if inverted { Place::NzcvInverted } else { Place::Nzcv };
        }
        Ok(())
    }

    /// Put into NZCV what condition `cc` looks at, and say which arm64 condition means it. T1 to T4, ADDR and
    /// ADDR2 are lost.
    pub(super) fn condition(&mut self, cc: u8) -> core::result::Result<Cond, Error> {
        let needed = x86::condition_reads(cc);
        if needed == Flags::PF {
            self.save(Flags::PF)?;
            // PF goes into Z, where ZF may be.
            self.free_nzcv(Flags::ALL)?;
            self.asm.rmif(SAVED, FLAGS_AT, 0b0100)?;
            return Ok(if cc & 1 == 0 { Cond::Eq } else { Cond::Ne });
        }
        if self.those(needed, |e, f| e.place(f) == Place::Before) != Flags::NONE {
            self.settle()?;
        }
        let missing = |e: &Emit| e.those(needed, |e, f| e.cached(f).is_none());
        if missing(self) != Flags::NONE {
            self.make_again(needed)?;
        }
        for (flag, turn, bit) in [(Flags::SF, 4, 0b1000), (Flags::ZF, 4, 0b0100), (Flags::OF, 11, 0b0001)] {
            if missing(self).has(flag) {
                match self.place(flag) {
                    Place::Zero => self.asm.rmif(ZR, 0, bit)?,
                    _ => self.asm.rmif(SAVED, FLAGS_AT + turn, bit)?,
                }
                self.cache(flag, false);
            }
        }
        if missing(self).has(Flags::CF) {
            self.carry_to_c(false)?;
        }
        // Unsigned "below or equal" is arm64's LS only with the carry as a subtraction leaves it.
        if cc >> 1 == 3 {
            self.carry_to_c(true)?;
        }
        let cond = match cc >> 1 {
            0 => Cond::Vs,
            1 => self.holds(Flags::CF),
            2 => Cond::Eq,
            3 => Cond::Ls,
            4 => Cond::Mi,
            6 => Cond::Lt,
            _ => Cond::Le,
        };
        if cc & 1 == 0 {
            Ok(cond)
        } else {
            cond.invert().ok_or(Error::Form)
        }
    }

    /// Have each of these flags in NZCV, or saved, or known to be clear.
    fn make_again(&mut self, needed: Flags) -> Result {
        let first = Flags::EACH.into_iter().find(|&f| needed.has(f) && self.cached(f).is_none());
        if let Some(Place::From(recipe)) = first.map(|f| self.place(f)) {
            let all = self.those(needed, |e, f| e.place(f) == Place::From(recipe)) == needed;
            let one = self.is_arithmetic(&recipe);
            if all && one {
                self.again(&recipe)?;
                return Ok(());
            }
        }
        // Working one out may take another from NZCV, so all of them.
        let out = self.those(needed, |e, f| matches!(e.place(f), Place::From(_)));
        self.save(out)
    }

    /// At a block's end: leave the flags for the next one, remembered if they are all one operation's, else
    /// saved. NZCV stays if [`saving_takes_nzcv`](Emit::saving_takes_nzcv) says no.
    pub(super) fn hand_over(&mut self) -> Result {
        let Some((recipe, status)) = self.one_recipe() else {
            // What the block before left can stay as it is.
            if self.places.0 != [Place::Before; 6] {
                self.save(Flags::ALL)?;
            }
            return Ok(());
        };
        let (mut x, mut y) = (recipe.x, recipe.y);
        if y == Source::First && x != Source::First {
            // Out of the way of x.
            self.asm.mov(Size::X, FLAG, FIRST);
            if x == Source::Second {
                self.asm.mov(Size::X, FIRST, SECOND);
                x = Source::First;
            }
            self.asm.mov(Size::X, SECOND, FLAG);
            y = Source::Second;
        }
        for (source, held, to) in [(x, Source::First, FIRST), (y, Source::Second, SECOND)] {
            if source != held {
                let from = self.value_of(source, to)?;
                if from != to {
                    self.asm.mov(Size::X, to, from);
                }
            }
        }
        self.asm.wide(Wide::Movk, Size::X, SAVED, status.into(), FLAGS_AT)
    }

    /// Whether [`hand_over`](Emit::hand_over) will have to save flags one by one.
    pub(super) fn mixed(&self) -> bool {
        self.one_recipe().is_none()
    }

    /// The operation that all the flags are of, and how the next block is told.
    fn one_recipe(&self) -> Option<(Recipe, u16)> {
        let Place::From(recipe) = self.places.0[0] else { return None };
        let same = self.places.0.iter().all(|&p| p == self.places.0[0]);
        same.then_some(())?;
        Some((recipe, remembered(recipe.kind, recipe.bytes)?))
    }
}

/// The code of [`Glue::settle`](crate::Glue): a table of branches by what is remembered, each to the code that
/// works the flags of that operation out.
pub(crate) fn settle() -> core::result::Result<Vec<u32>, Error> {
    let mut e = Emit::new(0, Order::Tso, Through::Address);
    let (done, table) = (e.asm.label(), e.asm.label());
    e.asm.tbz(SAVED, REMEMBERED, done)?;
    e.asm.field(Field::Ubfx, Size::X, T1, SAVED, FLAGS_AT, 5)?;
    e.asm.wide(Wide::Movk, Size::X, SAVED, 0, FLAGS_AT)?;
    e.asm.adr(T2, table)?;
    e.asm.add_sub(AddSub::Add, Size::X, T2, T2, T1, Shift::Lsl, 2)?;
    e.asm.br(T2);
    e.asm.bind(done)?;
    e.asm.ret(TAG);
    e.asm.bind(table)?;
    let all: Vec<_> =
        WHOLE.into_iter().flat_map(|kind| [1, 2, 4, 8].map(|bytes| (kind, bytes, e.asm.label()))).collect();
    for &(_, _, label) in &all {
        e.asm.b(label)?;
    }
    for (kind, bytes, label) in all {
        e.asm.bind(label)?;
        e.set_place(Flags::ALL, Place::From(Recipe { kind, bytes, x: Source::First, y: Source::Second }));
        e.save(Flags::ALL)?;
        e.asm.ret(TAG);
    }
    e.asm.finish()
}
