//! Random commands over images, views, samplers, sets that name them and attachments, while they
//! come and go. Nothing panics, the GPU is never asked for what it would refuse, and every
//! texture and sampler it is given still is.

use notvm_mtl::fake::Call;
use notvm_vk::descriptor::Set;
use notvm_vk::objects::{Image, PipelineLayout, Sampler, View};
use notvm_vk::pipeline::Pipeline;
use notvm_vk::*;

use super::common::spy::Spy;
use super::common::{bench_frag, bench_vert, by_hand};
use super::Random;

const ROOT: u32 = 64;

/// What the fake says of a call that the core should not have made.
const REFUSALS: [&str; 6] = [
    "area of a texture",
    "rows of a picture",
    "order of a frame's calls",
    "drawing to a texture that is no target",
    "range of a heap",
    "buffer index",
];

struct World {
    device: Device<Spy>,
    random: Random,
    images: Vec<Id<Image<Spy>>>,
    /// Ids of destroyed objects stay in the lists, to be named again.
    views: Vec<Id<View<Spy>>>,
    samplers: Vec<Id<Sampler<Spy>>>,
    sets: Vec<Id<Set<Spy>>>,
    layout: Id<PipelineLayout<Spy>>,
    set_layout: Id<std::sync::Arc<notvm_msl::SetLayout>>,
    /// Without depth and with D16 and D32.
    pipelines: Vec<Id<Pipeline<Spy>>>,
    seen: usize,
}

const FORMATS: [Format; 6] = [
    Format::R8G8B8A8Unorm,
    Format::R8G8B8A8Srgb,
    Format::B8G8R8A8Unorm,
    Format::R32Sfloat,
    Format::D16Unorm,
    Format::D32Sfloat,
];

impl World {
    fn new() -> Self {
        let device = Device::new(Spy::new()).unwrap();
        device.translate_by_hand(by_hand);
        use DescriptorKind::*;
        let binding = |number, kind| Binding { number, kind, count: 1 };
        let set_layout = device
            .create_set_layout(vec![
                binding(0, UniformBuffer),
                binding(1, CombinedImageSampler),
                binding(2, SampledImage),
                binding(3, DescriptorKind::Sampler),
            ])
            .unwrap();
        let layout = device.create_pipeline_layout(&[set_layout], ROOT).unwrap();
        let shader = |words: Vec<u32>| StageDesc {
            shader: device.create_shader(&words).unwrap(),
            entry: "main".into(),
            specialization: Vec::new(),
        };
        let (vertex, fragment) = (shader(bench_vert()), shader(bench_frag()));
        let pipelines = [None, Some(Format::D16Unorm), Some(Format::D32Sfloat)].map(|depth| {
            let blend = BlendPart { op: BlendOp::Add, source: Factor::BlendColor, destination: Factor::Zero };
            device
                .create_pipeline(&PipelineDesc {
                    layout,
                    vertex: vertex.clone(),
                    fragment: Some(fragment.clone()),
                    bindings: Vec::new(),
                    attributes: Vec::new(),
                    topology: Topology::Triangles,
                    cull: Cull::None,
                    front_counter_clockwise: true,
                    colors: vec![ColorTarget {
                        format: Format::R8G8B8A8Unorm,
                        write_mask: 15,
                        blend: Some(Blend { color: blend, alpha: blend }),
                    }],
                    depth: depth
                        .map(|format| DepthTarget { format, test: DepthDesc { compare: Compare::Less, write: true } }),
                    blend_color: None,
                    viewport: Some(Viewport { width: 16.0, height: 16.0, far: 1.0, ..Viewport::default() }),
                    scissor: Some(Rect { x: 0, y: 0, width: 16, height: 16 }),
                })
                .unwrap()
        });
        let mut world = Self {
            device,
            random: Random(0x1234_5678_9abc_def1),
            images: Vec::new(),
            views: Vec::new(),
            samplers: Vec::new(),
            sets: Vec::new(),
            layout,
            set_layout,
            pipelines: pipelines.to_vec(),
            seen: 0,
        };
        // Some that are sure to fit, then random ones.
        for format in [Format::R8G8B8A8Unorm, Format::D16Unorm, Format::D32Sfloat] {
            let desc = ImageDesc { target: true, ..ImageDesc::new(format, 16, 16) };
            let image = world.bound(&desc).unwrap();
            world.images.push(image);
            world.views.push(world.device.create_view(image, &ViewDesc::whole(format)).unwrap());
        }
        while world.images.len() < 24 {
            if let Some(image) = world.image() {
                world.images.push(image);
            }
        }
        while world.views.len() < 32 {
            if let Some(view) = world.view() {
                world.views.push(view);
            }
        }
        while world.samplers.len() < 4 {
            if let Some(sampler) = world.sampler() {
                world.samplers.push(sampler);
            }
        }
        for _ in 0..6 {
            let set = world.set();
            world.sets.push(set);
        }
        world
    }

    fn bound(&mut self, desc: &ImageDesc) -> Result<Id<Image<Spy>>> {
        let image = self.device.create_image(desc)?;
        let size = self.device.image_requirements(image)?.size;
        let memory = self.device.allocate(size)?;
        self.device.bind_image(image, memory, 0)?;
        // The image keeps the memory.
        if self.random.once_in(2) {
            self.device.free(memory)?;
        }
        Ok(image)
    }

    fn image(&mut self) -> Option<Id<Image<Spy>>> {
        let format = self.random.pick(&FORMATS);
        let side = self.random.pick(&[4, 16, 16, 16]);
        let desc = ImageDesc {
            format,
            width: self.random.small(side),
            height: self.random.small(side),
            target: self.random.below(4) != 0,
            sampled: !format.is_depth() && self.random.below(4) != 0,
            levels: self.random.small(1 + self.random.0 % 3),
            layers: self.random.small(1 + self.random.0 % 7),
            linear: self.random.once_in(8),
            mutable: self.random.once_in(2),
        };
        // Refused descriptions are part of what is tried; huge ones would only be slow.
        if desc.width > 64 || desc.height > 64 || (desc.layers > 16 && desc.layers <= 2048) {
            return None;
        }
        self.bound(&desc).ok()
    }

    fn view(&mut self) -> Option<Id<View<Spy>>> {
        let image = self.id(&self.images.clone());
        let part = |random: &mut Random| random.once_in(2).then(|| random.small(1));
        let first = |random: &mut Random| if random.once_in(3) { random.small(1) } else { 0 };
        let swizzle = if self.random.once_in(4) { [Swizzle::One; 4] } else { Swizzle::IDENTITY };
        let desc = ViewDesc {
            format: self.random.pick(&FORMATS),
            shape: self.random.pick(&[Shape::Flat, Shape::Flat, Shape::FlatArray, Shape::Cube, Shape::CubeArray]),
            first_level: first(&mut self.random),
            levels: part(&mut self.random),
            first_layer: first(&mut self.random),
            layers: part(&mut self.random),
            swizzle,
        };
        self.device.create_view(image, &desc).ok()
    }

    fn sampler(&mut self) -> Option<Id<Sampler<Spy>>> {
        let filter = [Filter::Nearest, Filter::Linear];
        let desc = SamplerDesc {
            min: self.random.pick(&filter),
            mag: self.random.pick(&filter),
            mip: self.random.once_in(2).then(|| self.random.pick(&filter)),
            address: [self.random.pick(&[Address::Repeat, Address::ClampToEdge]); 3],
            border: Border::OpaqueBlack,
            min_lod: f32::from_bits(self.random.small(0)),
            max_lod: f32::from_bits(self.random.small(u64::from(4f32.to_bits()))),
            anisotropy: self.random.small(1) as u8,
            compare: None,
            normalized: !self.random.once_in(4),
        };
        self.device.create_sampler(&desc).ok()
    }

    /// A set, with some of its descriptors written and some with what does not fit.
    fn set(&mut self) -> Id<Set<Spy>> {
        let pool = self.device.create_pool(&PoolDesc { max_sets: 1, descriptors: 4 }).unwrap();
        let set = self.device.allocate_sets(pool, &[self.set_layout]).unwrap()[0];
        let buffer = self.device.create_buffer(&BufferDesc { size: 64 }).unwrap();
        let memory = self.device.allocate(64).unwrap();
        self.device.bind_buffer(buffer, memory, 0).unwrap();
        for binding in 0..4 {
            if self.random.once_in(3) {
                continue;
            }
            let view = self.id(&self.views.clone());
            let sampler = self.id(&self.samplers.clone());
            let fitting = if self.random.once_in(8) { self.random.below(4) as u32 } else { binding };
            let value = match fitting {
                0 => Value::Buffer { buffer, range: Range::from(0) },
                1 => Value::ImageAndSampler { view, sampler },
                2 => Value::Image { view },
                _ => Value::Sampler { sampler },
            };
            let _ = self.device.write_sets(&[Write { set, binding, element: 0, values: &[value] }]);
        }
        set
    }

    fn id<T>(&mut self, things: &[Id<T>]) -> Id<T> {
        match self.random.below(64) {
            0 => Id::from_bits(self.random.next()),
            1 => Id::from_bits(self.random.pick(things).to_bits() + (1 << 32)),
            _ => self.random.pick(things),
        }
    }

    /// Destroys something and makes something else.
    fn churn(&mut self) {
        let at = self.random.below(self.images.len() as u64) as usize;
        // The first three stay, so that there is something to draw to.
        if at >= 3 {
            let _ = self.device.destroy_image(self.images[at]);
            if let Some(image) = self.image() {
                self.images[at] = image;
            }
        }
        let at = 3 + self.random.below(self.views.len() as u64 - 3) as usize;
        let _ = self.device.destroy_view(self.views[at]);
        for _ in 0..4 {
            if let Some(view) = self.view() {
                self.views[at] = view;
                break;
            }
        }
        let at = self.random.below(self.samplers.len() as u64) as usize;
        let _ = self.device.destroy_sampler(self.samplers[at]);
        if let Some(sampler) = self.sampler() {
            self.samplers[at] = sampler;
        }
        let at = self.random.below(self.sets.len() as u64) as usize;
        self.sets[at] = self.set();
    }

    fn part(&mut self) -> Part {
        let level = if self.random.once_in(3) { self.random.small(1) } else { 0 };
        let layer = if self.random.once_in(3) { self.random.small(1) } else { 0 };
        let side = self.random.pick(&[1u64, 2, 4, 16]);
        let at = if self.random.once_in(3) { 1 } else { 0 };
        let area = Rect {
            x: self.random.small(at),
            y: self.random.small(0),
            width: self.random.small(side),
            height: self.random.small(side),
        };
        Part { level, layer, area }
    }

    fn push(&mut self, buffer: &mut CommandBuffer<Spy>, inside: &mut bool, pictures: Id<buffers::Buffer>) {
        let area = Rect { x: 0, y: 0, width: 16, height: 16 };
        let views = self.views.clone();
        let images = self.images.clone();
        let layout = self.layout;
        let wrong = self.random.once_in(64);
        if !*inside && self.random.below(3) != 0 && !wrong {
            // Mostly one that fits the pipelines.
            let color = if self.random.once_in(2) { views[0] } else { self.id(&views) };
            let colors = [Attachment { view: color, load: Load::Clear([0.0; 4]), store: true }];
            let deep = if self.random.once_in(2) { views[1 + self.random.below(2) as usize] } else { self.id(&views) };
            let depth = self.random.once_in(2).then_some(DepthAttachment {
                view: deep,
                load: DepthLoad::Clear(if self.random.once_in(16) { f32::NAN } else { 1.0 }),
                store: self.random.once_in(2),
            });
            let colors: &[_] = if self.random.once_in(8) { &[] } else { &colors };
            self.device.push(buffer, Cmd::BeginRendering { area, colors, depth });
            *inside = true;
            return;
        }
        let choice = if *inside != wrong { self.random.below(8) } else { 8 + self.random.below(6) };
        let sets = [self.id(&self.sets.clone())];
        let data = [1; ROOT as usize];
        let color = [f32::from_bits(self.random.next() as u32); 4];
        let pipelines = self.pipelines.clone();
        let command = match choice {
            0 => Cmd::BindPipeline(self.id(&pipelines)),
            1 => Cmd::BindSets { layout, first: 0, sets: &sets, dynamic_offsets: &[] },
            2 => Cmd::Push { layout, offset: 0, data: &data },
            3 => Cmd::SetBlendColor(color),
            4..=6 => Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 },
            7 => {
                *inside = false;
                Cmd::EndRendering
            }
            8 => Cmd::ClearImage { image: self.id(&images), color },
            9 => {
                let from_part = self.part();
                let mut to_part = self.part();
                if !self.random.once_in(8) {
                    (to_part.area.width, to_part.area.height) = (from_part.area.width, from_part.area.height);
                }
                Cmd::CopyImage { from: self.id(&images), from_part, to: self.id(&images), to_part }
            }
            10 | 11 => {
                let copy = Rows { offset: self.random.or_any(0), row_length: self.random.small(0) };
                let (image, part) = (self.id(&images), self.part());
                if choice == 10 {
                    Cmd::CopyImageToBuffer { image, part, buffer: pictures, copy }
                } else {
                    Cmd::CopyBufferToImage { buffer: pictures, copy, image, part }
                }
            }
            _ => Cmd::Barrier,
        };
        self.device.push(buffer, command);
    }

    /// Every texture that calls since the last check name, and every texture and sampler in the
    /// sets that their roots lead to, still is.
    fn check(&mut self, what: &str) -> usize {
        let gpu = self.device.gpu();
        let log = gpu.log();
        let mut named = 0;
        let mut texture = |id: u64| {
            assert!(gpu.living(id), "{what}: texture {id}");
            named += 1;
        };
        for call in &log[self.seen..] {
            match call {
                Call::BeginPass(colors, depth) => {
                    colors.iter().for_each(|color| texture(color.0));
                    depth.iter().for_each(|depth| texture(depth.0));
                }
                Call::CopyTexture { from, to, .. } => {
                    texture(*from);
                    texture(*to);
                }
                Call::CopyTextureToBuffer { from, .. } => texture(*from),
                Call::CopyBufferToTexture { to, .. } => texture(*to),
                _ => {}
            }
        }
        self.seen = log.len();
        let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap());
        for root in gpu.take_roots() {
            let set = word(&gpu.bytes(root, 8));
            let bytes = gpu.bytes(set, 64);
            // Combined, sampled, sampler: a texture, a texture, and the samplers' numbers.
            for at in [16, 24, 32, 56] {
                let id = word(&bytes[at..at + 8]);
                assert!(gpu.living(id), "{what}: descriptor at {at} names {id}");
                named += 1;
            }
        }
        gpu.take_named();
        named
    }
}

mod buffers {
    pub type Buffer = notvm_vk::objects::Buffer<super::Spy>;
}

#[test]
fn random_picture_commands_never_reach_outside() {
    let mut world = World::new();
    let pictures = world.device.create_buffer(&BufferDesc { size: 1 << 16 }).unwrap();
    let memory = world.device.allocate(1 << 16).unwrap();
    world.device.bind_buffer(pictures, memory, 0).unwrap();
    let (mut ended, mut named) = (0, 0);
    for number in 0..10_000 {
        if number % 4 == 0 {
            world.churn();
        }
        let mut buffer = CommandBuffer::default();
        world.device.begin(&mut buffer, false).unwrap();
        let mut inside = false;
        // A good start, so that many draws are reached: without depth, or with one of the two.
        if world.random.once_in(2) {
            let kind = world.random.below(3) as usize;
            let area = Rect { x: 0, y: 0, width: 16, height: 16 };
            let colors = [Attachment { view: world.views[0], load: Load::Load, store: true }];
            let depth =
                (kind > 0).then(|| DepthAttachment { view: world.views[kind], load: DepthLoad::Load, store: true });
            let sets = [world.random.pick(&world.sets)];
            let device = &world.device;
            device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth });
            device.push(&mut buffer, Cmd::BindPipeline(world.pipelines[kind]));
            device
                .push(&mut buffer, Cmd::BindSets { layout: world.layout, first: 0, sets: &sets, dynamic_offsets: &[] });
            device.push(&mut buffer, Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 });
            inside = true;
        }
        for _ in 0..world.random.below(16) {
            world.push(&mut buffer, &mut inside, pictures);
        }
        if inside {
            world.device.push(&mut buffer, Cmd::EndRendering);
        }
        if let Err(error) = world.device.end(&mut buffer) {
            let text = error.to_string();
            assert!(!REFUSALS.iter().any(|refusal| text.ends_with(refusal)), "the core let through: {text}");
            continue;
        }
        ended += 1;
        // What the list names stays, whatever the guest destroys now.
        world.churn();
        let submit = Submit { waits: &[], commands: vec![&mut buffer], signals: &[] };
        // A set it binds may have been written meanwhile.
        if world.device.submit(vec![submit], None).is_ok() {
            named += world.check("at a submit");
        }
    }
    // Or the test tries too little.
    assert!(ended > 1000 && named > 2000, "{ended} recorded, {named} names");
}
