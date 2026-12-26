//! A set that is written, freed or left without its buffer while lists name it: the GPU never gets
//! an address outside what still is.

mod common;

use std::sync::atomic::Ordering;

use common::spy::Spy;
use common::{Scene, HEIGHT, WIDTH};
use notvm_mtl::fake::Call;
use notvm_vk::descriptor::{Pool, Set};
use notvm_vk::objects::{Allocation, Buffer};
use notvm_vk::*;

const LARGE: u64 = 1 << 20;
/// The largest dynamic offset of 16 bytes in the large buffer.
const FAR: u32 = (LARGE - 16) as u32;
const CHANGED: Error = Error::Invalid("set changed since it was bound");

struct World {
    scene: Scene<Spy>,
    layout: Id<std::sync::Arc<notvm_msl::SetLayout>>,
    pool: Id<Pool<Spy>>,
    set: Id<Set<Spy>>,
    large: (Id<Buffer<Spy>>, Id<Allocation<Spy>>),
    small: (Id<Buffer<Spy>>, Id<Allocation<Spy>>),
}

fn world() -> World {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let device = &scene.device;
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
    let layout = device.create_set_layout(vec![binding]).unwrap();
    let pool = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 1 }).unwrap();
    let set = device.allocate_sets(pool, &[layout]).unwrap()[0];
    let buffer = |size| {
        let buffer = device.create_buffer(&BufferDesc { size }).unwrap();
        let memory = device.allocate(size).unwrap();
        device.bind_buffer(buffer, memory, 0).unwrap();
        (buffer, memory)
    };
    let (large, small) = (buffer(LARGE), buffer(16));
    let world = World { scene, layout, pool, set, large, small };
    world.write(set, large.0).unwrap();
    world
}

impl World {
    fn write(&self, set: Id<Set<Spy>>, buffer: Id<Buffer<Spy>>) -> Result<()> {
        let values = [Value::Buffer { buffer, range: Range::new(0, 16) }];
        self.scene.device.write_sets(&[Write { set, binding: 0, element: 0, values: &values }])
    }

    /// One draw with the set at this dynamic offset.
    fn record(&self, offset: u32) -> Result<CommandBuffer<Spy>> {
        let scene = &self.scene;
        let mut buffer = CommandBuffer::default();
        scene.device.begin(&mut buffer, false)?;
        let area = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
        let sets = [self.set];
        for command in [
            Cmd::BeginRendering { area, colors: &colors, depth: None },
            Cmd::BindPipeline(scene.pipelines[0]),
            Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] },
            Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[offset] },
            Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 },
            Cmd::EndRendering,
        ] {
            scene.device.push(&mut buffer, command);
        }
        scene.device.end(&mut buffer)?;
        Ok(buffer)
    }

    fn submit(&self, buffer: &mut CommandBuffer<Spy>) -> Result<()> {
        let submit = Submit { waits: &[], commands: vec![buffer], signals: &[] };
        self.scene.device.submit(vec![submit], None)
    }

    /// The address, size and dynamic offset the last draw reaches, from its root.
    fn reached(&self) -> (u64, u64, u64) {
        let gpu = self.scene.device.gpu();
        let root = gpu.log().iter().rev().find_map(|call| match *call {
            Call::SetAddress(_, 0, address) => Some(address),
            _ => None,
        });
        let word = |address| u64::from_le_bytes(gpu.bytes(address, 8).try_into().unwrap());
        let root = root.expect("a draw");
        let (set, offset) = (word(root), word(root + 8) & u64::from(u32::MAX));
        (word(set), word(set + 8), offset)
    }
}

#[test]
fn a_set_written_after_it_was_bound_stops_the_submit() {
    let world = world();
    let mut buffer = world.record(FAR).unwrap();
    world.submit(&mut buffer).unwrap();
    let (address, size, offset) = world.reached();
    assert_eq!((size, offset), (16, u64::from(FAR)));
    assert!(world.scene.device.gpu().alive(address + offset, size));
    // Before the first submit and before a later one.
    let mut unsubmitted = world.record(FAR).unwrap();
    world.write(world.set, world.small.0).unwrap();
    let draws = world.scene.device.gpu().log().len();
    assert_eq!(world.submit(&mut unsubmitted), Err(CHANGED));
    assert_eq!(world.submit(&mut buffer), Err(CHANGED));
    assert_eq!(world.scene.device.gpu().log().len(), draws);
    assert_eq!(world.record(FAR).err(), Some(Error::Range));
    world.submit(&mut world.record(0).unwrap()).unwrap();
}

#[test]
fn a_freed_set_stops_the_submit_though_its_memory_is_used_again() {
    let world = world();
    let device = &world.scene.device;
    let mut buffer = world.record(FAR).unwrap();
    device.free_sets(world.pool, &[world.set]).unwrap();
    let again = device.allocate_sets(world.pool, &[world.layout]).unwrap()[0];
    world.write(again, world.small.0).unwrap();
    assert_eq!(world.submit(&mut buffer), Err(CHANGED));
}

#[test]
fn a_set_keeps_the_memory_of_a_destroyed_buffer_until_it_is_written_again() {
    let world = world();
    let device = &world.scene.device;
    let mut buffer = world.record(FAR).unwrap();
    world.submit(&mut buffer).unwrap();
    let (address, _, _) = world.reached();
    drop(buffer);
    device.destroy_buffer(world.large.0).unwrap();
    device.free(world.large.1).unwrap();
    device.wait_idle().unwrap();
    let mut buffer = world.record(FAR).unwrap();
    world.submit(&mut buffer).unwrap();
    assert_eq!(world.reached(), (address, 16, u64::from(FAR)));
    assert!(device.gpu().alive(address + u64::from(FAR), 16));
    drop(buffer);
    world.write(world.set, world.small.0).unwrap();
    // Residency, which holds the heap too, changes at a submit.
    world.submit(&mut world.record(0).unwrap()).unwrap();
    // The memory is free: its heap is gone, or the next allocation of that size gets the range.
    let next = device.allocate(LARGE).unwrap();
    let next = device.gpu().address_of(device.map(next).unwrap().0);
    assert!(next == address || !device.gpu().alive(address, 16));
}

#[test]
fn a_set_the_gpu_uses_is_neither_written_nor_freed() {
    let world = world();
    let device = &world.scene.device;
    let mut buffer = world.record(0).unwrap();
    device.gpu().busy.store(true, Ordering::Relaxed);
    world.submit(&mut buffer).unwrap();
    assert_eq!(world.write(world.set, world.small.0), Err(Error::Invalid("write of a set in use")));
    assert_eq!(device.free_sets(world.pool, &[world.set]), Err(Error::Invalid("freeing a set in use")));
    device.gpu().busy.store(false, Ordering::Relaxed);
    world.write(world.set, world.small.0).unwrap();
    device.free_sets(world.pool, &[world.set]).unwrap();
}
