//! Where a shader finds its data. **The translator and the driver's core both go by this.**
//!
//! Metal's buffer index [`ROOT_BUFFER`] holds, in every stage, the address of the draw's *root*:
//!
//! | Bytes | What |
//! |---|---|
//! | 8 for each set of the pipeline layout | the GPU address of the set's memory, 0 if none is bound |
//! | 4 for each dynamic buffer | its dynamic offset; by set, then binding, then array element |
//! | up to a multiple of 16 | nothing |
//! | the push constants | as the guest wrote them |
//!
//! A set's memory holds [`DESCRIPTOR_SIZE`] bytes for each descriptor, by binding, then array
//! element: two little-endian 64-bit words.
//!
//! | Kind | First word | Second word |
//! |---|---|---|
//! | a buffer | its GPU address, offset included | the bytes that may be reached from there |
//! | a sampled or storage image | the texture's `gpuResourceID` | 0 |
//! | a sampler | 0 | the sampler's `gpuResourceID` |
//! | an image with its sampler | the texture's | the sampler's |
//!
//! A dynamic buffer's address is the first word **plus** its dynamic offset from the root. The
//! second word does not shrink by that offset.
//!
//! Vertex buffer binding `n` is at buffer index [`vertex_buffer_index`]`(n)`. Metal fetches the
//! attributes: input location `n` is `[[attribute(n)]]` of the `[[stage_in]]` structure. A value
//! between the stages at location `n` is `[[user(locn<n>)]]`, a colour output `[[color(<n>)]]`.

use crate::Error;

pub const ROOT_BUFFER: u32 = 0;
pub const DESCRIPTOR_SIZE: u32 = 16;
/// Vertex buffer bindings of one pipeline: indices 1 to 30 of Metal's 31.
pub const MAX_VERTEX_BUFFERS: u32 = 30;
pub const MAX_SETS: usize = 8;
pub const MAX_PUSH: u32 = 256;
/// Descriptors in one set. The large tables of Direct3D 12 are a later milestone.
pub const MAX_DESCRIPTORS: u32 = 1 << 16;

/// The buffer index of a vertex buffer binding.
pub fn vertex_buffer_index(binding: u32) -> Option<u32> {
    (binding < MAX_VERTEX_BUFFERS).then_some(binding + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DescriptorKind {
    UniformBuffer,
    StorageBuffer,
    UniformBufferDynamic,
    StorageBufferDynamic,
    SampledImage,
    StorageImage,
    Sampler,
    CombinedImageSampler,
}

impl DescriptorKind {
    pub fn is_dynamic(self) -> bool {
        matches!(self, Self::UniformBufferDynamic | Self::StorageBufferDynamic)
    }

    pub fn is_buffer(self) -> bool {
        self.is_dynamic() || matches!(self, Self::UniformBuffer | Self::StorageBuffer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    pub number: u32,
    pub kind: DescriptorKind,
    /// The array's length; 1 when it is no array. 0 reserves the number and nothing else.
    pub count: u32,
}

/// The layout of one descriptor set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SetLayout {
    /// By number.
    bindings: Vec<Binding>,
}

impl SetLayout {
    pub fn new(mut bindings: Vec<Binding>) -> Result<Self, Error> {
        bindings.sort_by_key(|binding| binding.number);
        if bindings.windows(2).any(|pair| pair[0].number == pair[1].number) {
            return Err(Error::Layout("two bindings with one number"));
        }
        let mut total = 0u32;
        for binding in &bindings {
            total = total.saturating_add(binding.count);
        }
        if total > MAX_DESCRIPTORS {
            return Err(Error::Limit("descriptors in a set"));
        }
        Ok(Self { bindings })
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn binding(&self, number: u32) -> Option<&Binding> {
        self.bindings.binary_search_by_key(&number, |binding| binding.number).ok().map(|i| &self.bindings[i])
    }

    /// The bytes of a set's memory.
    pub fn size(&self) -> u32 {
        self.bindings.iter().map(|binding| binding.count).sum::<u32>() * DESCRIPTOR_SIZE
    }

    /// Where a descriptor is in the set's memory.
    pub fn offset(&self, number: u32, element: u32) -> Option<u32> {
        self.index(number, element, |_| true).map(|index| index * DESCRIPTOR_SIZE)
    }

    /// How many dynamic offsets a set of this layout takes when it is bound.
    pub fn dynamic_count(&self) -> u32 {
        self.bindings.iter().filter(|binding| binding.kind.is_dynamic()).map(|binding| binding.count).sum()
    }

    /// Which of the set's dynamic offsets is this descriptor's.
    pub fn dynamic_index(&self, number: u32, element: u32) -> Option<u32> {
        self.binding(number).filter(|binding| binding.kind.is_dynamic())?;
        self.index(number, element, DescriptorKind::is_dynamic)
    }

    /// The place of a descriptor among those whose kind `counts`.
    fn index(&self, number: u32, element: u32, counts: impl Fn(DescriptorKind) -> bool) -> Option<u32> {
        self.binding(number).filter(|binding| element < binding.count)?;
        let before = self.bindings.iter().take_while(|binding| binding.number < number);
        Some(before.filter(|binding| counts(binding.kind)).map(|binding| binding.count).sum::<u32>() + element)
    }
}

/// A pipeline layout: its sets and its push constants.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Layout {
    sets: Vec<SetLayout>,
    push_size: u32,
}

impl Layout {
    /// `push_size` is where the last push constant range ends, and a multiple of four.
    pub fn new(sets: Vec<SetLayout>, push_size: u32) -> Result<Self, Error> {
        if sets.len() > MAX_SETS {
            return Err(Error::Limit("descriptor sets"));
        }
        if push_size > MAX_PUSH {
            return Err(Error::Limit("push constants"));
        }
        if !push_size.is_multiple_of(4) {
            return Err(Error::Layout("push constants are not whole words"));
        }
        Ok(Self { sets, push_size })
    }

    pub fn sets(&self) -> &[SetLayout] {
        &self.sets
    }

    pub fn push_size(&self) -> u32 {
        self.push_size
    }

    /// Where the root holds the address of a set.
    pub fn set_offset(&self, set: u32) -> Option<u32> {
        ((set as usize) < self.sets.len()).then_some(set * 8)
    }

    /// Where the root holds the first dynamic offset of a set. The others of the set follow it.
    pub fn dynamic_offset(&self, set: u32) -> Option<u32> {
        let before = self.sets.get(..set as usize)?;
        self.sets.get(set as usize)?;
        Some(self.sets.len() as u32 * 8 + before.iter().map(SetLayout::dynamic_count).sum::<u32>() * 4)
    }

    /// Where the push constants start in the root.
    pub fn push_offset(&self) -> u32 {
        let dynamic: u32 = self.sets.iter().map(SetLayout::dynamic_count).sum();
        (self.sets.len() as u32 * 8 + dynamic * 4).next_multiple_of(16)
    }

    /// The bytes of a root: a multiple of 16, which is also its alignment.
    pub fn root_size(&self) -> u32 {
        (self.push_offset() + self.push_size).next_multiple_of(16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(number: u32, kind: DescriptorKind, count: u32) -> Binding {
        Binding { number, kind, count }
    }

    #[test]
    fn the_benchs_root_is_eighty_bytes() {
        let set = SetLayout::new(vec![binding(0, DescriptorKind::UniformBufferDynamic, 1)]).unwrap();
        let layout = Layout::new(vec![set], 64).unwrap();
        assert_eq!(layout.set_offset(0), Some(0));
        assert_eq!(layout.dynamic_offset(0), Some(8));
        assert_eq!(layout.push_offset(), 16);
        assert_eq!(layout.root_size(), 80);
        assert_eq!(layout.set_offset(1), None);
        assert_eq!(layout.dynamic_offset(1), None);
    }

    #[test]
    fn bindings_are_laid_out_by_number_and_not_by_order() {
        use DescriptorKind::*;
        let set = SetLayout::new(vec![
            binding(7, StorageBufferDynamic, 2),
            binding(1, CombinedImageSampler, 3),
            binding(2, UniformBufferDynamic, 1),
            binding(4, Sampler, 0),
        ])
        .unwrap();
        assert_eq!(set.size(), 6 * 16);
        assert_eq!(set.offset(1, 2), Some(32));
        assert_eq!(set.offset(1, 3), None);
        assert_eq!(set.offset(2, 0), Some(48));
        assert_eq!(set.offset(4, 0), None);
        assert_eq!(set.offset(7, 1), Some(80));
        assert_eq!(set.dynamic_count(), 3);
        assert_eq!(set.dynamic_index(2, 0), Some(0));
        assert_eq!(set.dynamic_index(7, 1), Some(2));
        assert_eq!(set.dynamic_index(1, 0), None);
    }

    #[test]
    fn later_sets_follow_the_dynamic_offsets_of_earlier_ones() {
        let one = SetLayout::new(vec![binding(0, DescriptorKind::UniformBufferDynamic, 3)]).unwrap();
        let layout = Layout::new(vec![one.clone(), SetLayout::default(), one], 0).unwrap();
        assert_eq!(layout.dynamic_offset(0), Some(24));
        assert_eq!(layout.dynamic_offset(2), Some(36));
        assert_eq!(layout.root_size(), 48);
    }

    #[test]
    fn contradictions_and_floods_are_refused() {
        let twice = vec![binding(3, DescriptorKind::Sampler, 1); 2];
        assert!(SetLayout::new(twice).is_err());
        let flood = vec![binding(0, DescriptorKind::Sampler, u32::MAX), binding(1, DescriptorKind::Sampler, 2)];
        assert_eq!(SetLayout::new(flood), Err(Error::Limit("descriptors in a set")));
        assert!(Layout::new(vec![SetLayout::default(); 9], 0).is_err());
        assert!(Layout::new(vec![], 257).is_err());
        assert!(Layout::new(vec![], 6).is_err());
        assert_eq!(vertex_buffer_index(29), Some(30));
        assert_eq!(vertex_buffer_index(30), None);
    }
}
