//! Ten thousand command buffers of random commands, with ids and offsets that are mostly right and
//! sometimes not, while objects come and go. Nothing panics, and every address the GPU is given
//! lies in memory that still is. The second test does the same with images, views, samplers,
//! depth and copies between images: every texture and sampler named still is.

mod common;
#[path = "random/pictures.rs"]
mod pictures;

use common::spy::Spy;
use common::{Scene, HEIGHT, WIDTH};
use notvm_vk::descriptor::Set;
use notvm_vk::objects::{Allocation, Buffer, View};
use notvm_vk::*;

/// xorshift64*.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }

    fn once_in(&mut self, times: u64) -> bool {
        self.below(times) == 0
    }

    /// Mostly the good value, sometimes anything.
    fn or_any(&mut self, good: u64) -> u64 {
        match self.below(64) {
            0 => self.next(),
            1 => u64::from(u32::MAX) - self.below(32),
            2 => self.below(1 << 18),
            _ => good,
        }
    }

    fn small(&mut self, good: u64) -> u32 {
        self.or_any(good) as u32
    }

    fn pick<T: Copy>(&mut self, things: &[T]) -> T {
        things[self.below(things.len() as u64) as usize]
    }
}

const SIZE: u64 = 4096;

struct World {
    scene: Scene<Spy>,
    random: Random,
    buffers: Vec<Id<Buffer<Spy>>>,
    sets: Vec<Id<Set<Spy>>>,
    /// Every id of a destroyed object stays in the lists, to be named again.
    views: Vec<Id<View<Spy>>>,
    /// Where every buffer that had memory is or was, as address and size.
    ranges: Vec<(u64, u64)>,
}

impl World {
    fn range(&mut self, memory: Id<Allocation<Spy>>, size: u64) {
        let device = &self.scene.device;
        let address = device.gpu().address_of(device.map(memory).unwrap().0);
        self.ranges.push((address, size));
    }

    fn buffer(&mut self) -> Result<Id<Buffer<Spy>>> {
        let device = &self.scene.device;
        let buffer = device.create_buffer(&BufferDesc { size: SIZE })?;
        if !self.random.once_in(16) {
            let memory = device.allocate(SIZE)?;
            device.bind_buffer(buffer, memory, 0)?;
            self.range(memory, SIZE);
            // The buffer keeps the memory.
            if self.random.once_in(4) {
                self.scene.device.free(memory)?;
            }
        }
        Ok(buffer)
    }

    /// Destroys something and makes something else.
    fn churn(&mut self) {
        let at = self.random.below(self.buffers.len() as u64) as usize;
        // Gone already when it was picked before and no new one took its place.
        let _ = self.scene.device.destroy_buffer(self.buffers[at]);
        if !self.random.once_in(8) {
            self.buffers[at] = self.buffer().unwrap();
        }
        let device = &self.scene.device;
        let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
        let layout = device.create_set_layout(vec![binding]).unwrap();
        let pool = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 1 }).unwrap();
        let set = device.allocate_sets(pool, &[layout]).unwrap()[0];
        let buffer = self.random.pick(&self.buffers);
        let values = [Value::Buffer { buffer, range: Range::new(0, 16 * (1 + self.random.below(4))) }];
        let _ = device.write_sets(&[Write { set, binding: 0, element: 0, values: &values }]);
        // Its memory goes with the last list that names it.
        if self.random.once_in(4) {
            device.destroy_pool(pool).unwrap();
        }
        let at = self.random.below(self.sets.len() as u64) as usize;
        self.sets[at] = set;
    }

    fn id<T>(&mut self, things: &[Id<T>]) -> Id<T> {
        match self.random.below(128) {
            0 => Id::from_bits(self.random.next()),
            1 => Id::from_bits(self.random.pick(things).to_bits() + (1 << 32)),
            _ => self.random.pick(things),
        }
    }

    fn push(&mut self, buffer: &mut CommandBuffer<Spy>, inside: &mut bool) {
        let device_layout = self.scene.layout;
        let area = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        // A command in the wrong place now and then.
        let wrong = self.random.once_in(64);
        if !*inside && self.random.below(3) != 0 && !wrong {
            let views = self.views.clone();
            let colors = [Attachment { view: self.id(&views), load: Load::Load, store: true }];
            let area = Rect { width: self.random.small(u64::from(WIDTH)), ..area };
            self.scene.device.push(buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
            *inside = true;
            return;
        }
        let buffers = self.buffers.clone();
        let sets = self.sets.clone();
        let choice = if *inside != wrong { self.random.below(12) } else { 12 + self.random.below(4) };
        let mut data = [0; 128];
        data.iter_mut().for_each(|byte| *byte = self.random.next() as u8);
        let bound = [(Some(self.id(&buffers)), self.random.or_any(self.random.0 % 64 * 16))];
        let set = [self.id(&sets)];
        let offsets = [self.random.small(self.random.0 % 8 * 16)];
        let pipelines = self.scene.pipelines;
        let command = match choice {
            0 => Cmd::BindPipeline(self.id(&pipelines)),
            1 => Cmd::BindVertex { first: self.random.small(0), buffers: &bound },
            2 => Cmd::BindIndex {
                buffer: self.id(&buffers),
                offset: self.random.or_any(self.random.0 % 64 * 4),
                wide: self.random.once_in(2),
            },
            3 => Cmd::BindSets {
                layout: device_layout,
                first: self.random.small(0),
                sets: &set,
                dynamic_offsets: &offsets,
            },
            4 => Cmd::Push {
                layout: device_layout,
                offset: self.random.small(self.random.0 % 16 * 4),
                data: &data[..self.random.below(17) as usize * 4],
            },
            5 => Cmd::SetViewport(Viewport {
                width: f32::from_bits(self.random.small(u64::from(64f32.to_bits()))),
                height: -64.0,
                far: 1.0,
                ..Viewport::default()
            }),
            6 => Cmd::SetScissor(Rect { width: self.random.small(64), height: 64, ..Rect::default() }),
            7 | 8 => Cmd::Draw {
                vertices: self.random.small(3),
                instances: self.random.small(1),
                first_vertex: self.random.small(0),
                first_instance: self.random.small(0),
            },
            9 | 10 => Cmd::DrawIndexed {
                indices: self.random.small(3),
                instances: 1,
                first_index: self.random.small(self.random.0 % 64),
                vertex_offset: self.random.next() as i32,
                first_instance: 0,
            },
            11 => {
                *inside = false;
                Cmd::EndRendering
            }
            12 => Cmd::CopyBuffer {
                from: self.id(&buffers),
                from_offset: self.random.or_any(self.random.0 % 128),
                to: self.id(&buffers),
                to_offset: self.random.or_any(2048),
                size: self.random.or_any(1 + self.random.0 % 512),
            },
            13 | 14 => {
                let copy = Rows { offset: self.random.or_any(0), row_length: self.random.small(0) };
                let area = Rect { width: self.random.small(16), height: self.random.small(16), ..Rect::default() };
                let (image, buffer_id) = (self.scene.image, self.id(&buffers));
                if choice == 13 {
                    Cmd::CopyImageToBuffer { image, part: area.into(), buffer: buffer_id, copy }
                } else {
                    Cmd::CopyBufferToImage { buffer: buffer_id, copy, image, part: area.into() }
                }
            }
            _ => Cmd::Barrier,
        };
        self.scene.device.push(buffer, command);
    }

    /// Every address lies in memory that is, and all but the roots in one buffer's range.
    fn check(&self, what: &str) -> usize {
        let gpu = self.scene.device.gpu();
        let (named, roots) = (gpu.take_named(), gpu.take_roots());
        for &(address, length) in &named {
            let within = |&(start, size): &(u64, u64)| address >= start && address + length <= start + size;
            let buffer = self.ranges.iter().any(within);
            assert!(buffer && gpu.alive(address, length), "{what}: {address:#x} and {length} bytes");
        }
        for &root in &roots {
            assert!(gpu.alive(root, 1), "{what}: a root at {root:#x}");
        }
        named.len() + roots.len()
    }
}

#[test]
fn random_command_buffers_never_reach_outside() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let views = vec![scene.view];
    let sets = vec![scene.set; 4];
    let random = Random(0x9e37_79b9_7f4a_7c15);
    let mut world = World { scene, random, buffers: Vec::new(), sets, views, ranges: Vec::new() };
    let memories = [
        (world.scene.vertices_memory, 65536),
        (world.scene.uniforms_memory, 131_072),
        (world.scene.picture_memory, u64::from(WIDTH * HEIGHT * 4)),
    ];
    for (memory, size) in memories {
        world.range(memory, size);
    }
    for _ in 0..16 {
        let buffer = world.buffer().unwrap();
        world.buffers.push(buffer);
    }
    let (mut ended, mut named) = (0, 0);
    for number in 0..10_000 {
        if number % 8 == 0 {
            world.churn();
        }
        let mut buffer = CommandBuffer::default();
        world.scene.device.begin(&mut buffer, false).unwrap();
        let mut inside = false;
        // A good start, so that many draws are reached.
        if !world.random.once_in(4) {
            let area = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };
            let colors = [Attachment { view: world.scene.view, load: Load::Load, store: true }];
            let device = &world.scene.device;
            device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
            device.push(&mut buffer, Cmd::BindPipeline(world.scene.pipelines[0]));
            let vertices = [(Some(world.scene.vertices), 0)];
            device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &vertices });
            let sets = [world.scene.set];
            let layout = world.scene.layout;
            device.push(&mut buffer, Cmd::BindSets { layout, first: 0, sets: &sets, dynamic_offsets: &[0] });
            inside = true;
        }
        for _ in 0..world.random.below(24) {
            world.push(&mut buffer, &mut inside);
        }
        if inside {
            world.scene.device.push(&mut buffer, Cmd::EndRendering);
        }
        if world.scene.device.end(&mut buffer).is_err() {
            continue;
        }
        ended += 1;
        named += world.check("at the end of recording");
        // What the list names stays, whatever the guest destroys now.
        world.churn();
        for _ in 0..2 {
            let submit = Submit { waits: &[], commands: vec![&mut buffer], signals: &[] };
            world.scene.device.submit(vec![submit], None).unwrap();
        }
        named += world.check("at the second submit");
    }
    // Or the test tries too little.
    assert!(ended > 1000 && named > 3000, "{ended} recorded, {named} addresses");
}
