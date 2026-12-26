//! PCMPESTRI and its three sisters: comparing the elements of two strings.

use super::{build, element, signed, Step};
use crate::decode::sse::V;
use crate::flags::{self, CF, OF, SF, STATUS, ZF};
use crate::interp::Stop;
use crate::state::{RAX, RCX, RDX};

/// A register read as up to 16 bytes or 8 words, of which the first `length` count.
struct Text {
    elements: [i64; 16],
    length: u32,
}

impl Step<'_> {
    pub(super) fn compare_strings(&mut self, op: V) -> Result<(), Stop> {
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let imm = self.immediate();
        let bits = if imm & 1 != 0 { 16 } else { 8 };
        let count = 128 / bits;
        let explicit = matches!(op, V::Pcmpestrm | V::Pcmpestri);
        let text = |v: u128, register: usize, step: &Step| {
            let elements = core::array::from_fn(|i| match i as u32 {
                i if i >= count => 0,
                i if imm & 2 != 0 => signed(v, i, bits),
                i => element(v, i, bits) as i64,
            });
            let length = if explicit {
                // The absolute value of EAX or EDX, or of the whole register with REX.W.
                let size = if step.insn.opsize == 8 { 8 } else { 4 };
                let given = flags::extend(step.reg(register, size), size);
                given.unsigned_abs().min(count.into()) as u32
            } else {
                (0..count).find(|&i| element(v, i, bits) == 0).unwrap_or(count)
            };
            Text { elements, length }
        };
        let (first, second) = (text(a, RAX, self), text(b, RDX, self));
        let found = aggregate(&first, &second, count, imm >> 2 & 3);
        let all = (1u32 << count) - 1;
        let found = match imm >> 4 & 3 {
            1 => found ^ all,
            // Only where the second string has an element.
            3 => found ^ ((1u32 << second.length) - 1),
            _ => found,
        };

        if matches!(op, V::Pcmpestri | V::Pcmpistri) {
            let index = match found {
                0 => count,
                _ if imm & 0x40 != 0 => 31 - found.leading_zeros(),
                _ => found.trailing_zeros(),
            };
            self.set_reg(RCX, 4, index.into());
        } else {
            self.cpu.xmm[0] = if imm & 0x40 != 0 {
                build(count, bits, |i| if found >> i & 1 != 0 { u64::MAX } else { 0 })
            } else {
                found.into()
            };
        }
        let set = if found != 0 { CF } else { 0 }
            | if second.length < count { ZF } else { 0 }
            | if first.length < count { SF } else { 0 }
            | if found & 1 != 0 { OF } else { 0 };
        flags::put(&mut self.cpu.flags, STATUS, set);
        Ok(())
    }
}

/// One bit for each element of the second string, by the immediate's way of comparing.
fn aggregate(first: &Text, second: &Text, count: u32, how: u8) -> u32 {
    let has = |t: &Text, i: u32| i < t.length;
    let at = |t: &Text, i: u32| t.elements[i as usize];
    let holds = |j: u32| match how {
        // Equal to any element of the first.
        0 => has(second, j) && (0..first.length).any(|i| at(first, i) == at(second, j)),
        // Within any of the first's ranges, each a pair of bounds.
        1 => {
            has(second, j)
                && (0..count / 2).any(|p| {
                    let (low, high) = (2 * p, 2 * p + 1);
                    has(first, high) && at(first, low) <= at(second, j) && at(second, j) <= at(first, high)
                })
        }
        // Equal in the same place; two that have ended are equal too.
        2 => match (has(first, j), has(second, j)) {
            (true, true) => at(first, j) == at(second, j),
            (a, b) => a == b,
        },
        // The first starts here, or as much of it as fits.
        _ => (0..count - j).all(|i| !has(first, i) || has(second, j + i) && at(first, i) == at(second, j + i)),
    };
    (0..count).filter(|&j| holds(j)).fold(0, |bits, j| bits | 1 << j)
}
