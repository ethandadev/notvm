//! The bench's frame (`tools/vkbench`), made through the core on any GPU.
// Not every test uses all of it.
#![allow(dead_code)]

use notvm_msl::{reference, Msl, Options, Stage};
use notvm_mtl::Gpu;
use notvm_vk::descriptor::Set;
use notvm_vk::objects::{Buffer, Image, PipelineLayout, View};
use notvm_vk::pipeline::Pipeline;
use notvm_vk::*;

pub mod spy;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

/// The words of one of `tools/vkbench/shaders`.
pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

/// The bench's shaders as written by hand, for as long as the translator does not know them, and so
/// that what these tests compare does not change when it does.
pub fn by_hand(words: &[u32], options: &Options<'_>) -> std::result::Result<Msl, notvm_msl::Error> {
    let (source, entry) = match options.stage {
        Stage::Vertex => (reference::BENCH_VERTEX, reference::VERTEX_ENTRY),
        _ => (reference::BENCH_FRAGMENT, reference::FRAGMENT_ENTRY),
    };
    let shaders = [bench_vert(), bench_frag(), half_frag()];
    if !shaders.iter().any(|shader| shader == words) {
        return Err(notvm_msl::Error::Unsupported("a shader that no hand wrote".into()));
    }
    Ok(Msl { source: source.into(), entry: entry.into(), sets: 1, push: true, workgroup: [1; 3] })
}

pub fn bench_vert() -> Vec<u32> {
    words(include_bytes!("../../../../tools/vkbench/shaders/bench.vert.spv"))
}

pub fn bench_frag() -> Vec<u32> {
    words(include_bytes!("../../../../tools/vkbench/shaders/bench.frag.spv"))
}

pub fn half_frag() -> Vec<u32> {
    words(include_bytes!("../../../../tools/vkbench/shaders/half.frag.spv"))
}

pub struct Scene<G: Gpu> {
    pub device: Device<G>,
    pub image: Id<Image<G>>,
    pub view: Id<View<G>>,
    pub layout: Id<PipelineLayout<G>>,
    /// The second halves the colour and leaves alpha alone.
    pub pipelines: [Id<Pipeline<G>>; 2],
    /// 64 triangles of three four-part vectors.
    pub vertices: Id<Buffer<G>>,
    pub vertices_memory: Id<objects::Allocation<G>>,
    pub uniforms_memory: Id<objects::Allocation<G>>,
    pub set: Id<Set<G>>,
    /// Where a picture of the image fits, and where the processor sees it.
    pub picture: Id<Buffer<G>>,
    pub picture_memory: Id<objects::Allocation<G>>,
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

/// `fill` puts bytes at the start of an allocation; a real front end does it through a pointer.
pub fn scene<G: Gpu>(gpu: G, fill: impl Fn(usize, &[u8])) -> Result<Scene<G>> {
    let device = Device::new(gpu)?;
    device.translate_by_hand(by_hand);
    let buffer = |size: u64| -> Result<_> {
        let buffer = device.create_buffer(&BufferDesc { size })?;
        let memory = device.allocate(device.buffer_requirements(buffer)?.size)?;
        device.bind_buffer(buffer, memory, 0)?;
        Ok((buffer, memory))
    };
    let desc = ImageDesc { target: true, ..ImageDesc::new(Format::B8G8R8A8Unorm, WIDTH, HEIGHT) };
    let image = device.create_image(&desc)?;
    let memory = device.allocate(device.image_requirements(image)?.size)?;
    device.bind_image(image, memory, 0)?;
    let view = device.create_view(image, &ViewDesc::whole(desc.format))?;

    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
    let set_layout = device.create_set_layout(vec![binding])?;
    let layout = device.create_pipeline_layout(&[set_layout], 64)?;
    let vertex = device.create_shader(&bench_vert())?;
    let full = device.create_shader(&bench_frag())?;
    let half = device.create_shader(&half_frag())?;
    let stage = |shader| StageDesc { shader, entry: "main".into(), specialization: Vec::new() };
    let pipeline = |fragment, write_mask| {
        device.create_pipeline(&PipelineDesc {
            layout,
            vertex: stage(vertex),
            fragment: Some(stage(fragment)),
            bindings: vec![VertexBinding { binding: 0, stride: 16, per_instance: false }],
            attributes: vec![VertexAttribute {
                location: 0,
                binding: 0,
                format: Format::R32G32B32A32Sfloat,
                offset: 0,
            }],
            topology: Topology::Triangles,
            cull: Cull::None,
            front_counter_clockwise: true,
            colors: vec![ColorTarget { format: desc.format, write_mask, blend: None }],
            depth: None,
            blend_color: None,
            viewport: Some(Viewport { width: WIDTH as f32, height: HEIGHT as f32, far: 1.0, ..Viewport::default() }),
            scissor: Some(Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT }),
        })
    };
    let pipelines = [pipeline(full, 15)?, pipeline(half, 7)?];

    let (vertices, vertices_memory) = buffer(65536)?;
    let triangle = [-0.1, -0.1, 0.0, 1.0, 0.1, -0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0];
    fill(device.map(vertices_memory)?.0, &floats([triangle; 64].concat()));
    let (uniforms, uniforms_memory) = buffer(131072)?;
    fill(device.map(uniforms_memory)?.0, &floats([0.5; 1024]));
    let pool = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 1 })?;
    let set = device.allocate_sets(pool, &[set_layout])?[0];
    let values = [Value::Buffer { buffer: uniforms, range: Range::new(0, 16) }];
    device.write_sets(&[Write { set, binding: 0, element: 0, values: &values }])?;
    let (picture, picture_memory) = buffer(u64::from(WIDTH * HEIGHT * 4))?;
    Ok(Scene {
        device,
        image,
        view,
        layout,
        pipelines,
        vertices,
        vertices_memory,
        uniforms_memory,
        set,
        picture,
        picture_memory,
    })
}

impl<G: Gpu> Scene<G> {
    /// The bench's heavy frame: at every draw another vertex buffer offset, dynamic offset and
    /// matrix, and every ten draws another pipeline. Then a copy of the picture.
    pub fn record(&self, draws: u32) -> Result<CommandBuffer<G>> {
        let mut buffer = CommandBuffer::default();
        self.device.begin(&mut buffer, false)?;
        let mut push = |command: Cmd<'_, G>| self.device.push(&mut buffer, command);
        let area = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        let colors = [Attachment { view: self.view, load: Load::Clear([0.0; 4]), store: true }];
        push(Cmd::BeginRendering { area, colors: &colors, depth: None });
        for i in 0..draws {
            if i % 10 == 0 {
                push(Cmd::BindPipeline(self.pipelines[((i / 10) & 1) as usize]));
            }
            push(Cmd::BindVertex { first: 0, buffers: &[(Some(self.vertices), u64::from(i & 15) * 48)] });
            let dynamic_offsets = &[(i & 255) * 16];
            push(Cmd::BindSets { layout: self.layout, first: 0, sets: &[self.set], dynamic_offsets });
            let x = i as f32 * 1e-4;
            let matrix = [0.1, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 0.0, 0.0, 1.0];
            push(Cmd::Push { layout: self.layout, offset: 0, data: &floats(matrix) });
            push(Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 });
        }
        push(Cmd::EndRendering);
        push(Cmd::Barrier);
        let copy = Rows { offset: 0, row_length: 0 };
        push(Cmd::CopyImageToBuffer { image: self.image, part: area.into(), buffer: self.picture, copy });
        self.device.end(&mut buffer)?;
        Ok(buffer)
    }
}
