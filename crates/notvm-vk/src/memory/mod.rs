//! The memory of a device: shared heaps of 64 MB cut into slices of whole pages, first fit, and a
//! heap of its own for anything longer. Making a heap and making it resident are what is slow, so
//! both happen rarely: one empty heap is kept, and residency is committed at most once a submit.

mod pages;
mod upload;

use std::sync::{Arc, Mutex};

use notvm_mtl::{Gpu, PAGE};

use self::pages::Arena;
use crate::{lock, Error, Result};

pub use upload::{Uploads, Writer, MAX_PUSH};

/// The length of a shared heap.
const HEAP: u64 = 64 << 20;

/// A range of a heap that belongs to its holder alone. Dropping it gives it back, so whoever drops
/// one makes sure that the GPU is done with it: [`crate::queue::Queue::retire`].
pub struct Slice<G: Gpu> {
    shared: Arc<Shared<G>>,
    heap: Arc<G::Heap>,
    /// The shared heap it is part of; `None` when the heap is its own.
    block: Option<usize>,
    offset: u64,
    size: u64,
}

impl<G: Gpu> Slice<G> {
    /// The heap it is in, for [`notvm_mtl::Frame`]'s copies and for textures.
    pub fn heap(&self) -> &G::Heap {
        &self.heap
    }

    /// Where it starts in the heap: a multiple of [`PAGE`].
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// At least what was asked for, and a multiple of [`PAGE`].
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The GPU's address of its first byte.
    pub fn address(&self) -> u64 {
        self.shared.gpu.heap_address(&self.heap) + self.offset
    }

    /// The processor's address of its first byte, for `vkMapMemory`.
    pub fn host_address(&self) -> usize {
        self.shared.gpu.heap_host_address(&self.heap) + self.offset as usize
    }

    /// Writes inside the slice, or refuses.
    pub fn write(&self, offset: u64, bytes: &[u8]) -> Result<()> {
        crate::Range::new(offset, bytes.len() as u64).check(self.size)?;
        Ok(self.shared.gpu.write(&self.heap, self.offset + offset, bytes)?)
    }

    /// [`write`](Self::write) without bytes made first: `fill` writes all `len` of them. Only for
    /// bytes that neither a guest, nor the GPU, nor another thread reaches meanwhile.
    pub(crate) fn write_with(&self, offset: u64, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        crate::Range::new(offset, len as u64).check(self.size)?;
        Ok(self.shared.gpu.write_with(&self.heap, self.offset + offset, len, fill)?)
    }

    pub fn read(&self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        crate::Range::new(offset, bytes.len() as u64).check(self.size)?;
        Ok(self.shared.gpu.read(&self.heap, self.offset + offset, bytes)?)
    }

    /// Clears the first `size` bytes, which an earlier slice may have written.
    fn zero(&self, size: u64) -> Result<()> {
        static ZEROS: [u8; 64 << 10] = [0; 64 << 10];
        let mut done = 0;
        while done < size {
            let part = (size - done).min(ZEROS.len() as u64);
            self.write(done, &ZEROS[..part as usize])?;
            done += part;
        }
        Ok(())
    }
}

impl<G: Gpu> Drop for Slice<G> {
    fn drop(&mut self) {
        let mut state = lock(&self.shared.state);
        let gone = match self.block {
            None => Some(self.heap.clone()),
            Some(block) => state.arena.give(block, (self.offset / PAGE) as u32, (self.size / PAGE) as u32),
        };
        if let Some(heap) = gone {
            state.release(heap);
        }
    }
}

struct State<G: Gpu> {
    arena: Arena<Arc<G::Heap>>,
    /// Heaps whose residency is to change at the next submit.
    add: Vec<Arc<G::Heap>>,
    remove: Vec<Arc<G::Heap>>,
}

impl<G: Gpu> State<G> {
    /// Takes a heap that nothing uses any more out of the GPU's reach.
    fn release(&mut self, heap: Arc<G::Heap>) {
        let waiting = self.add.len();
        self.add.retain(|other| !Arc::ptr_eq(other, &heap));
        // One that was never made resident need not be taken out.
        if self.add.len() == waiting {
            self.remove.push(heap);
        }
    }
}

/// What a memory and its slices have in common.
struct Shared<G: Gpu> {
    gpu: Arc<G>,
    state: Mutex<State<G>>,
}

pub struct Memory<G: Gpu> {
    shared: Arc<Shared<G>>,
}

impl<G: Gpu> Memory<G> {
    pub fn new(gpu: Arc<G>) -> Self {
        let state = State { arena: Arena::new((HEAP / PAGE) as u32), add: Vec::new(), remove: Vec::new() };
        Self { shared: Arc::new(Shared { gpu, state: Mutex::new(state) }) }
    }

    /// Zeroed memory that starts on a [`PAGE`] of its own. Any thread may ask.
    pub fn alloc(&self, size: u64) -> Result<Slice<G>> {
        if size == 0 || size > crate::caps::MAX_ALLOCATION {
            return Err(Error::OutOfMemory);
        }
        let size = size.next_multiple_of(PAGE);
        let gpu = &self.shared.gpu;
        let mut state = lock(&self.shared.state);
        let (heap, block, offset, dirty) = if size > HEAP {
            let heap = Arc::new(gpu.new_heap(size)?);
            state.add.push(heap.clone());
            (heap, None, 0, 0)
        } else {
            let State { arena, add, .. } = &mut *state;
            let taken = arena.take((size / PAGE) as u32, || {
                let heap = Arc::new(gpu.new_heap(HEAP)?);
                add.push(heap.clone());
                Ok::<_, Error>(heap)
            })?;
            let offset = u64::from(taken.page) * PAGE;
            (taken.heap, Some(taken.block), offset, u64::from(taken.dirty) * PAGE)
        };
        drop(state);
        let slice = Slice { shared: self.shared.clone(), heap, block, offset, size };
        // Outside the lock: the range is this slice's alone already.
        slice.zero(dirty)?;
        Ok(slice)
    }

    /// Lets the GPU reach what was allocated since the last call. The queue calls it once before
    /// each submit; when nothing changed it does nothing.
    pub fn commit_residency(&self) -> Result<()> {
        let mut state = lock(&self.shared.state);
        if state.add.is_empty() && state.remove.is_empty() {
            return Ok(());
        }
        let add: Vec<_> = state.add.iter().map(Arc::as_ref).collect();
        let remove: Vec<_> = state.remove.iter().map(Arc::as_ref).collect();
        self.shared.gpu.set_resident(&add, &remove)?;
        state.add.clear();
        state.remove.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_mtl::fake::Fake;

    #[test]
    fn residency_follows_the_heaps_once_a_submit() {
        let gpu = Arc::new(Fake::new());
        let memory = Memory::new(gpu.clone());
        let (one, two) = (memory.alloc(1).unwrap(), memory.alloc(PAGE + 1).unwrap());
        assert_eq!((one.size(), two.size()), (PAGE, 2 * PAGE));
        // Both are in one heap.
        assert_eq!(two.address(), one.address() + PAGE);
        assert!(gpu.resident().is_empty());
        memory.commit_residency().unwrap();
        memory.commit_residency().unwrap();
        assert_eq!((gpu.resident(), gpu.residency_commits()), (vec![one.address()], 1));
        let three = memory.alloc(PAGE).unwrap();
        memory.commit_residency().unwrap();
        assert_eq!(gpu.residency_commits(), 1);
        // A long one has a heap of its own, which leaves with it.
        let long = memory.alloc(HEAP + 1).unwrap();
        memory.commit_residency().unwrap();
        assert_eq!(gpu.resident(), [one.address(), long.address()]);
        drop(long);
        memory.commit_residency().unwrap();
        assert_eq!((gpu.resident(), gpu.residency_commits()), (vec![one.address()], 3));
        drop((two, three));
    }

    #[test]
    fn one_empty_heap_is_kept() {
        let gpu = Arc::new(Fake::new());
        let memory = Memory::new(gpu.clone());
        let (one, two) = (memory.alloc(HEAP).unwrap(), memory.alloc(HEAP).unwrap());
        memory.commit_residency().unwrap();
        let first = one.address();
        drop(one);
        memory.commit_residency().unwrap();
        assert_eq!(gpu.resident().len(), 2);
        drop(two);
        memory.commit_residency().unwrap();
        assert_eq!(gpu.resident(), [first]);
        assert_eq!(memory.alloc(PAGE).unwrap().address(), first);
    }

    #[test]
    fn memory_that_is_used_again_is_zeroed_and_never_shared() {
        let memory = Memory::new(Arc::new(Fake::new()));
        let mut held: Vec<Slice<Fake>> = Vec::new();
        for i in 0..600u64 {
            let slice = memory.alloc(1 + (i * 7919) % (5 * PAGE)).unwrap();
            let mut bytes = vec![1; slice.size() as usize];
            slice.read(0, &mut bytes).unwrap();
            assert!(bytes.iter().all(|&byte| byte == 0), "allocation {i} holds old bytes");
            slice.write(0, &vec![0xaa; bytes.len()]).unwrap();
            let range = slice.address()..slice.address() + slice.size();
            for other in &held {
                assert!(range.end <= other.address() || range.start >= other.address() + other.size());
            }
            held.push(slice);
            if i % 3 == 0 {
                held.swap_remove((i as usize * 31) % held.len());
            }
        }
    }

    #[test]
    fn a_slice_keeps_to_itself_and_outlives_its_memory() {
        let memory = Memory::new(Arc::new(Fake::new()));
        let slice = memory.alloc(PAGE).unwrap();
        slice.write(PAGE - 2, &[7, 8]).unwrap();
        assert_eq!(slice.write(PAGE - 1, &[7, 8]), Err(Error::Range));
        let mut bytes = [1; 3];
        slice.read(PAGE - 3, &mut bytes).unwrap();
        assert_eq!(bytes, [0, 7, 8]);
        assert_eq!(memory.alloc(0).err(), Some(Error::OutOfMemory));
        assert_eq!(memory.alloc(u64::MAX).err(), Some(Error::OutOfMemory));
        drop(memory);
        drop(slice);
    }

    /// `cargo test --release -p notvm-vk --lib a_thousand -- --ignored --nocapture`
    #[test]
    #[ignore = "it times the Mac's GPU"]
    fn a_thousand_allocations_and_the_next_frame_on_the_macs_gpu() {
        use notvm_mtl::metal::Metal;
        use notvm_mtl::Frame;

        let Ok(gpu) = Metal::new() else {
            eprintln!("no GPU with Metal 4 here: nothing timed");
            return;
        };
        let gpu = Arc::new(gpu);
        let memory = Arc::new(Memory::new(gpu.clone()));
        let queue = crate::queue::Queue::new(gpu, memory.clone()).unwrap();
        let uploads = Uploads::new(memory.clone());
        // A frame with nothing in it: what the allocations add is what is timed.
        let frame = || {
            let mut frame = queue.frame().unwrap();
            frame.begin().unwrap();
            frame.end().unwrap();
            let work = crate::encode::Encoded { frame, uploads: uploads.writer(), keep: Vec::new() };
            let number = queue.submit(vec![work]).unwrap();
            assert!(queue.wait(number, 1_000_000_000).unwrap());
        };
        frame();
        // The second round is in the memory of the first, which has to be zeroed.
        for round in ["new memory", "used memory"] {
            let start = std::time::Instant::now();
            let slices: Vec<_> = (0..1000).map(|_| memory.alloc(64 << 10).unwrap()).collect();
            let allocated = start.elapsed();
            frame();
            println!(
                "1,000 allocations of 64 KB in {round}: {allocated:.2?}, with the next frame {:.2?}",
                start.elapsed()
            );
            drop(slices);
            frame();
        }
    }
}
