//! The guest names its objects with 64-bit ids of its own choosing. They are only keys here:
//! what the driver gets is the handle the driver itself returned.

use std::collections::HashMap;

use crate::Error;

/// How many objects one context may have alive.
pub const MAX_OBJECTS: usize = 1 << 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// The kinds of handle, named as Vulkan names them.
pub enum Kind {
    Instance,
    PhysicalDevice,
    Device,
    Queue,
    Semaphore,
    CommandBuffer,
    Fence,
    DeviceMemory,
    Buffer,
    Image,
    Event,
    QueryPool,
    BufferView,
    ImageView,
    ShaderModule,
    PipelineCache,
    PipelineLayout,
    Pipeline,
    RenderPass,
    DescriptorSetLayout,
    Sampler,
    DescriptorSet,
    DescriptorPool,
    Framebuffer,
    CommandPool,
    SamplerYcbcrConversion,
}

/// Where a command buffer is between `vkBeginCommandBuffer` and `vkEndCommandBuffer`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Initial,
    Recording,
    Executable,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub kind: Kind,
    /// What the driver calls it.
    pub handle: u64,
    /// The guest's id of its device; 0 for a device.
    pub device: u64,
    /// The guest's id of its pool, for a command buffer; otherwise 0.
    pub pool: u64,
    /// Only meaningful for a command buffer.
    pub state: State,
}

#[derive(Debug, Default)]
pub struct Objects {
    map: HashMap<u64, Object>,
}

impl Objects {
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Whether `count` new objects may be made with these ids. Asked before the driver is, so
    /// that a refusal leaves nothing behind.
    pub fn check_new(&self, ids: &[u64]) -> Result<(), Error> {
        if self.map.len().saturating_add(ids.len()) > MAX_OBJECTS {
            return Err(Error::Limit("objects"));
        }
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        if let Some(pair) = sorted.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(Error::Handle(pair[0]));
        }
        match ids.iter().find(|&&id| id == 0 || self.map.contains_key(&id)) {
            Some(&id) => Err(Error::Handle(id)),
            None => Ok(()),
        }
    }

    pub fn insert(&mut self, id: u64, object: Object) -> Result<(), Error> {
        self.check_new(&[id])?;
        self.map.insert(id, object);
        Ok(())
    }

    pub fn get(&self, id: u64, kind: Kind) -> Result<&Object, Error> {
        match self.map.get(&id) {
            Some(object) if object.kind == kind => Ok(object),
            _ => Err(Error::Handle(id)),
        }
    }

    /// An object of `kind` that belongs to the device with id `device`.
    pub fn child(&self, id: u64, kind: Kind, device: u64) -> Result<&Object, Error> {
        let object = self.get(id, kind)?;
        if object.device == device {
            Ok(object)
        } else {
            Err(Error::Handle(id))
        }
    }

    pub fn set_state(&mut self, id: u64, state: State) {
        if let Some(object) = self.map.get_mut(&id) {
            object.state = state;
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.map.remove(&id);
    }

    /// Forgets the command buffers of a pool that is going.
    pub fn remove_pool_members(&mut self, pool: u64) {
        self.map.retain(|_, object| object.pool != pool);
    }
}
