//! Pictures on the real GPU, through the core and the translator: a textured cube with depth, a
//! blended face, a second level, and the copies and clears of images. Every pixel looked at is
//! right by calculation. Without Metal 4 (GitHub's Macs) the tests say so and end.

use notvm_mtl::api::Error as GpuError;
use notvm_mtl::metal::Metal;
use notvm_vk::descriptor::Set;
use notvm_vk::objects::{Allocation, Buffer, Image, PipelineLayout, Sampler, View};
use notvm_vk::pipeline::Pipeline;
use notvm_vk::*;

const SIDE: u32 = 256;
const RGBA: Format = Format::R8G8B8A8Unorm;

/// The words of one of `shaders`.
fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

struct Gpu {
    device: Device<Metal>,
}

fn gpu() -> Option<Gpu> {
    match Metal::new() {
        Ok(metal) => Some(Gpu { device: Device::new(metal).unwrap() }),
        Err(error) => {
            assert_eq!(error, GpuError::NoDevice);
            eprintln!("no GPU with Metal 4 here: nothing tested");
            None
        }
    }
}

impl Gpu {
    fn buffer(&self, bytes: &[u8], size: u64) -> (Id<Buffer<Metal>>, Id<Allocation<Metal>>) {
        let device = &self.device;
        let buffer = device.create_buffer(&BufferDesc { size: size.max(bytes.len() as u64) }).unwrap();
        let memory = device.allocate(device.buffer_requirements(buffer).unwrap().size).unwrap();
        device.bind_buffer(buffer, memory, 0).unwrap();
        device.write_memory(memory, 0, bytes).unwrap();
        (buffer, memory)
    }

    fn image(&self, desc: &ImageDesc) -> (Id<Image<Metal>>, Id<Allocation<Metal>>) {
        let device = &self.device;
        let image = device.create_image(desc).unwrap();
        let memory = device.allocate(device.image_requirements(image).unwrap().size).unwrap();
        device.bind_image(image, memory, 0).unwrap();
        (image, memory)
    }

    fn run<'a>(&self, commands: impl IntoIterator<Item = Cmd<'a, Metal>>) {
        let device = &self.device;
        let mut buffer = CommandBuffer::default();
        device.begin(&mut buffer, true).unwrap();
        for command in commands {
            device.push(&mut buffer, command);
        }
        device.end(&mut buffer).unwrap();
        let submit = Submit { waits: &[], commands: vec![&mut buffer], signals: &[] };
        device.submit(vec![submit], None).unwrap();
        device.wait_idle().unwrap();
    }

    fn read(&self, memory: Id<Allocation<Metal>>, offset: u64, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        self.device.read_memory(memory, offset, &mut bytes).unwrap();
        bytes
    }

    fn pipeline(&self, make: &Make, vertex: &[u8], fragment: &[u8]) -> Id<Pipeline<Metal>> {
        let device = &self.device;
        let stage = |bytes: &[u8]| {
            let shader = device.create_shader(&words(bytes)).unwrap();
            StageDesc { shader, entry: "main".into(), specialization: Vec::new() }
        };
        let side = SIDE as f32;
        device
            .create_pipeline(&PipelineDesc {
                layout: make.layout,
                vertex: stage(vertex),
                fragment: Some(stage(fragment)),
                bindings: Vec::new(),
                attributes: Vec::new(),
                topology: Topology::Triangles,
                cull: make.cull,
                front_counter_clockwise: true,
                colors: vec![ColorTarget { format: RGBA, write_mask: 15, blend: make.blend }],
                depth: Some(DepthTarget { format: make.depth, test: make.test }),
                blend_color: None,
                viewport: Some(Viewport { width: side, height: side, far: 1.0, ..Viewport::default() }),
                scissor: Some(Rect { x: 0, y: 0, width: SIDE, height: SIDE }),
            })
            .unwrap()
    }
}

#[derive(Clone, Copy)]
struct Make {
    layout: Id<PipelineLayout<Metal>>,
    depth: Format,
    test: DepthDesc,
    cull: Cull,
    blend: Option<Blend>,
}

fn blend(source: Factor, destination: Factor) -> Option<Blend> {
    let color = BlendPart { op: BlendOp::Add, source, destination };
    let alpha = BlendPart { op: BlendOp::Add, source: Factor::One, destination: Factor::Zero };
    Some(Blend { color, alpha })
}

/// The cube of `cube.vert`: turned by an eighth about the upright axis, seen without perspective.
/// The face at `z = -1` fills the left half of what shows and the face at `x = 1` the right. The
/// faces behind them come later, so that only depth keeps them away.
fn cube() -> Vec<u8> {
    let (cos, sin) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
    let mvp = [
        [0.5 * cos, 0.0, -0.25 * sin, 0.0],
        [0.0, 0.5, 0.0, 0.0],
        [0.5 * sin, 0.0, 0.25 * cos, 0.0],
        [0.0, 0.0, 0.5, 1.0],
    ];
    // A corner, and the steps along the picture's width and height.
    let faces: [[[f32; 3]; 3]; 6] = [
        [[-1.0, -1.0, -1.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        [[1.0, -1.0, -1.0], [0.0, 0.0, 2.0], [0.0, 2.0, 0.0]],
        [[1.0, -1.0, 1.0], [-2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        [[-1.0, -1.0, 1.0], [0.0, 0.0, -2.0], [0.0, 2.0, 0.0]],
        [[-1.0, -1.0, -1.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
        [[-1.0, 1.0, -1.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
    ];
    let (mut positions, mut coordinates) = (Vec::new(), Vec::new());
    for [corner, right, down] in faces {
        for [u, v] in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0f32]] {
            positions.extend((0..3).map(|i| corner[i] + u * right[i] + v * down[i]));
            positions.push(1.0);
            coordinates.extend([u, v, 0.0, 0.0]);
        }
    }
    let mut all = mvp.concat();
    all.extend(positions);
    all.extend(coordinates);
    floats(&all)
}

/// What `quad.vert` and the fragment shaders beside it are told: the rectangle in pixels.
fn quad(rect: [u32; 4], color: [f32; 4], depth: f32, level: f32) -> [u8; 40] {
    let clip = rect.map(|pixel| pixel as f32 / SIDE as f32 * 2.0 - 1.0);
    let mut values = clip.to_vec();
    values.extend(color);
    values.extend([depth, level]);
    floats(&values).try_into().unwrap()
}

/// The texels of the first level: red counts them.
fn texel(x: u32, y: u32) -> u8 {
    (16 * (y * 4 + x) + 8) as u8
}

/// The pixel of an RGBA picture.
fn at(picture: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIDE + x) * 4) as usize;
    picture[at..at + 4].try_into().unwrap()
}

fn is(picture: &[u8], x: u32, y: u32, want: [u8; 4], what: &str) {
    let got = at(picture, x, y);
    assert!(got.iter().zip(want).all(|(&got, want)| got.abs_diff(want) <= 1), "{what} at {x}, {y}: {got:?} {want:?}");
}

/// A texture of 4 by 4 pixels with a second level of 2 by 2, filled from `staging`.
fn texture_commands(gpu: &Gpu) -> (Id<Image<Metal>>, Id<Buffer<Metal>>) {
    let desc = ImageDesc { sampled: true, levels: 2, mutable: true, ..ImageDesc::new(RGBA, 4, 4) };
    let (image, _) = gpu.image(&desc);
    let mut bytes = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            bytes.extend([texel(x, y), 0, 0, 255]);
        }
    }
    for red in [200, 210, 220, 230] {
        bytes.extend([red, 7, 9, 255]);
    }
    let (staging, _) = gpu.buffer(&bytes, 0);
    (image, staging)
}

fn upload(image: Id<Image<Metal>>, staging: Id<Buffer<Metal>>) -> [Cmd<'static, Metal>; 3] {
    let level = |level, side, offset| Cmd::CopyBufferToImage {
        buffer: staging,
        copy: Rows { offset, row_length: 0 },
        image,
        part: Part { level, layer: 0, area: Rect { x: 0, y: 0, width: side, height: side } },
    };
    [level(0, 4, 0), level(1, 2, 64), Cmd::Barrier]
}

fn sampler(gpu: &Gpu) -> Id<Sampler<Metal>> {
    gpu.device
        .create_sampler(&SamplerDesc {
            min: Filter::Nearest,
            mag: Filter::Nearest,
            mip: Some(Filter::Nearest),
            address: [Address::ClampToEdge; 3],
            border: Border::TransparentBlack,
            min_lod: 0.0,
            max_lod: 1000.0,
            anisotropy: 1,
            compare: None,
            normalized: true,
        })
        .unwrap()
}

/// The layout of every pipeline here, and sets of it.
struct Sets {
    layout: Id<PipelineLayout<Metal>>,
    sets: Vec<Id<Set<Metal>>>,
}

fn sets(gpu: &Gpu, count: u32) -> Sets {
    use DescriptorKind::*;
    let binding = |number, kind| Binding { number, kind, count: 1 };
    let bindings = vec![
        binding(0, UniformBuffer),
        binding(1, CombinedImageSampler),
        binding(2, SampledImage),
        binding(3, DescriptorKind::Sampler),
    ];
    let set_layout = gpu.device.create_set_layout(bindings).unwrap();
    let layout = gpu.device.create_pipeline_layout(&[set_layout], 40).unwrap();
    let pool = gpu.device.create_pool(&PoolDesc { max_sets: count, descriptors: 4 * count }).unwrap();
    let sets = gpu.device.allocate_sets(pool, &vec![set_layout; count as usize]).unwrap();
    Sets { layout, sets }
}

fn write(gpu: &Gpu, set: Id<Set<Metal>>, binding: u32, value: Value<Metal>) {
    gpu.device.write_sets(&[Write { set, binding, element: 0, values: &[value] }]).unwrap();
}

fn view(gpu: &Gpu, image: Id<Image<Metal>>, desc: ViewDesc) -> Id<View<Metal>> {
    gpu.device.create_view(image, &desc).unwrap()
}

#[test]
fn a_textured_cube_with_depth_a_blended_face_and_a_second_level() {
    let Some(gpu) = gpu() else { return };
    // vkcube's depth format and the other one.
    for depth in [Format::D16Unorm, Format::D32Sfloat] {
        scene(&gpu, depth);
    }
}

fn scene(gpu: &Gpu, depth: Format) {
    let target = ImageDesc { target: true, ..ImageDesc::new(RGBA, SIDE, SIDE) };
    let (color, _) = gpu.image(&target);
    let color_view = view(gpu, color, ViewDesc::whole(RGBA));
    let (deep, _) = gpu.image(&ImageDesc { format: depth, ..target });
    let depth_view = view(gpu, deep, ViewDesc::whole(depth));
    let (picture, picture_memory) = gpu.buffer(&[], u64::from(SIDE * SIDE * 4));

    let (texture, staging) = texture_commands(gpu);
    let whole = ViewDesc { levels: None, ..ViewDesc::whole(RGBA) };
    let all = view(gpu, texture, whole);
    let zero = Swizzle::Zero;
    let green = view(gpu, texture, ViewDesc { swizzle: [zero, Swizzle::Red, zero, Swizzle::One], ..whole });
    let srgb = view(gpu, texture, ViewDesc { format: Format::R8G8B8A8Srgb, ..whole });
    let nearest = sampler(gpu);

    let Sets { layout, sets } = sets(gpu, 3);
    let (uniforms, _) = gpu.buffer(&cube(), 0);
    for (set, shown) in sets.iter().zip([all, green, srgb]) {
        let set = *set;
        write(gpu, set, 0, Value::Buffer { buffer: uniforms, range: Range::from(0) });
        write(gpu, set, 1, Value::ImageAndSampler { view: all, sampler: nearest });
        write(gpu, set, 2, Value::Image { view: shown });
        write(gpu, set, 3, Value::Sampler { sampler: nearest });
    }

    let less = DepthDesc { compare: Compare::Less, write: true };
    let test_only = DepthDesc { write: false, ..less };
    let plain = Make { layout, depth, test: less, cull: Cull::None, blend: None };
    let cube_vert: &[u8] = include_bytes!("shaders/cube_vert.spv");
    let quad_vert: &[u8] = include_bytes!("shaders/quad_vert.spv");
    let flat_frag: &[u8] = include_bytes!("shaders/flat_frag.spv");
    let solid = gpu.pipeline(&plain, cube_vert, include_bytes!("shaders/cube_frag.spv"));
    let tested = Make { test: test_only, ..plain };
    let flat = gpu.pipeline(&tested, quad_vert, flat_frag);
    let blended = Make { blend: blend(Factor::SourceAlpha, Factor::OneMinusSourceAlpha), ..tested };
    let blended = gpu.pipeline(&blended, quad_vert, flat_frag);
    let constant = Make { blend: blend(Factor::BlendColor, Factor::Zero), ..tested };
    let constant = gpu.pipeline(&constant, quad_vert, flat_frag);
    let leveled = gpu.pipeline(&tested, quad_vert, include_bytes!("shaders/level_frag.spv"));
    let culled = gpu.pipeline(&Make { cull: Cull::Back, ..tested }, quad_vert, flat_frag);

    let white = [1.0; 4];
    let magenta = quad([0, 170, 256, 240], [1.0, 0.0, 1.0, 1.0], 0.95, 0.0);
    let half_blue = quad([150, 80, 200, 120], [0.0, 0.0, 1.0, 0.5], 0.05, 0.0);
    let by_constant = quad([0, 0, 32, 32], white, 0.05, 0.0);
    let second = quad([224, 0, 256, 32], white, 0.05, 1.0);
    let swizzled = quad([224, 32, 256, 64], white, 0.05, 1.0);
    let decoded = quad([224, 224, 256, 256], white, 0.05, 1.0);
    // Its corners as named are counter-clockwise; turned about, they are clockwise.
    let front = quad([0, 40, 16, 56], white, 0.05, 0.0);
    let back = quad([48, 40, 32, 56], white, 0.05, 0.0);

    let area = Rect { x: 0, y: 0, width: SIDE, height: SIDE };
    let clear = Load::Clear([0.2, 0.4, 0.6, 1.0]);
    let colors = [Attachment { view: color_view, load: clear, store: true }];
    let deep = DepthAttachment { view: depth_view, load: DepthLoad::Clear(1.0), store: false };
    let [own, green_set, srgb_set] = [0, 1, 2].map(|i| &sets[i..=i]);
    let bind = |set| Cmd::BindSets { layout, first: 0, sets: set, dynamic_offsets: &[] };
    let draw = Cmd::Draw { vertices: 6, instances: 1, first_vertex: 0, first_instance: 0 };
    let push = |data| Cmd::Push { layout, offset: 0, data };

    let mut commands = Vec::from(upload(texture, staging));
    commands.extend([
        Cmd::BeginRendering { area, colors: &colors, depth: Some(deep) },
        Cmd::BindPipeline(solid),
        bind(own),
        Cmd::Draw { vertices: 36, instances: 1, first_vertex: 0, first_instance: 0 },
        Cmd::BindPipeline(flat),
        push(&magenta),
        draw,
        Cmd::BindPipeline(blended),
        push(&half_blue),
        draw,
        Cmd::BindPipeline(constant),
        Cmd::SetBlendColor([0.25, 0.5, 0.75, 1.0]),
        push(&by_constant),
        draw,
        Cmd::BindPipeline(leveled),
        push(&second),
        draw,
        bind(green_set),
        push(&swizzled),
        draw,
        bind(srgb_set),
        push(&decoded),
        draw,
        Cmd::BindPipeline(culled),
        push(&front),
        draw,
        push(&back),
        draw,
        Cmd::EndRendering,
        Cmd::Barrier,
        Cmd::CopyImageToBuffer {
            image: color,
            part: area.into(),
            buffer: picture,
            copy: Rows { offset: 0, row_length: 0 },
        },
    ]);
    gpu.run(commands);
    let pixels = gpu.read(picture_memory, 0, (SIDE * SIDE * 4) as usize);
    let pixels = pixels.as_slice();

    let clear = [51, 102, 153, 255];
    is(pixels, 5, 128, clear, "nothing drawn");
    is(pixels, 128, 20, clear, "above the cube");
    // Clip space is (x_r / 2, y / 2, z_r / 4 + 1/2), so a face falls by half as much in z as it
    // goes across in x: the normal that dFdx and dFdy give is (±0.5, 0, 1) made one long. Were
    // dFdy the other way up, blue would be 13 and not 242.
    let (left, right, blue) = (185, 70, 242);
    // The centre of pixel x is at x_r = (x + 0.5 - 128) / 64, and the left face runs from -√2 to 0.
    // Pixel (71, 144) is at u = 0.376 and v = 0.629: texel (1, 2).
    is(pixels, 71, 144, [texel(1, 2), left, blue, 255], "the left face");
    is(pixels, 49, 80, [texel(0, 0), left, blue, 255], "the left face's first texel");
    is(pixels, 117, 176, [texel(3, 3), left, blue, 255], "the left face's last texel");
    // The right face runs from 0 to √2: pixel (162, 150) is at u = 0.381, v = 0.676.
    is(pixels, 162, 150, [texel(1, 2), right, blue, 255], "the right face");
    // Behind the cube: hidden by it, and seen beside and below it.
    is(pixels, 71, 180, [texel(1, 3), left, blue, 255], "the cube before the far rectangle");
    is(pixels, 20, 180, [255, 0, 255, 255], "the far rectangle beside the cube");
    is(pixels, 128, 220, [255, 0, 255, 255], "the far rectangle below the cube");
    // Half blue over the right face: (175, 100) is at u = 0.524, v = 0.285: texel (2, 1).
    let under = [texel(2, 1), right, blue];
    let half = |top: u8, under: u8| ((u16::from(top) + u16::from(under)).div_ceil(2)) as u8;
    is(pixels, 175, 100, [half(0, under[0]), half(0, under[1]), half(255, under[2]), 128], "the blended face");
    is(pixels, 16, 16, [64, 128, 191, 255], "white by the blend constant");
    is(pixels, 232, 8, [200, 7, 9, 255], "the second level's first texel");
    is(pixels, 248, 24, [230, 7, 9, 255], "the second level's last texel");
    is(pixels, 232, 40, [0, 200, 0, 255], "a swizzled view");
    // sRGB 200, 7 and 9 are these as linear numbers.
    is(pixels, 232, 232, [147, 1, 1, 255], "the same memory read as sRGB");
    is(pixels, 8, 48, [255; 4], "a face turned to the viewer");
    is(pixels, 40, 48, clear, "a face turned away");
}

#[test]
fn images_are_cleared_copied_and_read_where_they_lie() {
    let Some(gpu) = gpu() else { return };
    let device = &gpu.device;
    // Rows of 100 pixels are 400 bytes, and lie 512 apart.
    let desc = ImageDesc { target: true, linear: true, ..ImageDesc::new(RGBA, 100, 20) };
    let (linear, linear_memory) = gpu.image(&desc);
    let rows = device.linear_rows(linear).unwrap();
    assert_eq!((rows.offset, rows.bytes_per_row), (0, 512));
    let (many, _) = gpu.image(&ImageDesc { sampled: true, levels: 3, layers: 3, ..ImageDesc::new(RGBA, 16, 16) });
    let (other, _) = gpu.image(&ImageDesc { mutable: true, ..ImageDesc::new(Format::R32Sfloat, 16, 16) });
    let (back, back_memory) = gpu.buffer(&[], 4096);

    let part = |level, layer, x, y, width, height| Part { level, layer, area: Rect { x, y, width, height } };
    let into = |offset| Rows { offset, row_length: 0 };
    gpu.run([
        Cmd::ClearImage { image: many, color: [1.0, 0.0, 0.0, 1.0] },
        Cmd::ClearImage { image: linear, color: [0.0, 1.0, 0.0, 1.0] },
        Cmd::Barrier,
        // A corner of the red level 1 of layer 2 into the green picture.
        Cmd::CopyImage { from: many, from_part: part(1, 2, 0, 0, 4, 4), to: linear, to_part: part(0, 0, 10, 5, 4, 4) },
        // Between formats of one size: the bytes are kept.
        Cmd::CopyImage {
            from: many,
            from_part: part(0, 1, 0, 0, 16, 16),
            to: other,
            to_part: part(0, 0, 0, 0, 16, 16),
        },
        Cmd::Barrier,
        Cmd::CopyImageToBuffer { image: many, part: part(2, 2, 0, 0, 4, 4), buffer: back, copy: into(0) },
        Cmd::CopyImageToBuffer { image: other, part: part(0, 0, 0, 0, 4, 1), buffer: back, copy: into(64) },
    ]);
    let pixel = |x: u64, y: u64| gpu.read(linear_memory, y * 512 + x * 4, 4);
    for (x, y, want) in [(0, 0, [0, 255, 0, 255]), (99, 19, [0, 255, 0, 255]), (9, 5, [0, 255, 0, 255])] {
        assert_eq!(pixel(x, y), want, "{x}, {y}");
    }
    for (x, y) in [(10, 5), (13, 8)] {
        assert_eq!(pixel(x, y), [255, 0, 0, 255], "{x}, {y}");
    }
    assert_eq!(gpu.read(back_memory, 0, 64), [255, 0, 0, 255].repeat(16), "the last level of the last layer");
    assert_eq!(gpu.read(back_memory, 64, 16), [255, 0, 0, 255].repeat(4), "through another format");
}

/// A set whose pictures were never written reads a black pixel, and samplers live on in sets.
#[test]
fn a_descriptor_that_was_not_written_reads_nothing() {
    let Some(gpu) = gpu() else { return };
    let target = ImageDesc { target: true, ..ImageDesc::new(RGBA, SIDE, SIDE) };
    let (color, _) = gpu.image(&target);
    let color_view = view(&gpu, color, ViewDesc::whole(RGBA));
    let (deep, _) = gpu.image(&ImageDesc { format: Format::D16Unorm, ..target });
    let depth_view = view(&gpu, deep, ViewDesc::whole(Format::D16Unorm));
    let (picture, picture_memory) = gpu.buffer(&[], u64::from(SIDE * SIDE * 4));
    let Sets { layout, sets } = sets(&gpu, 1);
    let tested = DepthDesc { compare: Compare::Always, write: false };
    let make = Make { layout, depth: Format::D16Unorm, test: tested, cull: Cull::None, blend: None };
    let quad_vert = include_bytes!("shaders/quad_vert.spv");
    let leveled = gpu.pipeline(&make, quad_vert, include_bytes!("shaders/level_frag.spv"));
    let all = quad([0, 0, SIDE, SIDE], [1.0; 4], 0.5, 0.0);
    let area = Rect { x: 0, y: 0, width: SIDE, height: SIDE };
    let colors = [Attachment { view: color_view, load: Load::Clear([1.0; 4]), store: true }];
    let deep = DepthAttachment { view: depth_view, load: DepthLoad::DontCare, store: false };
    gpu.run([
        Cmd::BeginRendering { area, colors: &colors, depth: Some(deep) },
        Cmd::BindPipeline(leveled),
        Cmd::BindSets { layout, first: 0, sets: &sets, dynamic_offsets: &[] },
        Cmd::Push { layout, offset: 0, data: &all },
        Cmd::Draw { vertices: 6, instances: 1, first_vertex: 0, first_instance: 0 },
        Cmd::EndRendering,
        Cmd::Barrier,
        Cmd::CopyImageToBuffer {
            image: color,
            part: area.into(),
            buffer: picture,
            copy: Rows { offset: 0, row_length: 0 },
        },
    ]);
    assert_eq!(gpu.read(picture_memory, 0, 4), [0; 4]);
}

/// As many samplers as the driver promises can live at once.
#[test]
fn the_samplers_promised_can_be_made() {
    let Some(gpu) = gpu() else { return };
    let mut made = Vec::new();
    for number in 0..caps::MAX_SAMPLERS {
        let desc = SamplerDesc {
            min: Filter::Linear,
            mag: Filter::Linear,
            mip: Some(Filter::Linear),
            address: [Address::Repeat; 3],
            border: Border::OpaqueBlack,
            // Each differs from the others, so that Metal cannot give one for two.
            min_lod: 0.0,
            max_lod: 1.0 + number as f32 / 256.0,
            anisotropy: 1,
            compare: None,
            normalized: true,
        };
        made.push(gpu.device.create_sampler(&desc).unwrap_or_else(|error| panic!("sampler {number}: {error}")));
    }
    let one = SamplerDesc { max_lod: 0.5, ..base() };
    assert_eq!(gpu.device.create_sampler(&one), Err(Error::OutOfMemory));
    gpu.device.destroy_sampler(made[0]).unwrap();
    gpu.device.create_sampler(&one).unwrap();
}

fn base() -> SamplerDesc {
    SamplerDesc {
        min: Filter::Nearest,
        mag: Filter::Nearest,
        mip: None,
        address: [Address::ClampToEdge; 3],
        border: Border::TransparentBlack,
        min_lod: 0.0,
        max_lod: 0.0,
        anisotropy: 1,
        compare: None,
        normalized: true,
    }
}

/// Metal ends the process over what it does not take, so everything the core accepts is tried: each
/// format in each use, linear or not, views of each shape and format, copies and clears.
#[test]
fn everything_the_core_accepts_metal_takes() {
    let Some(gpu) = gpu() else { return };
    let device = &gpu.device;
    // Samplers that count pixels: Vulkan says nothing of the third address mode, Metal does.
    use Address::{ClampToBorder, ClampToEdge, MirrorClampToEdge, MirrorRepeat, Repeat};
    for filter in [Filter::Nearest, Filter::Linear] {
        for two in [[ClampToEdge, ClampToEdge], [ClampToBorder, ClampToBorder], [ClampToEdge, ClampToBorder]] {
            for third in [Repeat, MirrorRepeat, ClampToEdge, MirrorClampToEdge, ClampToBorder] {
                let desc = SamplerDesc {
                    min: filter,
                    mag: filter,
                    address: [two[0], two[1], third],
                    max_lod: 1000.0,
                    normalized: false,
                    ..base()
                };
                device.create_sampler(&desc).unwrap_or_else(|error| panic!("{desc:?}: {error}"));
            }
        }
    }
    let formats: Vec<Format> = Format::ALL.into_iter().filter(|format| format.pixel().is_some()).collect();
    let (buffer, _) = gpu.buffer(&[], 1 << 20);
    for &format in &formats {
        for mutable in [false, true] {
            let depth = format.is_depth();
            let desc = ImageDesc {
                target: true,
                sampled: !depth,
                levels: 4,
                layers: 12,
                mutable,
                ..ImageDesc::new(format, 8, 8)
            };
            let (image, _) = gpu.image(&desc);
            let part = |level: u32, layer| {
                let side = 8 >> level;
                Part { level, layer, area: Rect { x: 0, y: 0, width: side, height: side } }
            };
            let into = Rows { offset: 0, row_length: caps::MAX_ROW_LENGTH };
            let mut commands = vec![
                Cmd::CopyBufferToImage { buffer, copy: Rows { offset: 0, row_length: 0 }, image, part: part(3, 11) },
                Cmd::Barrier,
                Cmd::CopyImageToBuffer { image, part: part(3, 11), buffer, copy: into },
                Cmd::CopyImage { from: image, from_part: part(1, 0), to: image, to_part: part(1, 1) },
            ];
            if !depth {
                commands.push(Cmd::ClearImage { image, color: [0.5; 4] });
            }
            gpu.run(commands);
            for shape in [Shape::Flat, Shape::FlatArray, Shape::Cube, Shape::CubeArray] {
                let layers = match shape {
                    Shape::Flat => 1,
                    Shape::Cube => 6,
                    Shape::CubeArray => 12,
                    Shape::FlatArray => 3,
                };
                let whole = ViewDesc { shape, layers: Some(layers), levels: None, ..ViewDesc::whole(format) };
                for &other in &formats {
                    let size = |format: Format| format.pixel().unwrap().size();
                    let alike = !depth && !other.is_depth() && size(other) == size(format);
                    let srgb = format.pixel().unwrap().differs_in_srgb_only(other.pixel().unwrap());
                    let got = device.create_view(image, &ViewDesc { format: other, ..whole });
                    assert_eq!(got.is_ok(), other == format || alike && (mutable || srgb), "{format:?} {other:?}");
                }
                if !depth {
                    let swizzle = [Swizzle::One, Swizzle::Blue, Swizzle::Zero, Swizzle::Red];
                    device.create_view(image, &ViewDesc { swizzle, ..whole }).unwrap();
                }
            }
        }
        for mutable in [false, true] {
            if format.is_depth() {
                continue;
            }
            let desc =
                ImageDesc { linear: true, sampled: true, target: true, mutable, ..ImageDesc::new(format, 13, 3) };
            let (linear, _) = gpu.image(&desc);
            for &other in &formats {
                let same = other.pixel().unwrap().size() == format.pixel().unwrap().size() && !other.is_depth();
                if same && (mutable || format.pixel().unwrap().differs_in_srgb_only(other.pixel().unwrap())) {
                    view(&gpu, linear, ViewDesc { format: other, ..ViewDesc::whole(format) });
                }
            }
            let swizzle = [Swizzle::Alpha, Swizzle::Blue, Swizzle::Green, Swizzle::Red];
            view(&gpu, linear, ViewDesc { swizzle, ..ViewDesc::whole(format) });
            let view = view(&gpu, linear, ViewDesc::whole(format));
            let area = Rect { x: 0, y: 0, width: 13, height: 3 };
            let colors = [Attachment { view, load: Load::Clear([1.0; 4]), store: true }];
            gpu.run([Cmd::BeginRendering { area, colors: &colors, depth: None }, Cmd::EndRendering]);
        }
    }
}

/// Every blend factor and operation, to every colour format.
#[test]
fn every_blend_of_every_format_is_compiled() {
    let Some(gpu) = gpu() else { return };
    let Sets { layout, .. } = sets(&gpu, 1);
    let quad_vert = gpu.device.create_shader(&words(include_bytes!("shaders/quad_vert.spv"))).unwrap();
    let flat_frag = gpu.device.create_shader(&words(include_bytes!("shaders/flat_frag.spv"))).unwrap();
    let stage = |shader| StageDesc { shader, entry: "main".into(), specialization: Vec::new() };
    use Factor::*;
    let factors = [
        Zero,
        One,
        SourceColor,
        OneMinusSourceColor,
        DestinationColor,
        OneMinusDestinationColor,
        SourceAlpha,
        OneMinusSourceAlpha,
        DestinationAlpha,
        OneMinusDestinationAlpha,
        BlendColor,
        OneMinusBlendColor,
        BlendAlpha,
        OneMinusBlendAlpha,
        SourceAlphaSaturated,
    ];
    let ops = [BlendOp::Add, BlendOp::Subtract, BlendOp::ReverseSubtract, BlendOp::Min, BlendOp::Max];
    for format in Format::ALL.into_iter().filter(|format| format.pixel().is_some() && !format.is_depth()) {
        for (number, &factor) in factors.iter().enumerate() {
            let part = BlendPart { op: ops[number % ops.len()], source: factor, destination: factor };
            let desc = PipelineDesc {
                layout,
                vertex: stage(quad_vert),
                fragment: Some(stage(flat_frag)),
                bindings: Vec::new(),
                attributes: Vec::new(),
                topology: Topology::Triangles,
                cull: Cull::None,
                front_counter_clockwise: true,
                colors: vec![ColorTarget { format, write_mask: 15, blend: Some(Blend { color: part, alpha: part }) }],
                depth: None,
                blend_color: Some([0.5; 4]),
                viewport: None,
                scissor: None,
            };
            let pipeline = gpu.device.create_pipeline(&desc);
            assert!(pipeline.is_ok(), "{format:?} {factor:?}: {pipeline:?}", pipeline = pipeline.map(drop));
        }
    }
}
