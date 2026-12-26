//! The memory of a device. **A simple version that works:** every allocation is a heap of its own,
//! which is what KosmicKrisp is slow with. Milestone V0 replaces it by 64 MB heaps cut into slices,
//! behind the same functions.

mod upload;

use std::sync::{Arc, Mutex};

use notvm_mtl::{Gpu, PAGE};

use crate::{lock, Error, Result};

pub use upload::{Uploads, Writer, MAX_PUSH};

/// A range of a heap that belongs to its holder alone. Dropping it gives it back, so whoever drops
/// one makes sure that the GPU is done with it: [`crate::queue::Queue::retire`].
pub struct Slice<G: Gpu> {
    gpu: Arc<G>,
    heap: Arc<G::Heap>,
    offset: u64,
    size: u64,
    leaving: Arc<Mutex<Changes<G>>>,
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
        self.gpu.heap_address(&self.heap) + self.offset
    }

    /// The processor's address of its first byte, for `vkMapMemory`.
    pub fn host_address(&self) -> usize {
        self.gpu.heap_host_address(&self.heap) + self.offset as usize
    }

    /// Writes inside the slice, or refuses.
    pub fn write(&self, offset: u64, bytes: &[u8]) -> Result<()> {
        crate::Range::new(offset, bytes.len() as u64).check(self.size)?;
        Ok(self.gpu.write(&self.heap, self.offset + offset, bytes)?)
    }

    pub fn read(&self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        crate::Range::new(offset, bytes.len() as u64).check(self.size)?;
        Ok(self.gpu.read(&self.heap, self.offset + offset, bytes)?)
    }
}

impl<G: Gpu> Drop for Slice<G> {
    fn drop(&mut self) {
        let mut changes = lock(&self.leaving);
        let waiting = changes.add.len();
        changes.add.retain(|heap| !Arc::ptr_eq(heap, &self.heap));
        if changes.add.len() == waiting {
            changes.remove.push(self.heap.clone());
        }
    }
}

/// Heaps whose residency is to change at the next submit.
struct Changes<G: Gpu> {
    add: Vec<Arc<G::Heap>>,
    remove: Vec<Arc<G::Heap>>,
}

pub struct Memory<G: Gpu> {
    gpu: Arc<G>,
    changes: Arc<Mutex<Changes<G>>>,
}

impl<G: Gpu> Memory<G> {
    pub fn new(gpu: Arc<G>) -> Self {
        Self { gpu, changes: Arc::new(Mutex::new(Changes { add: Vec::new(), remove: Vec::new() })) }
    }

    /// Zeroed memory that starts on a [`PAGE`] of its own. Any thread may ask.
    pub fn alloc(&self, size: u64) -> Result<Slice<G>> {
        if size == 0 || size > crate::caps::MAX_ALLOCATION {
            return Err(Error::OutOfMemory);
        }
        let size = size.next_multiple_of(PAGE);
        let heap = Arc::new(self.gpu.new_heap(size)?);
        lock(&self.changes).add.push(heap.clone());
        Ok(Slice { gpu: self.gpu.clone(), heap, offset: 0, size, leaving: self.changes.clone() })
    }

    /// Lets the GPU reach what was allocated since the last call. The queue calls it once before
    /// each submit; when nothing changed it does nothing.
    pub fn commit_residency(&self) -> Result<()> {
        let mut changes = lock(&self.changes);
        if changes.add.is_empty() && changes.remove.is_empty() {
            return Ok(());
        }
        let add: Vec<_> = changes.add.iter().map(Arc::as_ref).collect();
        let remove: Vec<_> = changes.remove.iter().map(Arc::as_ref).collect();
        self.gpu.set_resident(&add, &remove)?;
        changes.add.clear();
        changes.remove.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_mtl::fake::Fake;

    #[test]
    fn residency_follows_the_allocations_once_a_submit() {
        let gpu = Arc::new(Fake::new());
        let memory = Memory::new(gpu.clone());
        let (one, two) = (memory.alloc(1).unwrap(), memory.alloc(PAGE + 1).unwrap());
        assert_eq!((one.size(), two.size()), (PAGE, 2 * PAGE));
        assert!(gpu.resident().is_empty());
        memory.commit_residency().unwrap();
        memory.commit_residency().unwrap();
        assert_eq!((gpu.resident().len(), gpu.residency_commits()), (2, 1));
        drop(one);
        memory.commit_residency().unwrap();
        assert_eq!(gpu.resident(), [two.address()]);
    }

    #[test]
    fn a_slice_keeps_to_itself() {
        let memory = Memory::new(Arc::new(Fake::new()));
        let slice = memory.alloc(PAGE).unwrap();
        slice.write(PAGE - 2, &[7, 8]).unwrap();
        assert_eq!(slice.write(PAGE - 1, &[7, 8]), Err(Error::Range));
        let mut bytes = [1; 3];
        slice.read(PAGE - 3, &mut bytes).unwrap();
        assert_eq!(bytes, [0, 7, 8]);
        assert_eq!(memory.alloc(0).err(), Some(Error::OutOfMemory));
        assert_eq!(memory.alloc(u64::MAX).err(), Some(Error::OutOfMemory));
    }
}
