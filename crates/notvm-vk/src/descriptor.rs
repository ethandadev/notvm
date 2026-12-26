//! Descriptor pools and sets. **A stub:** milestone V0 fills memory here, by [`notvm_msl::layout`].

use std::marker::PhantomData;
use std::sync::Arc;

use notvm_msl::SetLayout;
use notvm_mtl::Gpu;

use crate::memory::Memory;
use crate::objects::Objects;
use crate::{Error, PoolDesc, Result, Write};

/// `VkDescriptorPool`: one slice of memory that its sets share.
pub struct Pool<G: Gpu> {
    left: u32,
    kind: PhantomData<fn() -> G>,
}

impl<G: Gpu> Pool<G> {
    pub fn new(_memory: &Memory<G>, desc: &PoolDesc) -> Result<Self> {
        Ok(Self { left: desc.max_sets, kind: PhantomData })
    }

    /// A set whose descriptors name nothing. [`Error::OutOfPool`] when there is no room.
    pub fn allocate(&mut self, layout: &Arc<SetLayout>) -> Result<Set<G>> {
        self.left = self.left.checked_sub(1).ok_or(Error::OutOfPool)?;
        Ok(Set { layout: layout.clone(), kind: PhantomData })
    }

    /// Takes the memory of a set back. Only sets of this pool are given.
    pub fn free(&mut self, _set: Set<G>) {
        self.left += 1;
    }
}

/// `VkDescriptorSet`.
pub struct Set<G: Gpu> {
    layout: Arc<SetLayout>,
    kind: PhantomData<fn() -> G>,
}

impl<G: Gpu> Set<G> {
    pub fn layout(&self) -> &Arc<SetLayout> {
        &self.layout
    }

    /// The GPU address of its memory, which a draw's root names. 0 for a set of no size.
    pub fn address(&self) -> u64 {
        0
    }
}

/// Writes descriptors: checks everything, then writes everything. Values past the end of a
/// binding's array go on in the next binding, as Vulkan says.
pub fn write<G: Gpu>(_gpu: &G, objects: &Objects<G>, writes: &[Write<'_, G>]) -> Result<()> {
    for write in writes {
        objects.sets.get(write.set)?;
    }
    Ok(())
}
