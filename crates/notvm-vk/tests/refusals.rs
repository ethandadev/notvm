//! Every wrong id and every range outside its object ends in an error, and never in a command.

mod common;

use common::{Scene, HEIGHT, WIDTH};
use notvm_mtl::fake::Fake;
use notvm_vk::descriptor::Set;
use notvm_vk::objects::{Buffer, PipelineLayout};
use notvm_vk::*;

type Commands<'a> = Vec<Cmd<'a, Fake>>;

fn scene() -> Scene<Fake> {
    common::scene(Fake::new(), |_, _| {}).unwrap()
}

/// What recording these commands comes to.
fn record(scene: &Scene<Fake>, commands: Commands<'_>) -> Result<()> {
    let mut buffer = CommandBuffer::default();
    scene.device.begin(&mut buffer, false)?;
    for command in commands {
        scene.device.push(&mut buffer, command);
    }
    scene.device.end(&mut buffer)
}

const AREA: Rect = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };

fn draw<'a>() -> Cmd<'a, Fake> {
    Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 }
}

fn indexed<'a>(first_index: u32, indices: u32) -> Cmd<'a, Fake> {
    Cmd::DrawIndexed { indices, instances: 1, first_index, vertex_offset: 0, first_instance: 0 }
}

#[test]
fn a_draw_needs_all_of_its_state() {
    let scene = scene();
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let buffers = [(Some(scene.vertices), 0)];
    let sets = [scene.set];
    let whole = || -> Commands<'_> {
        vec![
            Cmd::BeginRendering { area: AREA, colors: &colors, depth: None },
            Cmd::BindPipeline(scene.pipelines[0]),
            Cmd::BindVertex { first: 0, buffers: &buffers },
            Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] },
            draw(),
            Cmd::EndRendering,
        ]
    };
    assert_eq!(record(&scene, whole()), Ok(()));
    // Without the rendering, the pipeline, the vertex buffer or the set.
    for left_out in 0..4 {
        let mut commands = whole();
        commands.remove(left_out);
        assert!(record(&scene, commands).is_err(), "without command {left_out}");
    }
    let mut unbound = whole();
    unbound.insert(4, Cmd::BindVertex { first: 0, buffers: &[(None, 0)] });
    assert!(record(&scene, unbound).is_err());
    let mut unfinished = whole();
    unfinished.pop();
    assert!(record(&scene, unfinished).is_err());
    let mut outside = whole();
    outside.push(draw());
    assert!(record(&scene, outside).is_err());
    let mut without_indices = whole();
    without_indices.insert(4, indexed(0, 3));
    assert!(record(&scene, without_indices).is_err());
}

#[test]
fn renderings_copies_and_barriers_keep_their_places() {
    let scene = scene();
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let begin = |area| Cmd::BeginRendering { area, colors: &colors, depth: None };
    let copy = || Cmd::CopyBuffer { from: scene.vertices, from_offset: 0, to: scene.picture, to_offset: 0, size: 4 };
    for commands in [
        vec![Cmd::EndRendering],
        vec![begin(AREA), begin(AREA)],
        vec![begin(AREA), Cmd::Barrier, Cmd::EndRendering],
        vec![begin(AREA), copy(), Cmd::EndRendering],
        vec![begin(Rect { width: WIDTH + 1, ..AREA })],
        vec![begin(Rect { x: 1, ..AREA })],
        vec![begin(Rect { width: 0, ..AREA })],
        vec![Cmd::BeginRendering { area: AREA, colors: &[], depth: None }],
        vec![Cmd::BeginRendering { area: AREA, colors: &[colors[0], colors[0]], depth: None }],
        vec![Cmd::BeginRendering {
            area: AREA,
            colors: &[Attachment { view: Id::from_bits(9), ..colors[0] }],
            depth: None,
        }],
        // Clearing a part would clear the whole.
        vec![Cmd::BeginRendering {
            area: Rect { width: 1, ..AREA },
            colors: &[Attachment { view: scene.view, load: Load::Clear([0.0; 4]), store: true }],
            depth: None,
        }],
    ] {
        let shown = format!("{:?}", commands.len());
        assert!(record(&scene, commands).is_err(), "{shown} commands");
    }
}

#[test]
fn ranges_of_buffers_and_images_are_checked() {
    let scene = scene();
    let device = &scene.device;
    let unbound = device.create_buffer(&BufferDesc { size: 64 }).unwrap();
    let gone = device.create_buffer(&BufferDesc { size: 64 }).unwrap();
    device.destroy_buffer(gone).unwrap();
    // The vertex buffer is 65536 bytes.
    let size = 65536;
    let buffer = scene.vertices;
    for id in [unbound, gone, Id::from_bits(0), Id::from_bits(u64::MAX)] {
        assert!(record(&scene, vec![Cmd::BindVertex { first: 0, buffers: &[(Some(id), 0)] }]).is_err());
        assert!(record(&scene, vec![Cmd::BindIndex { buffer: id, offset: 0, wide: true }]).is_err());
    }
    for (first, offset) in [(0, size), (0, size + 4), (0, u64::MAX), (0, 2), (30, 0), (u32::MAX, 0)] {
        let buffers = [(Some(buffer), offset)];
        assert!(record(&scene, vec![Cmd::BindVertex { first, buffers: &buffers }]).is_err(), "{first} {offset}");
    }
    for (offset, wide) in [(size, false), (u64::MAX, false), (1, false), (2, true)] {
        assert!(record(&scene, vec![Cmd::BindIndex { buffer, offset, wide }]).is_err(), "{offset} {wide}");
    }
    let copy =
        |from_offset, to_offset, size| Cmd::CopyBuffer { from: buffer, from_offset, to: buffer, to_offset, size };
    assert_eq!(record(&scene, vec![copy(0, 100, 100)]), Ok(()));
    for command in [copy(0, 99, 100), copy(99, 0, 100), copy(0, size - 3, 4), copy(size, 0, 1), copy(0, 8, 0)] {
        assert!(record(&scene, vec![command]).is_err());
    }
    let rows = |offset, row_length| Rows { offset, row_length };
    let to_buffer = |area: Rect, copy| Cmd::CopyImageToBuffer {
        image: scene.image,
        part: area.into(),
        buffer: scene.picture,
        copy,
    };
    let to_image = |area: Rect, copy| Cmd::CopyBufferToImage {
        buffer: scene.picture,
        copy,
        image: scene.image,
        part: area.into(),
    };
    assert_eq!(record(&scene, vec![to_buffer(AREA, rows(0, 0)), to_image(AREA, rows(0, WIDTH))]), Ok(()));
    for (area, copy) in [
        (Rect { x: 1, ..AREA }, rows(0, 0)),
        (Rect { height: 0, ..AREA }, rows(0, 0)),
        (AREA, rows(4, 0)),
        (AREA, rows(0, WIDTH + 1)),
        (AREA, rows(0, WIDTH - 1)),
        (AREA, rows(0, u32::MAX)),
        (AREA, rows(u64::MAX - 3, 0)),
        (Rect { width: 1, height: 1, ..AREA }, rows(2, 0)),
    ] {
        assert!(record(&scene, vec![to_buffer(area, copy)]).is_err(), "{area:?} {copy:?}");
        assert!(record(&scene, vec![to_image(area, copy)]).is_err(), "{area:?} {copy:?}");
    }
    let image = Id::from_bits(5);
    assert!(
        record(&scene, vec![Cmd::CopyImageToBuffer { image, part: AREA.into(), buffer, copy: rows(0, 0) }]).is_err()
    );
}

#[test]
fn indices_and_scissors_stay_inside() {
    let scene = scene();
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let buffers = [(Some(scene.vertices), 0)];
    let sets = [scene.set];
    // 65536 bytes from 65520 leaves eight indices of two bytes.
    let with = |command| {
        let commands = vec![
            Cmd::BeginRendering { area: AREA, colors: &colors, depth: None },
            Cmd::BindPipeline(scene.pipelines[0]),
            Cmd::BindVertex { first: 0, buffers: &buffers },
            Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] },
            Cmd::BindIndex { buffer: scene.vertices, offset: 65520, wide: false },
            command,
            Cmd::EndRendering,
        ];
        record(&scene, commands)
    };
    assert_eq!(with(indexed(2, 6)), Ok(()));
    for command in [indexed(3, 6), indexed(0, 9), indexed(u32::MAX, u32::MAX), indexed(8, 1)] {
        assert_eq!(with(command), Err(Error::Range));
    }
    let endless = Cmd::Draw { vertices: 2, instances: 1, first_vertex: u32::MAX, first_instance: 0 };
    assert_eq!(with(endless), Err(Error::Range));
    for viewport in [
        Viewport { width: 0.0, ..Viewport::default() },
        Viewport { width: f32::INFINITY, ..Viewport::default() },
        Viewport { width: 1.0, far: 2.0, ..Viewport::default() },
    ] {
        assert!(record(&scene, vec![Cmd::SetViewport(viewport)]).is_err());
    }
    let endless = Rect { x: u32::MAX, y: 0, width: 2, height: 2 };
    assert!(record(&scene, vec![Cmd::SetScissor(endless)]).is_err());
}

#[test]
fn a_scissor_may_be_larger_than_the_attachments_but_formats_must_fit() {
    let scene = scene();
    let device = &scene.device;
    // A smaller picture: the pipeline's scissor is the large one's.
    let desc = ImageDesc { target: true, ..ImageDesc::new(Format::B8G8R8A8Unorm, 64, 64) };
    let other = ImageDesc { format: Format::R8G8B8A8Unorm, width: WIDTH, height: HEIGHT, ..desc };
    let buffers = [(Some(scene.vertices), 0)];
    let sets = [scene.set];
    for (desc, expected) in [(desc, Ok(())), (other, Err(Error::Invalid("pipeline for other attachments")))] {
        let image = device.create_image(&desc).unwrap();
        let memory = device.allocate(device.image_requirements(image).unwrap().size).unwrap();
        device.bind_image(image, memory, 0).unwrap();
        let view = device.create_view(image, &ViewDesc::whole(desc.format)).unwrap();
        let colors = [Attachment { view, load: Load::Load, store: true }];
        let area = Rect { x: 0, y: 0, width: desc.width, height: desc.height };
        let commands = vec![
            Cmd::BeginRendering { area, colors: &colors, depth: None },
            Cmd::BindPipeline(scene.pipelines[0]),
            Cmd::BindVertex { first: 0, buffers: &buffers },
            Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] },
            draw(),
            Cmd::EndRendering,
        ];
        assert_eq!(record(&scene, commands), expected);
    }
}

#[test]
fn sets_push_constants_and_dynamic_offsets_fit_their_layout() {
    let scene = scene();
    let device = &scene.device;
    let sets = [scene.set];
    let bind = |layout, first, sets, dynamic_offsets| {
        record(&scene, vec![Cmd::BindSets { layout, first, sets, dynamic_offsets }])
    };
    // The set's range is 16 bytes of 131072.
    assert_eq!(bind(scene.layout, 0, &sets, &[131_056]), Ok(()));
    assert_eq!(bind(scene.layout, 0, &sets, &[131_072]), Err(Error::Range));
    assert_eq!(bind(scene.layout, 0, &sets, &[u32::MAX - 15]), Err(Error::Range));
    assert!(bind(scene.layout, 0, &sets, &[8]).is_err());
    assert!(bind(scene.layout, 0, &sets, &[]).is_err());
    assert!(bind(scene.layout, 0, &sets, &[0, 0]).is_err());
    assert!(bind(scene.layout, 1, &sets, &[0]).is_err());
    assert!(bind(scene.layout, u32::MAX, &sets, &[0]).is_err());
    assert!(bind(Id::<PipelineLayout<Fake>>::from_bits(3), 0, &sets, &[0]).is_err());
    let nothing = [Id::<Set<Fake>>::from_bits(3)];
    assert!(bind(scene.layout, 0, &nothing, &[0]).is_err());
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBuffer, count: 1 };
    let other = device.create_set_layout(vec![binding]).unwrap();
    let other = device.create_pipeline_layout(&[other], 0).unwrap();
    assert!(bind(other, 0, &sets, &[]).is_err());

    let push = |offset, len| {
        let data = vec![0; len];
        record(&scene, vec![Cmd::Push { layout: scene.layout, offset, data: &data }])
    };
    assert_eq!(push(60, 4), Ok(()));
    for (offset, len) in [(64, 4), (60, 8), (0, 68), (2, 4), (0, 3), (0, 0), (u32::MAX - 3, 4)] {
        assert!(push(offset, len).is_err(), "{offset} {len}");
    }
}

#[test]
fn descriptor_writes_are_checked_before_any_is_made() {
    let scene = scene();
    let device = &scene.device;
    let uniform = |number, count| Binding { number, kind: DescriptorKind::UniformBuffer, count };
    let storage = Binding { number: 5, kind: DescriptorKind::StorageBuffer, count: 1 };
    let sampler = Binding { number: 9, kind: DescriptorKind::Sampler, count: 1 };
    let layout = device.create_set_layout(vec![uniform(0, 2), uniform(1, 0), uniform(3, 1), storage, sampler]).unwrap();
    let pool = device.create_pool(&PoolDesc { max_sets: 2, descriptors: 10 }).unwrap();
    let set = device.allocate_sets(pool, &[layout]).unwrap()[0];
    let value = |offset, size| Value::Buffer { buffer: scene.vertices, range: Range::new(offset, size) };
    let write =
        |binding, element, values: &[Value<Fake>]| device.write_sets(&[Write { set, binding, element, values }]);
    // Past the end of binding 0, over the empty binding 1, into binding 3.
    assert_eq!(write(0, 1, &[value(0, 16), value(16, 16)]), Ok(()));
    assert!(write(0, 0, &[value(0, 16); 4]).is_err(), "across kinds");
    assert!(write(5, 0, &[value(0, 16); 2]).is_err(), "into a sampler");
    assert!(write(2, 0, &[value(0, 16)]).is_err());
    assert!(write(0, u32::MAX, &[value(0, 16)]).is_err());
    assert!(write(0, 0, &[]).is_err());
    assert!(write(0, 0, &[value(8, 16)]).is_err());
    assert_eq!(write(0, 0, &[value(65536, 16)]), Err(Error::Range));
    assert!(write(0, 0, &[value(65536, 0)]).is_err());
    assert_eq!(write(9, 0, &[value(0, 16)]), Err(Error::Invalid("value of another kind than its descriptor")));
    let image = Value::Image { view: scene.view };
    assert!(write(0, 0, &[image]).is_err());
    let nothing = Value::Buffer { buffer: Id::<Buffer<Fake>>::from_bits(1), range: Range::from(0) };
    assert_eq!(write(0, 0, &[nothing]), Err(Error::Stale));
}

#[test]
fn pools_run_out_and_free_only_their_own() {
    let scene = scene();
    let device = &scene.device;
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBuffer, count: 3 };
    let layout = device.create_set_layout(vec![binding]).unwrap();
    let pool = device.create_pool(&PoolDesc { max_sets: 8, descriptors: 9 }).unwrap();
    assert_eq!(device.allocate_sets(pool, &[layout; 4]), Err(Error::OutOfPool));
    let sets = device.allocate_sets(pool, &[layout; 3]).unwrap();
    assert_eq!(device.allocate_sets(pool, &[layout]), Err(Error::OutOfPool));
    let other = device.create_pool(&PoolDesc { max_sets: 8, descriptors: 9 }).unwrap();
    assert_eq!(device.free_sets(other, &sets[..1]), Err(Error::Invalid("set of another pool")));
    device.free_sets(pool, &[sets[1]]).unwrap();
    assert_eq!(device.free_sets(pool, &[sets[1]]), Err(Error::Stale));
    device.free_sets(pool, &[sets[0], sets[2]]).unwrap();
    // The three are one room again.
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBuffer, count: 9 };
    let large = device.create_set_layout(vec![binding]).unwrap();
    assert_eq!(device.allocate_sets(pool, &[large]).map(|sets| sets.len()), Ok(1));
    let few = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 9 }).unwrap();
    assert_eq!(device.allocate_sets(few, &[layout; 2]), Err(Error::OutOfPool));
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 65 };
    let many = device.create_set_layout(vec![binding]).unwrap();
    assert!(device.create_pipeline_layout(&[many], 0).is_err());
}

#[test]
fn values_that_run_on_are_written_where_the_layout_says() {
    let device = Device::new(common::spy::Spy::new()).unwrap();
    let binding = |number, count| Binding { number, kind: DescriptorKind::UniformBufferDynamic, count };
    let other = Binding { number: 0, kind: DescriptorKind::StorageBufferDynamic, count: 2 };
    let layout = device.create_set_layout(vec![other, binding(1, 1), binding(2, 0), binding(4, 2)]).unwrap();
    let pipeline_layout = device.create_pipeline_layout(&[layout], 0).unwrap();
    let pool = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 5 }).unwrap();
    let set = device.allocate_sets(pool, &[layout]).unwrap()[0];
    let buffer = device.create_buffer(&BufferDesc { size: 1024 }).unwrap();
    let memory = device.allocate(1024).unwrap();
    device.bind_buffer(buffer, memory, 0).unwrap();
    let value = |offset| Value::Buffer { buffer, range: Range::new(offset, 16) };
    let values = [value(0), value(16), value(32)];
    device.write_sets(&[Write { set, binding: 1, element: 0, values: &values }]).unwrap();
    let base = device.gpu().address_of(device.map(memory).unwrap().0);
    let words = [0, 0, 0, 0, base, 16, base + 16, 16, base + 32, 16];
    let written: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
    // The set is the start of its pool's memory.
    device.gpu().page_with(&written);
    // Each place has its own largest offset: 1008, 992 and 976, and 0 for the unwritten.
    let bind = |offsets: [u32; 5]| {
        let mut buffer = CommandBuffer::default();
        device.begin(&mut buffer, false).unwrap();
        let command = Cmd::BindSets { layout: pipeline_layout, first: 0, sets: &[set], dynamic_offsets: &offsets };
        device.push(&mut buffer, command);
        device.end(&mut buffer)
    };
    assert_eq!(bind([0, 0, 1008, 992, 976]), Ok(()));
    for offsets in [[16, 0, 0, 0, 0], [0, 0, 1024, 0, 0], [0, 0, 0, 1008, 0], [0, 0, 0, 0, 992]] {
        assert_eq!(bind(offsets), Err(Error::Range), "{offsets:?}");
    }
}

#[test]
fn a_copy_of_one_byte_pixels_may_start_at_any_byte() {
    let scene = scene();
    let device = &scene.device;
    let desc = ImageDesc { sampled: true, ..ImageDesc::new(Format::R8Unorm, 4, 4) };
    let image = device.create_image(&desc).unwrap();
    let memory = device.allocate(device.image_requirements(image).unwrap().size).unwrap();
    device.bind_image(image, memory, 0).unwrap();
    let area = Rect { x: 0, y: 0, width: 4, height: 4 };
    for offset in [1, 2] {
        let copy = Rows { offset, row_length: 0 };
        let command = Cmd::CopyBufferToImage { buffer: scene.picture, copy, image, part: area.into() };
        assert_eq!(record(&scene, vec![command]), Ok(()), "{offset}");
    }
}

#[test]
fn a_full_table_of_sets_takes_no_room_from_a_pool() {
    let device = Device::new(Fake::new()).unwrap();
    let layout = device.create_set_layout(Vec::new()).unwrap();
    let all = 1 << 20;
    let large = device.create_pool(&PoolDesc { max_sets: all, descriptors: 0 }).unwrap();
    let sets = device.allocate_sets(large, &vec![layout; all as usize]).unwrap();
    let small = device.create_pool(&PoolDesc { max_sets: 1, descriptors: 0 }).unwrap();
    assert_eq!(device.allocate_sets(small, &[layout]), Err(Error::OutOfMemory));
    device.free_sets(large, &sets[..1]).unwrap();
    assert_eq!(device.allocate_sets(small, &[layout]).map(|sets| sets.len()), Ok(1));
}

#[test]
fn images_views_and_samplers_outside_their_limits_are_refused() {
    let device = Device::new(Fake::new()).unwrap();
    let plain = ImageDesc { sampled: true, ..ImageDesc::new(Format::R8G8B8A8Unorm, 16, 8) };
    for desc in [
        ImageDesc { width: 0, ..plain },
        ImageDesc { height: caps::MAX_IMAGE_SIDE + 1, ..plain },
        ImageDesc { format: Format::R32Uint, ..plain },
        ImageDesc { levels: 0, ..plain },
        ImageDesc { levels: 6, ..plain },
        ImageDesc { layers: 0, ..plain },
        ImageDesc { layers: caps::MAX_IMAGE_LAYERS + 1, ..plain },
        ImageDesc { width: 16384, height: 16384, layers: 2048, ..plain },
        ImageDesc { linear: true, levels: 2, ..plain },
        ImageDesc { linear: true, layers: 2, ..plain },
        ImageDesc { format: Format::D16Unorm, ..plain },
        ImageDesc { format: Format::D32Sfloat, sampled: false, linear: true, ..plain },
    ] {
        assert!(device.create_image(&desc).is_err(), "{desc:?}");
    }
    let bound = |desc: ImageDesc| {
        let image = device.create_image(&desc).unwrap();
        let memory = device.allocate(device.image_requirements(image).unwrap().size).unwrap();
        device.bind_image(image, memory, 0).unwrap();
        image
    };
    let image = bound(ImageDesc { levels: 5, layers: 6, ..plain });
    assert!(device.linear_rows(image).is_err());
    let whole = ViewDesc { shape: Shape::FlatArray, ..ViewDesc::whole(plain.format) };
    device.create_view(image, &whole).unwrap();
    for view in [
        ViewDesc { first_level: 5, ..whole },
        ViewDesc { first_level: u32::MAX, ..whole },
        ViewDesc { levels: Some(0), ..whole },
        ViewDesc { levels: Some(6), ..whole },
        ViewDesc { first_layer: 6, ..whole },
        ViewDesc { first_layer: 1, layers: Some(u32::MAX), ..whole },
        ViewDesc { shape: Shape::Flat, ..whole },
        // A cube's faces are square.
        ViewDesc { shape: Shape::Cube, ..whole },
        ViewDesc { format: Format::R8G8Unorm, ..whole },
        ViewDesc { format: Format::D32Sfloat, ..whole },
        ViewDesc { format: Format::R32Sfloat, ..whole },
        ViewDesc { format: Format::R32Uint, ..whole },
    ] {
        assert!(device.create_view(image, &view).is_err(), "{view:?}");
    }
    device.create_view(image, &ViewDesc { format: Format::R8G8B8A8Srgb, ..whole }).unwrap();
    let mutable = bound(ImageDesc { mutable: true, ..plain });
    device.create_view(mutable, &ViewDesc { format: Format::R32Sfloat, ..whole }).unwrap();

    let sampler = SamplerDesc {
        min: Filter::Linear,
        mag: Filter::Linear,
        mip: None,
        address: [Address::Repeat; 3],
        border: Border::OpaqueBlack,
        min_lod: 0.0,
        max_lod: 1000.0,
        anisotropy: 1,
        compare: None,
        normalized: true,
    };
    device.create_sampler(&sampler).unwrap();
    for desc in [
        SamplerDesc { min_lod: f32::NAN, ..sampler },
        SamplerDesc { max_lod: f32::INFINITY, ..sampler },
        SamplerDesc { min_lod: 2.0, max_lod: 1.0, ..sampler },
        SamplerDesc { anisotropy: 0, ..sampler },
        SamplerDesc { anisotropy: 17, ..sampler },
        SamplerDesc { normalized: false, ..sampler },
    ] {
        assert!(device.create_sampler(&desc).is_err(), "{desc:?}");
    }
}

#[test]
fn copies_clears_and_attachments_stay_inside_their_images() {
    let device = Device::new(Fake::new()).unwrap();
    let bound = |desc: ImageDesc| {
        let image = device.create_image(&desc).unwrap();
        let memory = device.allocate(device.image_requirements(image).unwrap().size).unwrap();
        device.bind_image(image, memory, 0).unwrap();
        image
    };
    let color = ImageDesc { target: true, levels: 3, layers: 2, ..ImageDesc::new(Format::R8G8B8A8Unorm, 16, 16) };
    let image = bound(color);
    let other = bound(ImageDesc::new(Format::R32Sfloat, 16, 16));
    let narrow = bound(ImageDesc::new(Format::R8Unorm, 16, 16));
    let deep = bound(ImageDesc { format: Format::D32Sfloat, levels: 1, layers: 1, ..color });
    let record = |command| {
        let mut buffer = CommandBuffer::default();
        device.begin(&mut buffer, false).unwrap();
        device.push(&mut buffer, command);
        device.end(&mut buffer)
    };
    let part = |level, layer, x, side| Part { level, layer, area: Rect { x, y: 0, width: side, height: side } };
    let copy = |from, from_part, to, to_part| record(Cmd::CopyImage { from, from_part, to, to_part });
    assert_eq!(copy(image, part(0, 0, 0, 4), image, part(0, 1, 0, 4)), Ok(()));
    assert_eq!(copy(image, part(0, 0, 0, 4), image, part(0, 0, 4, 4)), Ok(()));
    assert!(copy(image, part(0, 0, 0, 4), image, part(0, 0, 3, 4)).is_err(), "onto itself");
    assert!(copy(image, part(3, 0, 0, 1), image, part(0, 0, 8, 1)).is_err(), "no such level");
    assert!(copy(image, part(0, 2, 0, 1), image, part(0, 0, 8, 1)).is_err(), "no such layer");
    assert!(copy(image, part(2, 0, 0, 5), image, part(0, 0, 8, 5)).is_err(), "past the level");
    assert!(copy(image, part(0, 0, u32::MAX, 4), image, part(0, 0, 8, 4)).is_err());
    assert!(copy(image, part(0, 0, 0, 4), image, part(0, 0, 8, 5)).is_err(), "two sizes");
    assert!(copy(image, part(0, 0, 0, 4), other, part(0, 0, 0, 4)).is_err(), "neither is mutable");
    assert!(copy(image, part(0, 0, 0, 4), narrow, part(0, 0, 0, 4)).is_err());
    assert!(copy(image, part(0, 0, 0, 4), deep, part(0, 0, 0, 4)).is_err());
    assert_eq!(record(Cmd::ClearImage { image, color: [0.0; 4] }), Ok(()));
    assert!(record(Cmd::ClearImage { image: deep, color: [0.0; 4] }).is_err());

    let (buffer, memory) = (device.create_buffer(&BufferDesc { size: 1 << 20 }).unwrap(), device.allocate(1 << 20));
    device.bind_buffer(buffer, memory.unwrap(), 0).unwrap();
    for row_length in [3, caps::MAX_ROW_LENGTH + 1, u32::MAX] {
        let copy = Rows { offset: 0, row_length };
        assert!(record(Cmd::CopyImageToBuffer { image, part: part(0, 0, 0, 4), buffer, copy }).is_err());
    }

    // Attachments.
    let one = |image, first_level, swizzle| {
        let desc = ViewDesc { first_level, levels: Some(1), layers: Some(1), swizzle, ..ViewDesc::whole(color.format) };
        device.create_view(image, &desc).unwrap()
    };
    let (view, second) = (one(image, 0, Swizzle::IDENTITY), one(image, 1, Swizzle::IDENTITY));
    let turned = one(image, 0, [Swizzle::One; 4]);
    let all = device.create_view(image, &ViewDesc { shape: Shape::FlatArray, ..ViewDesc::whole(color.format) });
    let depth = device.create_view(deep, &ViewDesc::whole(Format::D32Sfloat)).unwrap();
    let begin = |views: &[_], deep: Option<(_, f32)>, side| {
        let attach = |&view| Attachment { view, load: Load::Load, store: true };
        let colors: Vec<_> = views.iter().map(attach).collect();
        let depth = deep.map(|(view, value)| DepthAttachment { view, load: DepthLoad::Clear(value), store: true });
        let area = Rect { x: 0, y: 0, width: side, height: side };
        let mut buffer = CommandBuffer::default();
        device.begin(&mut buffer, false).unwrap();
        device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth });
        device.push(&mut buffer, Cmd::EndRendering);
        device.end(&mut buffer)
    };
    assert_eq!(begin(&[view], Some((depth, 1.0)), 16), Ok(()));
    assert_eq!(begin(&[], Some((depth, 0.0)), 16), Ok(()));
    // Two levels of one image are two places.
    assert_eq!(begin(&[view, second], None, 8), Ok(()));
    assert!(begin(&[], None, 16).is_err());
    assert!(begin(&[view, view], None, 16).is_err(), "twice");
    assert!(begin(&[turned], None, 16).is_err(), "swizzled");
    assert!(begin(&[all.unwrap()], None, 16).is_err(), "many levels");
    assert!(begin(&[second], None, 16).is_err(), "larger than its level");
    assert!(begin(&[depth], None, 16).is_err(), "depth as colour");
    assert!(begin(&[], Some((view, 1.0)), 16).is_err(), "colour as depth");
    for value in [f32::NAN, 1.5, -0.5] {
        assert!(begin(&[], Some((depth, value)), 16).is_err(), "{value}");
    }
}
