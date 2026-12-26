//! Constants in a register, in as few instructions as we know.

use super::*;

ops!(
    /// MOVN, MOVZ and MOVK: 16 bits of a register, the rest ones, zeros or kept.
    Wide { Movn = 0, Movz = 2, Movk = 3 }
);

fn chunk(value: u64, at: u32) -> u32 {
    (value >> (at * 16)) as u32 & 0xffff
}

/// How many of the chunks a move of one kind and its MOVKs must write.
fn chunks_not(value: u64, chunks: u32, filler: u32) -> u32 {
    (0..chunks).filter(|&at| chunk(value, at) != filler).count() as u32
}

/// Every value an X register can be given by one logical immediate.
fn logical_values() -> impl Iterator<Item = u64> {
    [2u32, 4, 8, 16, 32, 64].into_iter().flat_map(|element| {
        (1..element).flat_map(move |ones| {
            (0..element).map(move |rotate| {
                let mask = u64::MAX >> (64 - element);
                let run = (1u64 << ones) - 1;
                let turned = if rotate == 0 { run } else { (run >> rotate | run << (element - rotate)) & mask };
                turned * (u64::MAX / mask)
            })
        })
    })
}

/// A logical immediate `b` with `need <= b <= within`, bit by bit.
fn logical_between(need: u64, within: u64) -> Option<u64> {
    [2u32, 4, 8, 16, 32, 64].into_iter().find_map(|element| {
        // What an element may and must hold, so that its repetition does.
        let (mut may, mut must, mut turn) = (within, need, element);
        while turn < 64 {
            may &= may.rotate_right(turn);
            must |= must.rotate_right(turn);
            turn *= 2;
        }
        if must & !may != 0 || may == 0 {
            return None;
        }
        let mask = u64::MAX >> (64 - element);
        let (may, must) = (may & mask, must & mask);
        let repeat = |part: u64| part * (u64::MAX / mask);
        if may == mask {
            // Every bit is allowed: leave out one that is not needed.
            let free = !must & mask;
            return (free != 0).then(|| repeat(mask & !(free & free.wrapping_neg())));
        }
        // Turn the element so that its top bit is one that is not allowed: no run of `may` then wraps.
        let turn = |part: u64, by: u32| if by == 0 { part } else { (part >> by | part << (element - by)) & mask };
        let by = ((!may & mask).trailing_zeros() + 1) % element;
        let (may, must) = (turn(may, by), turn(must, by));
        let first = if must != 0 { must } else { may }.trailing_zeros();
        let below = !may & ((1u64 << first) - 1);
        let low = 64 - below.leading_zeros();
        let high = first + (may >> first).trailing_ones();
        let run = (u64::MAX >> (64 - high)) & !((1u64 << low) - 1);
        (must & !run == 0 && run != 0).then(|| repeat(turn(run, (element - by) % element)))
    })
}

/// One instruction of a plan.
enum Step {
    Wide(Wide, Size, u32, u32),
    Logical(u32, Size, u64),
    /// ORR of the register with itself shifted left by 32.
    Double,
}

struct Plan {
    steps: [Step; 4],
    len: usize,
}

impl Plan {
    fn new() -> Plan {
        Plan { steps: [Step::Double, Step::Double, Step::Double, Step::Double], len: 0 }
    }

    fn push(mut self, step: Step) -> Plan {
        self.steps[self.len] = step;
        self.len += 1;
        self
    }

    /// The MOVKs that make `value` out of `from`.
    fn patch(mut self, from: u64, value: u64) -> Plan {
        for at in 0..4 {
            if chunk(from, at) != chunk(value, at) {
                self = self.push(Step::Wide(Wide::Movk, Size::X, chunk(value, at), at));
            }
        }
        self
    }
}

/// MOVZ or MOVN, then MOVK for what is left.
fn moves(size: Size, value: u64) -> Plan {
    let chunks = size.bits() / 16;
    let (kind, filler) = if chunks_not(value, chunks, 0xffff) < chunks_not(value, chunks, 0) {
        (Wide::Movn, 0xffff)
    } else {
        (Wide::Movz, 0)
    };
    let first = (0..chunks).find(|&at| chunk(value, at) != filler).unwrap_or(0);
    let part = if kind == Wide::Movn { !chunk(value, first) & 0xffff } else { chunk(value, first) };
    let mut plan = Plan::new().push(Step::Wide(kind, size, part, first));
    for at in first + 1..chunks {
        if chunk(value, at) != filler {
            plan = plan.push(Step::Wide(Wide::Movk, size, chunk(value, at), at));
        }
    }
    plan
}

fn single_move(value: u64) -> bool {
    chunks_not(value, 4, 0) <= 1 || chunks_not(value, 4, 0xffff) <= 1
}

fn one(value: u64) -> Option<Plan> {
    let plan = moves(Size::X, value);
    if plan.len == 1 {
        return Some(plan);
    }
    if let Ok(low) = u32::try_from(value) {
        let plan = moves(Size::W, u64::from(low));
        if plan.len == 1 {
            return Some(plan);
        }
        if bitmask(Size::W, value).is_some() {
            return Some(Plan::new().push(Step::Logical(1, Size::W, value)));
        }
    }
    bitmask(Size::X, value).map(|_| Plan::new().push(Step::Logical(1, Size::X, value)))
}

fn two(value: u64) -> Option<Plan> {
    let plain = moves(Size::X, value);
    if plain.len == 2 {
        return Some(plain);
    }
    if let Ok(low) = u32::try_from(value) {
        return Some(moves(Size::W, u64::from(low)));
    }
    let logical = |opc, value| Step::Logical(opc, Size::X, value);
    if value as u32 == (value >> 32) as u32 {
        if let Some(half) = one(u64::from(value as u32)) {
            return Some(half.push(Step::Double));
        }
    }
    for first in logical_values() {
        // A logical immediate and one MOVK.
        let differ = first ^ value;
        if (0..4).any(|at| differ & !(0xffff << (at * 16)) == 0) {
            return Some(Plan::new().push(logical(1, first)).patch(first, value));
        }
        // Two logical immediates, by EOR, ORR or AND.
        if bitmask(Size::X, differ).is_some() {
            return Some(Plan::new().push(logical(1, first)).push(logical(2, differ)));
        }
        if first & !value == 0 {
            if let Some(second) = logical_between(value & !first, value) {
                return Some(Plan::new().push(logical(1, first)).push(logical(1, second)));
            }
        }
        if value & !first == 0 {
            if let Some(second) = logical_between(!value & first, !value) {
                return Some(Plan::new().push(logical(1, first)).push(logical(0, !second)));
            }
        }
        // MOVZ or MOVN, then EOR.
        if single_move(differ) {
            return Some(moves(Size::X, differ).push(logical(2, first)));
        }
    }
    None
}

fn three(value: u64) -> Option<Plan> {
    let plain = moves(Size::X, value);
    if plain.len == 3 {
        return Some(plain);
    }
    if value as u32 == (value >> 32) as u32 {
        return Some(moves(Size::W, u64::from(value as u32)).push(Step::Double));
    }
    let near = |first: u64| (0..4).filter(|&at| chunk(first, at) != chunk(value, at)).count() <= 2;
    logical_values()
        .find(|&first| near(first))
        .map(|first| Plan::new().push(Step::Logical(1, Size::X, first)).patch(first, value))
}

impl Asm {
    /// MOVZ, MOVN or MOVK of `part` shifted left by `shift`, a multiple of 16 below the width.
    pub fn wide(&mut self, op: Wide, size: Size, d: impl RegZr, part: u32, shift: u32) -> Result {
        check(part <= 0xffff && shift.is_multiple_of(16) && shift < size.bits(), Error::Immediate)?;
        self.wide_word(op, size, d.field(), part, shift / 16);
        Ok(())
    }

    fn wide_word(&mut self, op: Wide, size: Size, d: u32, part: u32, at: u32) {
        self.word(0x1280_0000 | size.sf() | op.code() << 29 | at << 21 | part << 5 | d);
    }

    /// Puts `value` in a register; a W value has 32 bits.
    ///
    /// The fewest instructions among: MOVZ or MOVN with MOVKs; one logical immediate, alone, with MOVKs or
    /// with a second one (ORR, AND or EOR); MOVZ or MOVN with an EOR; half of a value twice by ORR with a shift.
    pub fn mov_imm(&mut self, size: Size, d: Reg, value: u64) -> Result {
        let plan = match size {
            Size::W => {
                let low = u32::try_from(value).map_err(|_| Error::Immediate)?;
                let plan = moves(Size::W, u64::from(low));
                match bitmask(Size::W, value) {
                    Some(_) if plan.len > 1 => Plan::new().push(Step::Logical(1, Size::W, value)),
                    _ => plan,
                }
            }
            Size::X => {
                let plain = moves(Size::X, value);
                match plain.len {
                    1 => plain,
                    2 => one(value).unwrap_or(plain),
                    3 => one(value).or_else(|| two(value)).unwrap_or(plain),
                    _ => one(value).or_else(|| two(value)).or_else(|| three(value)).unwrap_or(plain),
                }
            }
        };
        let mut from_zero = true;
        for step in &plan.steps[..plan.len] {
            match *step {
                Step::Wide(op, size, part, at) => self.wide_word(op, size, RegZr::field(d), part, at),
                Step::Logical(opc, size, value) => {
                    let source = if from_zero { 31 } else { RegZr::field(d) };
                    let (big, immr, imms) = bitmask(size, value).ok_or(Error::Immediate)?;
                    let fields = opc << 29 | big << 22 | immr << 16 | imms << 10;
                    self.word(0x1200_0000 | size.sf() | fields | source << 5 | RegZr::field(d));
                }
                Step::Double => self.logic(Logic::Orr, Size::X, d, d, d, Shift::Lsl, 32)?,
            }
            from_zero = false;
        }
        Ok(())
    }
}
