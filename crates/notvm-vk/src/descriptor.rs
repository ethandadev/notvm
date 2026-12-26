//! Descriptor pools and sets. A pool is one slice of memory, and a set is a range of it that holds
//! what [`notvm_msl::layout`] says: 16 bytes for each descriptor.
//!
//! No descriptor leads to memory of somebody else, whatever the guest does:
//!
//! - A set keeps its pool's memory, and the memory behind each buffer descriptor that was written,
//!   until the descriptor is written again or the set is gone. A list keeps what the sets it binds
//!   held then ([`Contents`]).
//! - A list was checked against what its sets held: dynamic offsets against the size of the buffer.
//!   So it is not submitted once one of them was written or freed ([`Contents::unchanged`]).
//! - A set that a submit uses is neither written nor freed until the GPU is done.
//!
//! Images and samplers in descriptors are a later milestone: they are refused here.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use notvm_msl::layout::DESCRIPTOR_SIZE;
use notvm_msl::SetLayout;
use notvm_mtl::Gpu;

use crate::memory::{Memory, Slice};
use crate::objects::Objects;
use crate::{caps, lock, DescriptorKind, Error, PoolDesc, Result, Value, Write};

/// Tells the pools of all devices apart, for [`Pool::owns`].
static POOLS: AtomicU64 = AtomicU64::new(0);

/// `VkDescriptorPool`: one slice of memory that its sets share.
pub struct Pool<G: Gpu> {
    number: u64,
    memory: Arc<Slice<G>>,
    /// The ranges of `memory` that no set has, as offset and size, by offset and not touching.
    free: Vec<(u64, u64)>,
    sets_left: u32,
}

impl<G: Gpu> Pool<G> {
    pub fn new(memory: &Memory<G>, desc: &PoolDesc) -> Result<Self> {
        let size = u64::from(desc.descriptors) * u64::from(DESCRIPTOR_SIZE);
        let slice = Arc::new(memory.alloc(size.max(u64::from(DESCRIPTOR_SIZE)))?);
        let free = if size == 0 { Vec::new() } else { vec![(0, size)] };
        let number = POOLS.fetch_add(1, Ordering::Relaxed);
        Ok(Self { number, memory: slice, free, sets_left: desc.max_sets })
    }

    /// A set whose descriptors name nothing. [`Error::OutOfPool`] when there is no room.
    pub fn allocate(&mut self, layout: &Arc<SetLayout>) -> Result<Set<G>> {
        let sets_left = self.sets_left.checked_sub(1).ok_or(Error::OutOfPool)?;
        let size = u64::from(layout.size());
        let mut offset = 0;
        if size != 0 {
            let at = self.free.iter().position(|&(_, room)| room >= size).ok_or(Error::OutOfPool)?;
            offset = self.free[at].0;
            // The memory may have been another set's.
            let zeros = [0; 4096];
            for start in (0..size).step_by(zeros.len()) {
                let len = (size - start).min(zeros.len() as u64) as usize;
                self.memory.write(offset + start, &zeros[..len])?;
            }
            let room = &mut self.free[at];
            *room = (room.0 + size, room.1 - size);
            if room.1 == 0 {
                self.free.remove(at);
            }
        }
        self.sets_left = sets_left;
        let held = Held {
            slack: vec![0; layout.dynamic_count() as usize].into(),
            buffers: (0..size / u64::from(DESCRIPTOR_SIZE)).map(|_| None).collect(),
            contents: None,
        };
        Ok(Set {
            layout: layout.clone(),
            pool: self.number,
            memory: self.memory.clone(),
            offset,
            size,
            stamp: Arc::default(),
            held: Mutex::new(held),
        })
    }

    /// Whether this pool made the set.
    pub fn owns(&self, set: &Set<G>) -> bool {
        set.pool == self.number
    }

    /// Takes the memory of a set back. Only sets of this pool are given.
    pub fn free(&mut self, set: Set<G>) {
        if !self.owns(&set) {
            return;
        }
        self.sets_left += 1;
        set.stamp.changes.fetch_add(1, Ordering::Relaxed);
        let Set { offset, size, .. } = set;
        if size == 0 {
            return;
        }
        let at = self.free.partition_point(|&(start, _)| start < offset);
        self.free.insert(at, (offset, size));
        if self.free.get(at + 1).is_some_and(|next| offset + size == next.0) {
            self.free[at].1 += self.free.remove(at + 1).1;
        }
        if at > 0 && self.free[at - 1].0 + self.free[at - 1].1 == offset {
            self.free[at - 1].1 += self.free.remove(at).1;
        }
    }
}

/// `VkDescriptorSet`.
pub struct Set<G: Gpu> {
    layout: Arc<SetLayout>,
    pool: u64,
    memory: Arc<Slice<G>>,
    offset: u64,
    size: u64,
    stamp: Arc<Stamp>,
    held: Mutex<Held<G>>,
}

/// What a set shares with the lists that bind it. The device's lock of sets in use is held to
/// change either, or to act on what is read.
#[derive(Default)]
pub(crate) struct Stamp {
    /// How often the set was written or freed.
    changes: AtomicU64,
    /// The number of the last submit that used it.
    used: AtomicU64,
}

impl Stamp {
    pub(crate) fn submitted(&self, number: u64) {
        self.used.store(number, Ordering::Relaxed);
    }

    /// Whether a submit after the `completed` one used the set.
    pub(crate) fn in_use(&self, completed: u64) -> bool {
        self.used.load(Ordering::Relaxed) > completed
    }
}

/// What a set holds by what was written to it.
pub(crate) struct Held<G: Gpu> {
    /// For each dynamic descriptor, the largest dynamic offset that keeps its range inside its
    /// buffer. 0 while it names nothing.
    slack: Box<[u64]>,
    /// For each descriptor, the memory it names.
    buffers: Box<[Option<Arc<Slice<G>>>]>,
    /// Made when a list first asks after a write.
    contents: Option<Arc<Contents<G>>>,
}

impl<G: Gpu> Held<G> {
    /// The largest offset allowed for the dynamic descriptor with this index.
    pub(crate) fn slack(&self, index: usize) -> u64 {
        self.slack.get(index).copied().unwrap_or(0)
    }
}

/// What a list keeps of a set it binds.
pub(crate) struct Contents<G: Gpu> {
    stamp: Arc<Stamp>,
    changes: u64,
    /// The pool's memory and the buffers', each once. Only kept alive.
    _memory: Vec<Arc<Slice<G>>>,
}

impl<G: Gpu> Contents<G> {
    /// The stamp of the set, if the set was not written or freed since.
    pub(crate) fn unchanged(&self) -> Option<&Arc<Stamp>> {
        (self.stamp.changes.load(Ordering::Relaxed) == self.changes).then_some(&self.stamp)
    }
}

impl<G: Gpu> Set<G> {
    pub fn layout(&self) -> &Arc<SetLayout> {
        &self.layout
    }

    /// The GPU address of its memory, which a draw's root names. 0 for a set of no size.
    pub fn address(&self) -> u64 {
        if self.size == 0 {
            return 0;
        }
        self.memory.address() + self.offset
    }

    pub(crate) fn stamp(&self) -> &Stamp {
        &self.stamp
    }

    /// What it holds, which does not change while the caller has the guard.
    pub(crate) fn held(&self) -> MutexGuard<'_, Held<G>> {
        lock(&self.held)
    }

    /// What a list keeps of it, with `held` its own.
    pub(crate) fn contents(&self, held: &mut Held<G>) -> Arc<Contents<G>> {
        let Held { buffers, contents, .. } = held;
        let contents = contents.get_or_insert_with(|| {
            let mut seen = HashSet::new();
            let memory = std::iter::once(&self.memory).chain(buffers.iter().flatten());
            let memory = memory.filter(|slice| seen.insert(Arc::as_ptr(slice))).cloned().collect();
            let changes = self.stamp.changes.load(Ordering::Relaxed);
            Arc::new(Contents { stamp: self.stamp.clone(), changes, _memory: memory })
        });
        contents.clone()
    }
}

struct Checked<'a, G: Gpu> {
    set: &'a Set<G>,
    at: u32,
    bytes: [u8; DESCRIPTOR_SIZE as usize],
    buffer: Arc<Slice<G>>,
    /// The index of a dynamic descriptor and its new slack.
    dynamic: Option<(u32, u64)>,
}

/// Writes descriptors: checks everything, then writes everything. Values past the end of a
/// binding's array go on in the next binding, as Vulkan says. `completed` is the number of the last
/// submit the GPU is done with.
pub(crate) fn write<G: Gpu>(objects: &Objects<G>, writes: &[Write<'_, G>], completed: u64) -> Result<()> {
    let mut checked = Vec::new();
    for write in writes {
        check(objects, write, &mut checked)?;
    }
    if checked.iter().any(|write| write.set.stamp.in_use(completed)) {
        return Err(Error::Invalid("write of a set in use"));
    }
    for Checked { set, at, bytes, buffer, dynamic } in checked {
        let mut held = set.held();
        set.memory.write(set.offset + u64::from(at), &bytes)?;
        if let Some(place) = held.buffers.get_mut((at / DESCRIPTOR_SIZE) as usize) {
            *place = Some(buffer);
        }
        if let Some((index, slack)) = dynamic {
            if let Some(place) = held.slack.get_mut(index as usize) {
                *place = slack;
            }
        }
        held.contents = None;
        set.stamp.changes.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

fn check<'a, G: Gpu>(objects: &'a Objects<G>, write: &Write<'_, G>, out: &mut Vec<Checked<'a, G>>) -> Result<()> {
    let set = objects.sets.get(write.set)?;
    let bindings = set.layout.bindings();
    let first = bindings.binary_search_by_key(&write.binding, |binding| binding.number);
    let mut at = first.map_err(|_| Error::Invalid("binding of a descriptor write"))?;
    let kind = bindings[at].kind;
    let align = match kind {
        DescriptorKind::UniformBuffer | DescriptorKind::UniformBufferDynamic => caps::UNIFORM_ALIGN,
        DescriptorKind::StorageBuffer | DescriptorKind::StorageBufferDynamic => caps::STORAGE_ALIGN,
        _ => return Err(Error::Unsupported("images and samplers in descriptors")),
    };
    if write.values.is_empty() {
        return Err(Error::Invalid("descriptor write of nothing"));
    }
    let mut element = write.element;
    // The descriptors, and the dynamic ones, before the binding at `at`. Counted along, as a set
    // may have very many bindings.
    let mut before: u32 = bindings[..at].iter().map(|binding| binding.count).sum();
    let dynamic_before = bindings[..at].iter().filter(|binding| binding.kind.is_dynamic());
    let mut dynamic_before: u32 = dynamic_before.map(|binding| binding.count).sum();
    for value in write.values {
        let binding = loop {
            let binding = bindings.get(at).ok_or(Error::Invalid("descriptor write past the last binding"))?;
            if element < binding.count {
                break binding;
            }
            element -= binding.count;
            before += binding.count;
            if binding.kind.is_dynamic() {
                dynamic_before += binding.count;
            }
            at += 1;
        };
        if binding.kind != kind {
            return Err(Error::Invalid("descriptor write across kinds"));
        }
        let Value::Buffer { buffer, range } = *value else {
            return Err(Error::Invalid("image for a buffer descriptor"));
        };
        let buffer = objects.buffers.get(buffer)?;
        if !range.offset.is_multiple_of(align) {
            return Err(Error::Invalid("descriptor offset"));
        }
        let (address, size) = buffer.address(range)?;
        let (memory, _) = buffer.memory.as_ref().ok_or(Error::Invalid("buffer without memory"))?;
        if size == 0 {
            return Err(Error::Invalid("descriptor of no bytes"));
        }
        let mut bytes = [0; DESCRIPTOR_SIZE as usize];
        bytes[..8].copy_from_slice(&address.to_le_bytes());
        bytes[8..].copy_from_slice(&size.to_le_bytes());
        let place = (before + element) * DESCRIPTOR_SIZE;
        let slack = buffer.size - range.offset - size;
        let dynamic = binding.kind.is_dynamic().then_some((dynamic_before + element, slack));
        out.push(Checked { set, at: place, bytes, buffer: memory.clone(), dynamic });
        element += 1;
    }
    Ok(())
}
