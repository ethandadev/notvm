//! Random and damaged input for what a hostile guest reaches of 3D: the commands of the adapter, with a stand-in for
//! virglrenderer and the GPU; the OpenGL command streams the suspend journal reads; and the saved state they end up
//! in. For a longer run: `NOTVM_FUZZ_SECONDS=600 cargo test --release -p notvm-devices fuzzing`.
use super::accel::held_bytes;
use super::journal::{Context, MOST_WORDS};
use super::renderer::Renderer;
use super::*;
use crate::fuzz::Rng;
use crate::virgl::{BlobArgs, ResourceArgs, Transfer};
use std::collections::HashSet;

const BASE: u64 = 0x4000_0000;

/// A renderer that draws nothing, and says yes or no as it pleases: the adapter must cope with either.
pub(super) struct StandIn {
    rng: Rng,
    /// It always says yes, for tests of the adapter alone.
    willing: bool,
    attached: HashSet<u32>,
    vulkan: HashSet<u32>,
    issued: u64,
    passed: u64,
    fences: Vec<(u32, u32, u64)>,
    /// Submitted streams' words, so that what is replayed can be looked at.
    submitted: usize,
    /// Contents were written that the GPU may not have, and a context was made meanwhile, which may not see them.
    unfinished: bool,
    pub(super) unseen: bool,
}

impl StandIn {
    fn new(seed: u64) -> StandIn {
        let rng = Rng::new(seed ^ 0x5eed);
        let (attached, vulkan, fences) = (HashSet::new(), HashSet::new(), Vec::new());
        StandIn {
            rng,
            willing: false,
            attached,
            vulkan,
            issued: 0,
            passed: 0,
            fences,
            submitted: 0,
            unfinished: false,
            unseen: false,
        }
    }

    pub(super) fn willing() -> StandIn {
        StandIn { willing: true, ..StandIn::new(0) }
    }

    fn mostly(&mut self) -> bool {
        self.willing || self.rng.below(8) != 0
    }
}

impl Renderer for StandIn {
    fn has_vulkan(&self) -> bool {
        true
    }

    fn is_vulkan(&self, context: u32) -> bool {
        self.vulkan.contains(&context)
    }

    fn vulkan_in_use(&self) -> bool {
        !self.vulkan.is_empty()
    }

    fn caps(&mut self, set: u32) -> (u32, Vec<u8>) {
        (set, self.rng.blob(1500))
    }

    fn context_create(&mut self, _: u32, _: &[u8]) -> bool {
        self.unseen |= self.unfinished;
        self.mostly()
    }

    fn vulkan_context_create(&mut self, id: u32, _: &[u8]) -> bool {
        let made = self.mostly() && self.vulkan.len() < 128;
        if made {
            self.vulkan.insert(id);
        }
        made
    }

    fn context_destroy(&mut self, id: u32) {
        self.vulkan.remove(&id);
    }

    fn context_attach(&mut self, _: u32, _: u32) {}

    fn context_detach(&mut self, _: u32, _: u32) {}

    fn context_fence(&mut self, context: u32, timeline: u32, fence: u64) -> bool {
        let taken = self.mostly();
        if taken {
            self.fences.push((context, timeline, fence));
        }
        taken
    }

    fn finished_fences(&mut self) -> Vec<(u32, u32, u64)> {
        if self.rng.below(4) == 0 {
            std::mem::take(&mut self.fences)
        } else {
            Vec::new()
        }
    }

    fn submit(&mut self, _: u32, commands: &mut [u32]) -> bool {
        self.submitted += commands.len();
        self.issued += 1;
        self.mostly()
    }

    fn resource_create(&mut self, _: ResourceArgs) -> bool {
        self.mostly()
    }

    fn resource_unref(&mut self, id: u32) {
        self.attached.remove(&id);
    }

    fn is_attached(&self, id: u32) -> bool {
        self.attached.contains(&id)
    }

    fn detach(&mut self, id: u32) {
        self.attached.remove(&id);
    }

    fn upload(&mut self, _: Transfer) -> bool {
        self.mostly()
    }

    fn download(&mut self, _: Transfer, into: Option<&mut [u32]>) -> bool {
        if let Some(pixel) = into.and_then(|pixels| pixels.first_mut()) {
            *pixel = self.rng.next() as u32;
        }
        self.mostly()
    }

    fn read_layer(&mut self, _: u32, _: u32, _: u32, _: (u32, u32, u32)) -> Option<Vec<u8>> {
        (self.rng.below(4) == 0).then(|| self.rng.blob(64))
    }

    fn write_layer(&mut self, _: u32, _: u32, _: u32, _: (u32, u32, u32), _: &[u8]) -> bool {
        self.unfinished = true;
        self.mostly()
    }

    fn set_pages(&mut self, _: u32, _: &Arc<crate::shared_memory::SharedMemory>) {}

    /// A file of the kinds the renderer makes for a blob, or of no kind.
    fn blob_file(&mut self, _: u32) -> Option<std::fs::File> {
        use std::os::unix::fs::FileExt;
        if self.rng.below(32) != 0 {
            return None;
        }
        let path = std::env::temp_dir().join(format!("notvm-fuzz-gpu-{}-{}", std::process::id(), self.rng.next()));
        let file = std::fs::File::options().read(true).write(true).create_new(true).open(&path).ok()?;
        std::fs::remove_file(&path).ok()?;
        file.set_len(self.rng.below(4) * 8192).ok()?;
        if self.rng.below(2) == 0 {
            let token = self.rng.value().to_le_bytes();
            file.write_all_at(&[&b"NVMACH01"[..], &token].concat(), 0).ok()?;
        }
        Some(file)
    }

    fn present(&mut self, _: u32, _: u32, _: u32, _: &Surface) -> bool {
        self.issued += 1;
        self.mostly()
    }

    fn mark(&self) -> u64 {
        self.issued
    }

    fn reached(&mut self, mark: u64) -> bool {
        if self.rng.below(3) != 0 {
            self.passed = self.passed.max(mark);
        }
        self.passed >= mark
    }

    fn finish(&mut self) {
        self.unfinished = false;
        self.passed = self.issued;
    }

    unsafe fn attach(&mut self, id: u32, _: Vec<libc::iovec>) -> bool {
        let taken = self.mostly();
        if taken {
            self.attached.insert(id);
        }
        taken
    }

    unsafe fn blob_create(&mut self, _: BlobArgs, _: Vec<libc::iovec>) -> bool {
        self.mostly()
    }
}

/// An OpenGL command of the virgl protocol: the number of words and the kind of object are in the first.
fn command(cmd: u32, kind: u32, args: &[u32]) -> Vec<u32> {
    let mut command = vec![cmd | kind << 8 | (args.len() as u32) << 16];
    command.extend_from_slice(args);
    command
}

/// A stream shaped like what Mesa's virgl driver sends, with few enough names that they meet: objects of each kind,
/// bound and set and destroyed, over resources 1 to 7, in sub-contexts 0 to 3.
fn stream(rng: &mut Rng) -> Vec<u32> {
    let mut out = Vec::new();
    for _ in 0..1 + rng.below(40) {
        let (handle, other) = (1 + rng.below(12) as u32, 1 + rng.below(12) as u32);
        let (resource, slot) = (rng.below(8) as u32, rng.below(4) as u32);
        let stage = rng.below(6) as u32;
        out.extend(match rng.below(24) {
            // Blend, rasterizer and depth states, vertex elements and sampler states.
            0 => command(1, [1, 2, 3, 5, 7][rng.below(5) as usize], &[handle, 0x10, 0, 0]),
            // A shader, then the rest of a long one.
            1 => command(1, 4, &[handle, stage, 400, 100, 0, 0x5458_4554]),
            2 => command(1, 4, &[handle, stage, 1 << 31 | 16, 100, 0, 0x5458_4554]),
            // Sampler view, surface, stream output target, multisampled surface and query.
            3 => command(1, [6, 8, 10, 11][rng.below(4) as usize], &[handle, resource, 1, 0, 0]),
            4 => command(1, 9, &[handle, 0, 0, resource]),
            5 => command(2, 1 + rng.below(8) as u32, &[handle]),
            6 => command(3, rng.below(12) as u32, &[handle]),
            7 => command(4, 0, &[slot, 0, 0, 0, 0, 0, 0]),
            8 => command(5, 0, &[2, handle, other, 0]),
            9 => command(6, 0, &[16, 0, resource, 16, 64, resource + 1]),
            10 => command(10, 0, &[stage, slot, handle, other]),
            11 => command(11, 0, &[resource, 2, 0]),
            12 => command(12, 0, &[stage, 0, 1, 2, 3, 4]),
            13 => command(18, 0, &[stage, slot, handle, other]),
            14 => command(19 + rng.below(2) as u32, 0, &[handle]),
            15 => command(25 + rng.below(2) as u32, 0, &[0, handle, other]),
            16 => command(27, 0, &[stage, slot, 0, 64, resource]),
            17 => command(28 + rng.below(3) as u32, 0, &[rng.below(4) as u32]),
            18 => command(31, 0, &[handle, stage]),
            19 => command(34, 0, &[stage, slot, 0, 64, resource, 0, 64, resource + 1]),
            20 => command(35, 0, &[stage, slot, 1, 0, 0, 0, resource]),
            21 => command(40, 0, &[slot, 0, 64, resource]),
            // Drawing and clearing, which leave nothing behind.
            22 => command(7 + rng.below(2) as u32, 0, &[0, 3, 4, 1]),
            _ => command(rng.below(64) as u32, rng.below(16) as u32, &[handle, other, resource]),
        });
    }
    out
}

/// Change a few words, mostly to numbers that break things, and now and then cut the stream short.
fn damage(rng: &mut Rng, words: &mut Vec<u32>) {
    if words.is_empty() || rng.below(3) == 0 {
        return;
    }
    for _ in 0..1 + rng.below(5) {
        let at = rng.below(words.len() as u64) as usize;
        words[at] = match rng.below(4) {
            0 => rng.value() as u32,
            1 => words[at] ^ 1 << rng.below(32),
            2 => words[at] & 0xffff | (rng.below(12) as u32) << 16,
            _ => rng.below(16) as u32,
        };
    }
    if rng.below(8) == 0 {
        words.truncate(rng.below(words.len() as u64) as usize);
    }
}

fn saved(context: &Context) -> Vec<u8> {
    let mut w = Writer::default();
    context.save(&mut w);
    w.0
}

/// What the journal is given: streams into several contexts that share the room there is, resources freed under
/// them, and a suspend and resume now and then.
fn journal_seed(seed: u64) {
    let mut rng = Rng::new(seed);
    let mut contexts: Vec<Context> = (0..3).map(|_| Context::new(b"fuzz")).collect();
    // Little room on some seeds, so that running out of it is tried too.
    let most = if rng.below(4) == 0 { rng.below(4000) as usize } else { MOST_WORDS };
    for _ in 0..80 {
        let which = rng.below(3) as usize;
        let others: usize = contexts.iter().enumerate().filter(|c| c.0 != which).map(|c| c.1.held()).sum();
        let room = most.saturating_sub(others);
        match rng.below(12) {
            0 => contexts.iter_mut().for_each(|c| c.forget(rng.below(8) as u32)),
            1 => contexts[which].attach(rng.value() as u32 % 64, room),
            2 => contexts[which] = Context::new(b"fuzz"),
            3 => {
                let bytes = saved(&contexts[which]);
                let back = Context::restore(&mut Reader::new(&bytes)).expect("what was saved is read");
                if !contexts[which].lost {
                    assert_eq!(back.held(), contexts[which].held(), "seed {seed}: the count of words kept is off");
                    assert_eq!(saved(&back), bytes, "seed {seed}");
                }
                for mut replayed in back.replay(|resource| resource % 3 != 0) {
                    assert_eq!(replayed.len(), 1 + (replayed[0] >> 16) as usize, "seed {seed}");
                    replayed.clear();
                }
            }
            _ => {
                let mut words = stream(&mut rng);
                damage(&mut rng, &mut words);
                contexts[which].record(&words, room);
                assert!(contexts[which].held() <= room, "seed {seed}: more is kept than there is room for");
            }
        }
    }
}

struct Rig {
    gpu: VirtioGpu,
    gl: StandIn,
}

fn rig(seed: u64) -> Rig {
    let ram = Arc::new(GuestRam::new(BASE, 1 << 18));
    let screen = Arc::new(Framebuffer::new(64, 32));
    // Every other seed has two monitors.
    if !seed.is_multiple_of(2) {
        screen.add_monitor();
    }
    let gpu = VirtioGpu::with_irq(ram, screen, Box::new(|_| {}), false);
    {
        let mut engine = gpu.engine.lock().unwrap();
        // Now and then only: each leaves a little behind in the kernel.
        engine.port = seed.is_multiple_of(64).then(MemoryPort::new).flatten();
        // No window, so that no memory is ever mapped into a machine there is not.
        engine.window.store(0, Ordering::Release);
        engine.failures = u32::MAX;
        engine.gpu_room.told = true;
    }
    Rig { gpu, gl: StandIn::new(seed) }
}

/// One control command, mostly well formed, with numbers small enough to meet and now and then wild.
fn request(rng: &mut Rng) -> Vec<u8> {
    const KINDS: [u32; 24] = [
        0x100, 0x101, 0x102, 0x103, 0x104, 0x105, 0x106, 0x107, 0x108, 0x109, 0x10c, 0x10d, 0x200, 0x201, 0x202, 0x203,
        0x204, 0x205, 0x206, 0x207, 0x208, 0x209, 0x300, 0x301,
    ];
    let kind = KINDS[rng.below(KINDS.len() as u64) as usize];
    let mut req = vec![0u8; 24];
    req[..4].copy_from_slice(&kind.to_le_bytes());
    req[4..8].copy_from_slice(&(rng.below(4) as u32).to_le_bytes());
    req[8..16].copy_from_slice(&rng.below(16).to_le_bytes());
    req[16..20].copy_from_slice(&(rng.below(5) as u32).to_le_bytes());
    req[20] = rng.below(3) as u8;
    let id = rng.below(8) as u32;
    let address = BASE + rng.below(1 << 14);
    let (low, high) = (address as u32, (address >> 32) as u32);
    let side = [1, 2, 16, 64][rng.below(4) as usize];
    // A monitor's number, now and then of one there is not.
    let monitor = rng.below(3) as u32;
    let mut words: Vec<u32> = match kind {
        0x101 => vec![id, 2, side, side],
        0x102 | 0x107 | 0x202 | 0x203 | 0x209 => vec![id, 0],
        0x103 => vec![0, 0, side, side, monitor, id],
        0x104 => vec![0, 0, side, side, id, 0],
        0x105 => vec![0, 0, side, side, 0, 0, id, 0],
        0x106 => vec![id, 2, low, high, 4096, 0, low, high, 64, 0],
        0x108 | 0x109 => vec![rng.below(5) as u32, 0],
        0x10c => {
            let memory = 1 + rng.below(2) as u32;
            let count = if memory == 1 { 1 } else { 0 };
            let mut words = vec![id, memory, rng.below(2) as u32, count, 7, 0, 8192, 0];
            words.extend([low, high, 4096, 0].iter().take(4 * count as usize));
            words
        }
        0x10d => vec![0, 0, side, side, monitor, id, side, side, 2, 0, side * 4, 0, 0, 0, 0, 0, 0, 0],
        0x200 => vec![4, [0, 2, 4][rng.below(3) as usize], 0x7a7a_7566, 0],
        0x201 => vec![],
        0x204 => vec![id, rng.below(9) as u32, 1, 2, side, side, 1, 1, rng.below(3) as u32, 0, 0, 0],
        0x205 | 0x206 => vec![0, 0, 0, side, side, 1, 0, 0, id, 0, 0, 0],
        0x207 => {
            let mut body = stream(rng);
            damage(rng, &mut body);
            let mut words = vec![body.len() as u32 * 4, 0];
            words.extend(body);
            words
        }
        0x208 => vec![id, 0, 4096 * rng.below(4) as u32, 0],
        0x300 | 0x301 => vec![monitor, 1, 2, 0, id, 0, 0, 0],
        _ => vec![],
    };
    if kind != 0x207 {
        damage(rng, &mut words);
    }
    words.iter().for_each(|w| req.extend_from_slice(&w.to_le_bytes()));
    if rng.below(16) == 0 {
        req.truncate(rng.below(req.len() as u64 + 1) as usize);
    }
    req
}

/// Run commands through the adapter.
fn drive(rig: &mut Rig, rng: &mut Rng, commands: u64) {
    let mut engine = rig.gpu.engine.lock().unwrap();
    for _ in 0..commands {
        let req = request(rng);
        let reply = engine.execute_3d(&mut rig.gl, &req);
        assert!(reply.len() >= 24);
        engine.hold = None;
        engine.hold_context = None;
        engine.settle(&mut rig.gl);
    }
    let kept: usize = engine.contexts.values().map(|c| c.held()).sum();
    assert!(kept <= MOST_WORDS);
    assert!(held_bytes(&engine.hosted) <= engine.gpu_room.most());
}

fn adapter_seed(seed: u64) {
    let mut rng = Rng::new(seed);
    let mut rig = rig(seed);
    drive(&mut rig, &mut rng, 300);
}

/// A machine suspended after such commands resumes, and a saved state that is damaged is refused and does no harm.
fn state_seed(seed: u64) {
    let mut rng = Rng::new(seed);
    let mut before = rig(seed);
    drive(&mut before, &mut rng, 80);
    let mut w = Writer::default();
    {
        let mut engine = before.gpu.engine.lock().unwrap();
        engine.blobs.clear();
        before.gl.vulkan.clear();
        engine.save_3d(&mut before.gl, &mut w).expect("nothing keeps this from being saved");
    }
    for attempt in 0..6 {
        let mut bytes = w.0.clone();
        if attempt > 0 {
            rng.damage(&mut bytes);
        }
        let mut after = rig(seed + attempt);
        let mut engine = after.gpu.engine.lock().unwrap();
        // The stand-in refuses now and then, which ends a resume as it would with the renderer.
        let _ = engine.restore_3d(&mut after.gl, &mut Reader::new(&bytes));
        assert!(!after.gl.unseen, "seed {seed}: a context was made before its pictures were");
    }
}

#[test]
fn survives_any_command_stream() {
    for seed in crate::fuzz::seeds("virgl command streams", 400) {
        journal_seed(seed);
    }
}

#[test]
fn survives_any_command_with_3d() {
    for seed in crate::fuzz::seeds("virtio-gpu 3D commands", 100) {
        adapter_seed(seed);
    }
}

#[test]
fn survives_any_saved_3d_state() {
    for seed in crate::fuzz::seeds("virtio-gpu 3D saved state", 100) {
        state_seed(seed);
    }
}
