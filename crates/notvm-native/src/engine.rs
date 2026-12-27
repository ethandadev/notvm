//! The engine: cold code runs through [`Blocks`], and what is entered often enough is translated and runs on
//! the Mac itself.
//!
//! Translated code does no more than the interpreter would and leaves where it cannot: before an instruction
//! it has no row for, or one it would have to fault in, with the state as it was there. [`Blocks`] then does
//! that instruction. Signals are looked at between blocks only: translated code raises none, as it reaches
//! no chip and no port.

use notvm_x86::engine::interruptible;
use notvm_x86::flags::RF;
use notvm_x86::rows::ROWS;
use notvm_x86::state::{CS, FS, GS};
use notvm_x86::{decode, Access, Blocks, Cpu, Engine, Exit, Insn, Mmu, Mode, Op, Physical, Ports, Signals};
use notvm_xlate::arm64::asm::branch_word;
use notvm_xlate::{translate_for, Block, Context, Jump, Options, Order, Through, JUMPS, LOOK};

use crate::area::Area;
use crate::cache::{Cache, Key, State};

/// What a run did, for measuring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Instructions done by translated code, and by the interpreter.
    pub translated: u64,
    pub interpreted: u64,
    /// Blocks translated, and dropped because their page was written.
    pub blocks: u64,
    pub dropped: u64,
    /// How often translated code was entered from Rust, and how often it called for a row.
    pub entered: u64,
    pub misses: u64,
    /// The misses that a row answered.
    pub filled: u64,
    /// The times code left at an access that no row could answer, and before an instruction that would have
    /// to fault: the interpreter went on from there.
    pub unanswered: u64,
    pub refused: u64,
    /// How often the interpreter was given a turn, and block starts whose first instruction is not
    /// translated.
    pub turns: u64,
    pub untranslated: u64,
    /// Blocks made to lead straight to another, and times all blocks went for want of room.
    pub links: u64,
    pub flushes: u64,
}

/// A translated block, for whoever wants to read what became of the guest's code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub rip: u64,
    pub instructions: u64,
    pub words: Vec<u32>,
}

/// How often a block start is entered before it is translated. Measured on loops of blocks of five
/// instructions that are written again after a number of rounds. Where the rounds are few, translating is
/// lost time: at 64 such code runs at no less than six tenths of the interpreter's speed, at 16 or fewer at
/// down to four tenths. Code that stays gains many times over whatever the number is.
const HOT: u32 = 64;
/// The room for translated code.
const AREA: usize = 32 << 20;
/// The longest block, as [`Blocks`] has it.
const LONGEST: usize = 64;

const CR0_EM: u64 = 1 << 2;
const CR0_TS: u64 = 1 << 3;
const CR4_OSFXSR: u64 = 1 << 9;

/// Exact, as every [`Engine`] is. It belongs to one memory.
#[derive(Debug)]
pub struct Native {
    cold: Blocks,
    counts: Counts,
    /// Made when the first block is translated.
    area: Option<Area>,
    cache: Cache,
    jumps: Box<[Jump; JUMPS]>,
    /// The SSE of the blocks that `jumps` leads to.
    sse: bool,
    /// The word of a link that code left through, and the RIP it stands for.
    pending: Option<(u64, u64)>,
    hot: u32,
    room: usize,
}

/// What translated code is given, and past it what [`miss`] needs.
#[repr(C)]
struct Frame<P> {
    context: Context,
    mem: *mut Mmu<P>,
    cpu: *const Cpu,
    cache: *const Cache,
    misses: u64,
    filled: u64,
}

/// [`Context::helper`]: fill the row for the access at `site`, or say that the code must leave.
extern "C" fn miss<P: Physical>(context: *mut Context, site: u64, linear: u64) -> u64 {
    // SAFETY: the context is the first field of a `Frame<P>`, which `Native::enter` made, and only
    // translated code that it entered calls this. The three pointers come from borrows it holds meanwhile
    // and does not use.
    let (frame, mem, cpu, cache) = unsafe {
        let frame = &mut *context.cast::<Frame<P>>();
        let (mem, cpu, cache) = (&mut *frame.mem, &*frame.cpu, &*frame.cache);
        (frame, mem, cpu, cache)
    };
    frame.misses += 1;
    let mut answered = || {
        let block = cache.at_address(site)?;
        let word = ((site - block.code) / 4) as u32;
        let site = &block.faults[block.faults.binary_search_by_key(&word, |s| s.word).ok()?];
        // A walk that puts another translation where the code's own page is cached would change what the
        // instructions after this one are fetched from.
        let slot = |at: u64| (at >> 12) as usize % ROWS;
        if slot(linear) == slot(block.key.rip) && mem.peek(cpu, linear, site.why).is_none() {
            return None;
        }
        mem.fill(cpu, linear, site.size, site.why).then_some(())
    };
    let answered = answered().is_some();
    frame.filled += u64::from(answered);
    u64::from(!answered)
}

/// What came of entering translated code.
struct Ran {
    /// Instructions done.
    done: u64,
    /// The next one is for the interpreter.
    interpret: bool,
}

impl Native {
    pub fn new() -> Native {
        Native {
            cold: Blocks::beside(),
            counts: Counts::default(),
            area: None,
            cache: Cache::default(),
            jumps: Box::new([Jump::default(); JUMPS]),
            sse: false,
            pending: None,
            hot: HOT,
            room: AREA,
        }
    }

    /// Translate a block the `entries`th time it is entered, in place of the measured number. For tests
    /// and measuring.
    pub fn hot_after(mut self, entries: u32) -> Native {
        self.hot = entries.max(1);
        self
    }

    /// Keep no more than `bytes` of translated code. For tests.
    pub fn room(mut self, bytes: usize) -> Native {
        self.room = bytes;
        self
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// The blocks that are kept, in the order they were made, with the links as they are now.
    pub fn code(&self) -> Vec<Made> {
        let Some(area) = &self.area else { return Vec::new() };
        let made = |b: &crate::cache::Block| Made {
            rip: b.key.rip,
            instructions: b.done(),
            words: (0..b.words).map(|n| area.word(b.code + 4 * u64::from(n))).collect(),
        };
        self.cache.blocks().iter().map(made).collect()
    }

    /// Drop what came from pages written since last asked, here and in the interpreter.
    fn hear<P: Physical>(&mut self, mem: &mut Mmu<P>) {
        while let Some(at) = mem.physical.written() {
            self.cold.forget(at);
            self.written(at);
        }
        while let Some(at) = self.cold.heard() {
            self.written(at);
        }
    }

    fn written(&mut self, at: u64) {
        let dropped = self.cache.drop_page(at, self.area.as_mut(), &mut self.jumps);
        if dropped != 0 {
            self.counts.dropped += dropped;
            self.pending = None;
        }
    }

    fn flush(&mut self) {
        self.cache.clear();
        if let Some(area) = &mut self.area {
            area.clear();
        }
        self.jumps.fill(Jump::default());
        self.pending = None;
        self.counts.flushes += 1;
    }

    /// The translated block for where RIP is, at physical address `key.at`, translating it if it is time.
    fn find<P: Physical>(&mut self, mem: &mut Mmu<P>, key: Key) -> Option<u32> {
        match self.cache.state(&key) {
            State::Ready(n) => Some(n),
            State::Never => None,
            State::Cold(entries) => {
                if self.cache.full() {
                    self.flush();
                }
                if entries + 1 < self.hot {
                    self.cache.count(key, entries + 1);
                    return None;
                }
                self.translate(mem, key)
            }
        }
    }

    fn translate<P: Physical>(&mut self, mem: &mut Mmu<P>, key: Key) -> Option<u32> {
        if self.area.is_none() {
            self.area = Some(Area::new(self.room)?);
        }
        if !mem.watch(key.at) {
            return None;
        }
        let bytes = mem.physical.ram(key.at)?;
        let mut insns: Vec<Insn> = Vec::new();
        let mut offset = key.at as usize & 0xfff;
        while offset < bytes.len() && insns.len() < LONGEST {
            let Ok(insn) = decode(&bytes[offset..], Mode::Long64) else { break };
            offset += usize::from(insn.len);
            insns.push(insn);
            if matches!(insn.op, Op::Jmp | Op::Call | Op::Ret) {
                break;
            }
        }
        // One processor needs no order between its accesses.
        let options = Options { through: Through::Rows, linked: true, sse: key.sse, ..Options::new(Order::Tso) };
        let code = translate_for(&Block { start: key.rip, mode: Mode::Long64, insns: &insns }, &options);
        if code.done == 0 {
            self.counts.untranslated += 1;
            self.cache.never(key);
            return None;
        }
        let mut start = 0;
        let starts = insns[..code.done]
            .iter()
            .map(|i| {
                start += u16::from(i.len);
                start - u16::from(i.len)
            })
            .collect();
        let at = match self.area.as_mut()?.push(&code.words) {
            Some(at) => at,
            None => {
                self.flush();
                // The page stays watched.
                self.area.as_mut()?.push(&code.words)?
            }
        };
        self.counts.blocks += 1;
        Some(self.cache.keep(crate::cache::Block::new(
            key,
            at,
            code.words.len() as u32,
            starts,
            code.faults,
            code.links,
        )))
    }

    /// Make what led here lead straight to the block, and what only knows where it goes when it runs find it.
    fn chain<P: Physical>(&mut self, cpu: &Cpu, mem: &mut Mmu<P>, n: u32) {
        let block = self.cache.block(n);
        let (key, code) = (block.key, block.code);
        if let Some((from, to)) = self.pending.take() {
            // Only inside a page, where fetching the source showed that the target can be fetched.
            let same = |source: &crate::cache::Block| {
                source.key.rip >> 12 == key.rip >> 12
                    && source.key.at >> 12 == key.at >> 12
                    && source.key.sse == key.sse
            };
            if let Some(source) = self.cache.at_address(from).filter(|source| to == key.rip && same(source)) {
                // Any way round has a link that does not lead forward, so looking at the signals there is enough.
                let look = if key.rip > source.key.rip { 4 * LOOK as i64 } else { 0 };
                let word = branch_word(false, code as i64 + look - from as i64);
                if let (Some(area), Ok(word)) = (self.area.as_mut(), word) {
                    self.cache.link(area, from, n, word);
                    self.counts.links += 1;
                }
            }
        }
        if mem.fill(cpu, key.rip, 1, Access::Fetch) {
            if let Some(host) = mem.physical.host(key.at, false) {
                let offset = (host as u64).wrapping_sub(key.rip & !0xfff);
                self.jumps[key.rip as usize % JUMPS] = Jump { rip: key.rip, offset, code, unused: 0 };
            }
        }
    }

    /// Run translated code from where RIP is, if there is some; `left` instructions may run.
    fn enter<P: Physical>(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, signals: &Signals, left: u64) -> Option<Ran> {
        // Only 64-bit code is translated. What STI and MOV SS hold off ends with one instruction.
        if cpu.sys.inhibit || cpu.mode() != Mode::Long64 {
            return None;
        }
        notvm_x86::mmu::check_segment(cpu, Mode::Long64, CS as u8, cpu.rip, 1).ok()?;
        let at = mem.fetch_address(cpu, cpu.rip)?;
        // Walking the tables marks them, and they may be where code is.
        self.hear(mem);
        let sse = cpu.cr0 & (CR0_EM | CR0_TS) == 0 && cpu.cr4 & CR4_OSFXSR != 0;
        if sse != self.sse {
            self.sse = sse;
            self.jumps.fill(Jump::default());
        }
        let n = self.find(mem, Key { at, rip: cpu.rip, sse })?;
        if self.cache.block(n).done() > left {
            return None;
        }
        self.chain(cpu, mem, n);
        let area = self.area.as_ref()?;
        let block = self.cache.block(n);
        let code = block.code;
        // As many as the code can count.
        let given = left.min((1 << 47) - 1) as i64;
        let rows = mem.rows(cpu);
        let mut mask = Signals::LOOK;
        if interruptible(cpu) {
            mask |= Signals::INTERRUPT;
        }
        let mut frame = Frame::<P> {
            context: Context {
                gpr: cpu.gpr,
                rip: cpu.rip,
                flags: cpu.flags,
                fs_base: cpu.seg[FS].base,
                gs_base: cpu.seg[GS].base,
                left: given,
                rows: rows as u64,
                jumps: self.jumps.as_ptr() as u64,
                signals: signals.bits_address() as u64,
                mask: mask.into(),
                miss: area.miss,
                leave: area.leave,
                settle: area.settle,
                helper: miss::<P> as *const () as u64,
                xmm: cpu.xmm,
                ..Context::default()
            },
            mem,
            cpu,
            cache: &self.cache,
            misses: 0,
            filled: 0,
        };
        // SAFETY: the block lies in this area, which was not cleared since. Its rows answer only for this
        // memory's plain RAM, and the jumps and links only lead to blocks that are kept.
        unsafe { area.enter((&raw mut frame).cast(), code) };
        self.counts.entered += 1;
        self.counts.misses += frame.misses;
        self.counts.filled += frame.filled;

        let c = frame.context;
        // Each block takes its instructions off as it starts.
        let taken = (given - c.left) as u64;
        let (mut rip, mut flags, mut undone, mut interpret) = (c.rip, c.rflags(), 0, false);
        if c.site != 0 {
            let block = self.cache.at_address(c.site).expect("a miss is in a block");
            let word = ((c.site - block.code) / 4) as u32;
            let site = block.faults[block.faults.binary_search_by_key(&word, |s| s.word).expect("a site")];
            (rip, flags) = (site.rip, site.flags.rebuild(&c.left_with()));
            (undone, interpret) = (block.done() - u64::from(site.insn), true);
            self.counts.unanswered += 1;
        } else if c.refused != 0 {
            let n = c.refused as usize - 1;
            // The block is one of those on the page where it stopped.
            let at = mem.peek(cpu, c.rip, Access::Fetch).expect("the page it ran from");
            undone = self.cache.rest(at, c.rip, n, sse).expect("a block that does this instruction");
            interpret = true;
            self.counts.refused += 1;
        } else if c.link != 0 {
            let source = self.cache.at_address(c.link);
            let link = source.and_then(|b| b.links.iter().find(|l| b.code + 4 * u64::from(l.word) == c.link));
            self.pending = link.map(|l| (c.link, l.to));
        }

        let executed = taken - undone;
        cpu.gpr = c.gpr;
        cpu.xmm = c.xmm;
        cpu.rip = rip;
        if executed != 0 {
            // RF lasts one instruction.
            cpu.flags = flags & !RF;
            cpu.sys.tsc = cpu.sys.tsc.wrapping_add(executed);
            signals.set_time(signals.time() + executed);
            self.counts.translated += executed;
        }
        Some(Ran { done: executed, interpret })
    }
}

impl Default for Native {
    fn default() -> Native {
        Native::new()
    }
}

impl<P: Physical> Engine<P> for Native {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit {
        // Between two runs the machine writes to memory too.
        self.hear(mem);
        self.pending = None;
        let mut left = budget;
        let mut interpret = false;
        while left != 0 {
            if signals.wanted(cpu) {
                return Exit::Signal;
            }
            if !interpret {
                if let Some(ran) = self.enter(cpu, mem, signals, left) {
                    left -= ran.done;
                    // Code that did nothing would do nothing again.
                    interpret = ran.interpret || ran.done == 0;
                    continue;
                }
            }
            interpret = false;
            self.pending = None;
            let before = left;
            let exit = self.cold.turn(cpu, mem, ports, signals, &mut left);
            self.counts.interpreted += before - left;
            self.counts.turns += 1;
            self.hear(mem);
            if let Some(exit) = exit {
                return exit;
            }
        }
        Exit::Budget
    }
}
