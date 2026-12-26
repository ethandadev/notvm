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
    /// The guest's id of its device; 0 for an instance, a physical device and a device.
    pub device: u64,
    /// The guest's id of what else it belongs to: the pool of a command buffer or descriptor set,
    /// the instance of a physical device, the physical device of a device; otherwise 0.
    pub pool: u64,
    /// The size of device memory; the family and index of a queue; otherwise 0.
    pub size: u64,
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

    /// The object with this id, whatever it is.
    pub fn find(&self, id: u64) -> Option<&Object> {
        self.map.get(&id)
    }

    /// The id under which the guest knows the driver's physical device `handle` of an instance.
    /// The lowest, if it was named more than once.
    pub fn physical_device(&self, instance: u64, handle: u64) -> Option<u64> {
        self.map
            .iter()
            .filter(|(_, o)| o.kind == Kind::PhysicalDevice && o.pool == instance && o.handle == handle)
            .map(|(&id, _)| id)
            .min()
    }

    /// Back to the initial state for the command buffers of a pool.
    pub fn reset_pool_members(&mut self, pool: u64) {
        for object in self.map.values_mut().filter(|object| object.pool == pool) {
            object.state = State::Initial;
        }
    }

    /// Forgets all that belongs to a device, but not the device.
    pub fn remove_device_members(&mut self, device: u64) {
        self.map.retain(|_, object| object.device != device);
    }

    /// Forgets the physical devices of an instance, their devices and all that is in those.
    pub fn remove_instance_members(&mut self, instance: u64) {
        let physical: std::collections::HashSet<u64> =
            self.ids(|o| o.kind == Kind::PhysicalDevice && o.pool == instance);
        let devices: std::collections::HashSet<u64> =
            self.ids(|o| o.kind == Kind::Device && physical.contains(&o.pool));
        self.map
            .retain(|id, object| !physical.contains(id) && !devices.contains(id) && !devices.contains(&object.device));
    }

    fn ids<C: FromIterator<u64>>(&self, which: impl Fn(&Object) -> bool) -> C {
        self.map.iter().filter(|(_, object)| which(object)).map(|(&id, _)| id).collect()
    }

    /// Forgets the command buffers of a pool that is going.
    pub fn remove_pool_members(&mut self, pool: u64) {
        self.map.retain(|_, object| object.pool != pool);
    }
}
