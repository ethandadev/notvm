//! The `MAP_JIT` area that holds the glue and, after it, the translated blocks one after another. A block
//! is never taken out: when there is no room, all of them go.

use core::ffi::c_void;
use core::fmt;

use notvm_xlate::{glue, Context};

extern "C" {
    fn sys_icache_invalidate(start: *mut c_void, len: usize);
}

/// The words are kept and reached by their address, as translated code and a link know them.
pub struct Area {
    start: *mut u32,
    words: usize,
    /// Where the next block goes.
    used: usize,
    /// Where the blocks begin, past the glue.
    blocks: usize,
    enter: usize,
    pub leave: u64,
    /// Zero while the glue offers no call for a miss.
    pub miss: u64,
    pub settle: u64,
}

// SAFETY: the area belongs to this value alone. A thread may write it only between the two calls that
// `write` makes itself, so it does not matter which thread has it.
unsafe impl Send for Area {}

impl fmt::Debug for Area {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} of {} words", self.used, self.words)
    }
}

impl Area {
    /// The glue and room for `bytes` of code; `None` if macOS does not give it.
    pub fn new(bytes: usize) -> Option<Area> {
        let glue = glue();
        let words = bytes / 4 + glue.words.len();
        let protection = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT;
        // SAFETY: a new anonymous mapping, wherever there is room.
        let at = unsafe { libc::mmap(core::ptr::null_mut(), 4 * words, protection, flags, -1, 0) };
        if at == libc::MAP_FAILED {
            return None;
        }
        let start = at.cast::<u32>();
        let address = |offset: usize| start as u64 + offset as u64;
        let mut area = Area {
            start,
            words,
            used: 0,
            blocks: 0,
            enter: glue.enter,
            leave: address(glue.leave),
            miss: glue.miss.map_or(0, address),
            settle: address(glue.settle),
        };
        area.push(&glue.words)?;
        area.blocks = area.used;
        Some(area)
    }

    fn write(&mut self, at: usize, words: &[u32]) {
        assert!(at + words.len() <= self.words);
        // SAFETY: inside the area, by the assertion. It is writable to this thread only between the two
        // calls, and none of its code runs meanwhile: that would be on this thread.
        unsafe {
            let to = self.start.add(at);
            libc::pthread_jit_write_protect_np(0);
            core::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
            libc::pthread_jit_write_protect_np(1);
            sys_icache_invalidate(to.cast(), 4 * words.len());
        }
    }

    /// Put a block's words after the others and say where they are; `None` if there is no room.
    pub fn push(&mut self, words: &[u32]) -> Option<u64> {
        if words.len() > self.words - self.used {
            return None;
        }
        let at = self.used;
        self.write(at, words);
        // Blocks start on 16 bytes, as the processor likes to fetch them.
        self.used = (at + words.len()).next_multiple_of(4).min(self.words);
        Some(self.start as u64 + 4 * at as u64)
    }

    /// The word at `address`, which a block holds.
    pub fn word(&self, address: u64) -> u32 {
        let at = self.index(address);
        // SAFETY: inside the area, which is always readable.
        unsafe { self.start.add(at).read() }
    }

    /// Change the word at `address`, which a block holds.
    pub fn patch(&mut self, address: u64, word: u32) {
        let at = self.index(address);
        self.write(at, &[word]);
    }

    fn index(&self, address: u64) -> usize {
        let at = (address - self.start as u64) as usize / 4;
        assert!(address.is_multiple_of(4) && at >= self.blocks && at < self.used);
        at
    }

    /// Throw all blocks away.
    pub fn clear(&mut self) {
        self.used = self.blocks;
    }

    /// Run the block at `code` with `context`.
    ///
    /// # Safety
    ///
    /// `code` is where [`Area::push`] put a block of the translator's since the last [`Area::clear`], and
    /// `context` holds what that block may follow: rows that answer only for memory it may reach, and if
    /// it is linked, jumps and links that lead to blocks of this area.
    pub unsafe fn enter(&self, context: *mut Context, code: u64) {
        // SAFETY: the glue lies at `enter` and has this signature; the rest is the caller's.
        unsafe {
            let enter: extern "C" fn(*mut Context, u64) = core::mem::transmute(self.start.cast::<u8>().add(self.enter));
            enter(context, code);
        }
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        // SAFETY: what `new` mapped, and nothing keeps an address in it once this value goes.
        unsafe { libc::munmap(self.start.cast(), 4 * self.words) };
    }
}

#[cfg(test)]
mod tests {
    use notvm_xlate::arm64::asm::branch_word;

    use super::*;

    const RET: u32 = 0xd65f_03c0;
    const NOP: u32 = 0xd503_201f;

    #[test]
    fn a_patched_word_runs_and_a_full_area_takes_no_more() {
        let mut area = Area::new(4096).unwrap();
        // mov x0, 7; ret, and a word that may be made to jump there.
        let target = area.push(&[0xd280_00e0, RET]).unwrap();
        let from = area.push(&[NOP, RET]).unwrap();
        let mut context = Context::default();
        let run = |area: &Area, context: &mut Context| {
            // SAFETY: the words above touch no memory.
            unsafe { area.enter(context, from) };
            context.gpr[0]
        };
        assert_eq!(run(&area, &mut context), 0);
        assert_eq!(area.word(from), NOP);
        area.patch(from, branch_word(false, target as i64 - from as i64).unwrap());
        assert_eq!(run(&area, &mut context), 7);
        area.patch(from, NOP);
        context.gpr[0] = 1;
        assert_eq!(run(&area, &mut context), 1);

        assert_eq!(area.push(&[NOP; 1024]), None);
        area.clear();
        assert_eq!(area.push(&[RET]), Some(target));
    }
}
