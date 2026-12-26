//! Twelve small compute shaders of our own, translated, compiled and run: the numbers must be
//! right. Each `.spv` in `tests/shaders` is `glslang -V` of the `.comp` beside it, but for
//! `copies.spv`, which its comment says how to make. Another looks at such copies,
//! and the rest at what was once wrong.

mod common;

use common::Device;
use notvm_msl::{translate, Binding, DescriptorKind, Layout, Options, SetLayout, Stage};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLComputeCommandEncoder,
    MTLDevice, MTLLibrary, MTLResourceOptions, MTLResourceUsage, MTLSize,
};

/// One descriptor and the bytes of its buffer.
struct Data {
    set: u32,
    binding: u32,
    element: u32,
    kind: DescriptorKind,
    bytes: Vec<u8>,
    /// The dynamic offset the bytes are behind.
    offset: u32,
}

fn data(binding: u32, kind: DescriptorKind, bytes: Vec<u8>) -> Data {
    Data { set: 0, binding, element: 0, kind, bytes, offset: 0 }
}

fn storage(binding: u32, bytes: Vec<u8>) -> Data {
    data(binding, DescriptorKind::StorageBuffer, bytes)
}

fn uniform(binding: u32, bytes: Vec<u8>) -> Data {
    data(binding, DescriptorKind::UniformBuffer, bytes)
}

#[derive(Default)]
struct Run {
    data: Vec<Data>,
    push: Vec<u8>,
    specialization: Vec<(u32, u32)>,
    groups: [usize; 3],
}

/// The layout that has a binding for each descriptor of the run.
fn layout(run: &Run) -> Layout {
    let sets = run.data.iter().map(|d| d.set + 1).max().unwrap_or(0);
    let sets = (0..sets)
        .map(|set| {
            let mut bindings: Vec<Binding> = Vec::new();
            for d in run.data.iter().filter(|d| d.set == set) {
                match bindings.iter_mut().find(|b| b.number == d.binding) {
                    Some(binding) => binding.count = binding.count.max(d.element + 1),
                    None => bindings.push(Binding { number: d.binding, kind: d.kind, count: d.element + 1 }),
                }
            }
            SetLayout::new(bindings).unwrap()
        })
        .collect();
    Layout::new(sets, run.push.len() as u32).unwrap()
}

fn buffer(device: &Device, bytes: &[u8]) -> Retained<ProtocolObject<dyn MTLBuffer>> {
    let buffer = device
        .newBufferWithLength_options(bytes.len().max(16), MTLResourceOptions::StorageModeShared)
        .expect("a buffer");
    // SAFETY: the buffer is new, shared and at least this long.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.contents().as_ptr().cast(), bytes.len()) };
    buffer
}

/// Runs a shader and gives the bytes of every descriptor's buffer afterwards.
fn run(device: &Device, spirv: &[u8], run: &Run) -> Vec<Vec<u8>> {
    let layout = layout(run);
    let options =
        Options { stage: Stage::Compute, entry: "main", layout: &layout, specialization: &run.specialization };
    let msl = translate(&common::words(spirv), &options).unwrap();
    let library = common::compile(device, &msl.source).unwrap();
    let function = library.newFunctionWithName(&NSString::from_str(&msl.entry)).unwrap();
    let pipeline = device
        .newComputePipelineStateWithFunction_error(&function)
        .unwrap_or_else(|error| panic!("{error}\n{}", msl.source));

    let buffers: Vec<_> = run
        .data
        .iter()
        .map(|d| {
            let mut bytes = vec![0u8; d.offset as usize];
            bytes.extend(&d.bytes);
            buffer(device, &bytes)
        })
        .collect();
    let mut sets: Vec<Vec<u8>> = layout.sets().iter().map(|s| vec![0u8; s.size() as usize]).collect();
    let mut root = vec![0u8; layout.root_size() as usize];
    for (d, b) in run.data.iter().zip(&buffers) {
        let set = &layout.sets()[d.set as usize];
        let at = set.offset(d.binding, d.element).unwrap() as usize;
        sets[d.set as usize][at..at + 8].copy_from_slice(&b.gpuAddress().to_le_bytes());
        sets[d.set as usize][at + 8..at + 16].copy_from_slice(&(d.bytes.len() as u64).to_le_bytes());
        if let Some(index) = set.dynamic_index(d.binding, d.element) {
            let at = (layout.dynamic_offset(d.set).unwrap() + index * 4) as usize;
            root[at..at + 4].copy_from_slice(&d.offset.to_le_bytes());
        }
    }
    let sets: Vec<_> = sets.iter().map(|s| buffer(device, s)).collect();
    for (i, set) in sets.iter().enumerate() {
        let at = layout.set_offset(i as u32).unwrap() as usize;
        root[at..at + 8].copy_from_slice(&set.gpuAddress().to_le_bytes());
    }
    let push = layout.push_offset() as usize;
    root[push..push + run.push.len()].copy_from_slice(&run.push);
    let root = buffer(device, &root);

    let queue = device.newCommandQueue().expect("a queue");
    let commands = queue.commandBuffer().expect("a command buffer");
    let encoder = commands.computeCommandEncoder().expect("an encoder");
    encoder.setComputePipelineState(&pipeline);
    // SAFETY: the buffers live until the commands have completed.
    unsafe {
        encoder.setBuffer_offset_atIndex(Some(&root), 0, 0);
        for used in buffers.iter().chain(&sets) {
            encoder
                .useResource_usage(ProtocolObject::from_ref(&**used), MTLResourceUsage::Read | MTLResourceUsage::Write);
        }
    }
    let [x, y, z] = run.groups.map(|n| n.max(1));
    let [w, h, d] = msl.workgroup.map(|n| n as usize);
    encoder.dispatchThreadgroups_threadsPerThreadgroup(
        MTLSize { width: x, height: y, depth: z },
        MTLSize { width: w, height: h, depth: d },
    );
    encoder.endEncoding();
    commands.commit();
    commands.waitUntilCompleted();
    assert_eq!(commands.status(), MTLCommandBufferStatus::Completed, "{}", msl.source);

    run.data
        .iter()
        .zip(&buffers)
        .map(|(d, b)| {
            let mut out = vec![0u8; d.bytes.len()];
            // SAFETY: the buffer holds the offset and these bytes, and the GPU is done with it.
            unsafe {
                let from = b.contents().as_ptr().cast::<u8>().add(d.offset as usize);
                std::ptr::copy_nonoverlapping(from, out.as_mut_ptr(), out.len());
            }
            out
        })
        .collect()
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn uints(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn as_ints(bytes: &[u8]) -> Vec<i32> {
    bytes.as_chunks::<4>().0.iter().map(|w| i32::from_le_bytes(*w)).collect()
}

fn as_uints(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

fn as_floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|w| f32::from_le_bytes(*w)).collect()
}

/// Puts words at a byte offset.
fn put(into: &mut [u8], at: usize, bytes: &[u8]) {
    into[at..at + bytes.len()].copy_from_slice(bytes);
}

#[test]
fn arithmetic() {
    let Some(device) = common::device() else { return };
    let (a, b, c) = (-17i32, 5i32, 1000u32);
    let mut input = ints(&[a, b]);
    input.extend(c.to_le_bytes());
    input.extend(floats(&[-2.75, 0.75]));
    input.extend(0u32.to_le_bytes());
    let out = run(
        &device,
        include_bytes!("shaders/arithmetic.spv"),
        &Run { data: vec![storage(0, vec![0; 40 * 4]), storage(1, input)], ..Run::default() },
    );
    let w = [a * a - a, b * b - b, 1000 * 1000 - 1000];
    let packed = w[0].wrapping_add(w[1].wrapping_mul(1000)).wrapping_add(w[2].wrapping_mul(1_000_000));
    let expected = [
        -12, -22, -85, -3, 3, 142, 6, 17, 5, 1, 33, 983, -3, -11, 6, -34, 250, -23, 1, 7, -8, 56, 2, 2, 9, 21, packed,
        3, -17, 1013, 11, 1,
    ];
    assert_eq!(&as_ints(&out[0])[..expected.len()], expected);
}

#[test]
fn matrices_of_both_orders() {
    let Some(device) = common::device() else { return };
    // By column, then row.
    let c = |col: usize, row: usize| (col * 3 + row + 1) as f32;
    let r = |col: usize, row: usize| (col * 10 + row * row + 1) as f32;
    let t = |col: usize, row: usize| (100 + col * 10 + row) as f32;
    let big = |col: usize, row: usize| (col * 4 + row + 1) as f32;
    let mut input = vec![0u8; 208];
    for col in 0..3 {
        for row in 0..3 {
            put(&mut input, col * 16 + row * 4, &floats(&[c(col, row)]));
            put(&mut input, 48 + row * 16 + col * 4, &floats(&[r(col, row)]));
        }
    }
    for col in 0..2 {
        for row in 0..3 {
            put(&mut input, 96 + row * 16 + col * 4, &floats(&[t(col, row)]));
        }
    }
    for col in 0..4 {
        for row in 0..4 {
            put(&mut input, 144 + row * 16 + col * 4, &floats(&[big(col, row)]));
        }
    }
    let out = run(
        &device,
        include_bytes!("shaders/matrices.spv"),
        &Run { data: vec![storage(0, vec![0; 128 + 24 * 4]), uniform(1, input)], ..Run::default() },
    );
    let v = [1.0f32, 2.0, 3.0];
    let mut expected = Vec::new();
    for row in 0..3 {
        expected.push((0..3).map(|col| c(col, row) * v[col]).sum::<f32>());
    }
    for row in 0..3 {
        expected.push((0..3).map(|col| r(col, row) * v[col]).sum::<f32>());
    }
    for col in 0..3 {
        expected.push((0..3).map(|row| r(col, row) * v[row]).sum::<f32>());
    }
    expected.extend([c(1, 2), r(1, 2), r(2, 0), r(2, 1), r(2, 2), t(1, 0), t(0, 2)]);
    let product = |col: usize, row: usize| (0..3).map(|k| c(k, row) * r(col, k)).sum::<f32>();
    expected.extend([product(0, 0), product(2, 1), c(0, 2)]);
    let words = as_floats(&out[0]);
    assert_eq!(&words[32..32 + expected.len()], expected.as_slice());
    // transpose(tall) has three columns of two: by rows, and then by columns.
    for row in 0..2 {
        for col in 0..3 {
            assert_eq!(words[row * 4 + col], t(row, col), "by rows {col} {row}");
            assert_eq!(words[8 + col * 2 + row], t(row, col), "by columns {col} {row}");
        }
    }
    for col in 0..4 {
        for row in 0..4 {
            let want = match (col, row) {
                (2, _) => 7.0 + row as f32,
                (3, 1) => 100.0,
                _ => 2.0 * big(col, row),
            };
            assert_eq!(words[16 + row * 4 + col], want, "big {col} {row}");
        }
    }
}

#[test]
fn packed_vectors_in_blocks() {
    let Some(device) = common::device() else { return };
    let mut input = vec![0u8; 96 + 48];
    for (i, at) in [0usize, 48].into_iter().enumerate() {
        let n = i as f32 * 100.0;
        put(&mut input, at, &floats(&[n + 1.0, n + 2.0, n + 3.0, n + 4.0, n + 5.0, n + 6.0]));
        put(&mut input, at + 32, &uints(&[i as u32 * 10 + 7, i as u32 * 10 + 8, i as u32 * 10 + 9]));
        put(&mut input, at + 44, &ints(&[-(i as i32) - 1]));
    }
    for i in 0..3 {
        let n = i as f32;
        put(&mut input, 96 + i * 16, &floats(&[n, n * 2.0, n * 3.0]));
    }
    let out = run(
        &device,
        include_bytes!("shaders/packed.spv"),
        &Run { data: vec![storage(0, vec![0; 128]), storage(1, input.clone())], ..Run::default() },
    );
    let out = &out[0];
    assert_eq!(as_floats(&out[..16]), [3.0, 6.0, 9.0, 4.0 + 104.0 - 2.0 + 106.0]);
    assert_eq!(&out[16..64], &input[48..96], "the second item, byte for byte");
    let mut first = input[..48].to_vec();
    put(&mut first, 4, &floats(&[-1.0]));
    assert_eq!(&out[64..112], &first[..]);
    assert_eq!(as_uints(&out[112..]), [18, 19, 20, 19]);
}

#[test]
fn arrays_with_strides() {
    let Some(device) = common::device() else { return };
    let mut input = vec![0u8; 208 + 2 * 48];
    for i in 0..4 {
        put(&mut input, i * 16, &floats(&[i as f32 + 1.0]));
    }
    for i in 0..3 {
        let x = 10.0 * (i as f32 + 1.0);
        put(&mut input, 64 + i * 48, &floats(&[x]));
        put(&mut input, 64 + i * 48 + 32, &floats(&[x + 3.0]));
    }
    for a in 0..2 {
        for b in 0..3 {
            let x = (100 * a + 10 * b) as f32;
            put(&mut input, 208 + a * 48 + b * 16, &floats(&[x, x + 1.0]));
        }
    }
    let out = run(
        &device,
        include_bytes!("shaders/strides.spv"),
        &Run {
            data: vec![storage(0, vec![0; 16 + 48]), uniform(1, input), storage(2, uints(&[1, 2, 0]))],
            ..Run::default()
        },
    );
    assert_eq!(as_uints(&out[0][..4]), [12]);
    assert_eq!(as_floats(&out[0][4..16]), [1.0, 12.0, 6.0]);
    assert_eq!(as_floats(&out[0][16..]), [8.0, 6.0, 4.0, 2.0, 20.0, 23.0, 30.0, 33.0, 10.0, 13.0, 121.0, 120.0]);
}

#[test]
fn loops_with_continue_and_break() {
    let Some(device) = common::device() else { return };
    let out = run(
        &device,
        include_bytes!("shaders/loops.spv"),
        &Run { data: vec![storage(0, vec![0; 32]), storage(1, ints(&[20]))], ..Run::default() },
    );
    let sum = |me: i32| (0..20).filter(|i| i % 3 != 0 && *i <= me + 10).sum::<i32>();
    let expected: Vec<i32> =
        (0..8).map(|me| sum((me + 1) % 8) * 1_000_000 + 14 * 10_000 + 20 * 100 + me.max(1)).collect();
    assert_eq!(as_ints(&out[0]), expected);
}

#[test]
fn switches_that_fall_through() {
    let Some(device) = common::device() else { return };
    let out = run(
        &device,
        include_bytes!("shaders/switch.spv"),
        &Run { data: vec![storage(0, vec![0; 48]), storage(1, ints(&[10]))], ..Run::default() },
    );
    assert_eq!(as_ints(&out[0]), [11, 10, 100, 100, 45, 5, 3, 700, 8, -1, 2235, 3]);
}

#[test]
fn phis() {
    let Some(device) = common::device() else { return };
    let out = run(
        &device,
        include_bytes!("shaders/phis.spv"),
        &Run { data: vec![storage(0, vec![0; 16]), storage(1, ints(&[5, -2]))], ..Run::default() },
    );
    assert_eq!(as_ints(&out[0]), [11, 2, 5, -5]);
}

#[test]
fn functions() {
    let Some(device) = common::device() else { return };
    let out = run(
        &device,
        include_bytes!("shaders/functions.spv"),
        &Run { data: vec![storage(0, vec![0; 32]), storage(1, ints(&[4]))], ..Run::default() },
    );
    assert_eq!(as_ints(&out[0]), [45, 1033, 160, 22, 6, 209, 4_080_209, 9]);
}

#[test]
fn dynamic_buffers() {
    let Some(device) = common::device() else { return };
    use DescriptorKind::{StorageBufferDynamic, UniformBufferDynamic};
    let s: Vec<u32> = (0..16).map(|i| i * 10).collect();
    let mut data = vec![
        storage(0, vec![0; 64]),
        Data { offset: 256, ..data(2, UniformBufferDynamic, uints(&[1, 2, 3, 4])) },
        Data { set: 1, offset: 32, ..data(3, StorageBufferDynamic, uints(&s)) },
    ];
    for element in 0..3 {
        let m = element + 1;
        data.push(Data {
            set: 1,
            element,
            offset: 256 * (element + 2),
            ..self::data(1, UniformBufferDynamic, uints(&[m, m, m, m]))
        });
    }
    let out = run(&device, include_bytes!("shaders/dynamic.spv"), &Run { data, groups: [2, 1, 1], ..Run::default() });
    let expected: Vec<u32> =
        (0..4u32).flat_map(|i| (0..4).map(move |c| 1 + c + s_at(i, c) + (i % 3 + 1) * 1000)).collect();
    fn s_at(i: u32, c: u32) -> u32 {
        (i * 4 + c) * 10
    }
    assert_eq!(as_uints(&out[0]), expected);
}

#[test]
fn push_constants_and_built_ins() {
    let Some(device) = common::device() else { return };
    let mut push = vec![0u8; 48];
    put(&mut push, 0, &uints(&[7]));
    put(&mut push, 16, &floats(&[0.0, 0.0, 5.0]));
    put(&mut push, 28, &uints(&[6]));
    put(&mut push, 32, &floats(&[2.0, 0.0, 1.0, 3.0]));
    let out = run(
        &device,
        include_bytes!("shaders/push.spv"),
        &Run { data: vec![storage(0, vec![0; 24 * 16])], push, groups: [3, 2, 1], ..Run::default() },
    );
    let words = as_uints(&out[0]);
    for y in 0..4u32 {
        for x in 0..6u32 {
            let want = [x * 7 + 5, (2 * x + y) + 100 * (3 * y), x / 2 + 10 * (y / 2) + 300, x % 2 + 10 * (y % 2) + 200];
            let at = ((y * 6 + x) * 4) as usize;
            assert_eq!(words[at..at + 4], want, "{x} {y}");
        }
    }
}

#[test]
fn specialization() {
    let Some(device) = common::device() else { return };
    let spirv = include_bytes!("shaders/specialization.spv");
    let mut given = Run { data: vec![storage(0, vec![0; 28])], ..Run::default() };
    assert_eq!(as_uints(&run(&device, spirv, &given)[0]), [10, 7, 2, 50, 62, 1, 4]);
    given.specialization = vec![(0, 4), (1, 5), (2, 1), (3, 0.25f32.to_bits()), (4, 3), (99, 1)];
    assert_eq!(as_uints(&run(&device, spirv, &given)[0]), [21, 11, 1, 25, 93, 4, 6]);
}

#[test]
fn shifts_and_bit_fields() {
    let Some(device) = common::device() else { return };
    let (u, s, off, bits) = (0xDEAD_BEEFu32, -100i32, 4u32, 12u32);
    let mut input = uints(&[u]);
    input.extend(ints(&[s, off as i32, bits as i32]));
    let out = run(
        &device,
        include_bytes!("shaders/bits.spv"),
        &Run { data: vec![storage(0, vec![0; 22 * 4]), storage(1, input)], ..Run::default() },
    );
    let mask = (1u32 << bits) - 1;
    let expected = [
        u << 3,
        u >> bits,
        (s >> 4) as u32,
        (s as u32) >> 4,
        (s << off) as u32,
        u & 0xff00_ff00,
        u | 1,
        u ^ s as u32,
        !u,
        (u >> off) & mask,
        ((s << (32 - off - bits)) >> (32 - bits)) as u32,
        (u & !(mask << off)) | ((s as u32 & mask) << off),
        u.reverse_bits(),
        u.count_ones(),
        u.trailing_zeros(),
        31 - u.leading_zeros(),
        // For a negative number, the highest bit that is 0.
        31 - (!s as u32).leading_zeros(),
        u32::MAX,
        u32::MAX,
        (u >> 1) + (u >> 3),
        u,
        u,
    ];
    assert_eq!(as_uints(&out[0]), expected);
}

#[test]
fn whole_structures_between_blocks_of_two_layouts() {
    let Some(device) = common::device() else { return };
    let mut input = vec![0u8; 2 * 96];
    let mut expected = vec![0u8; 2 * 64];
    for i in 0..2 {
        let n = (i as f32 + 1.0) * 100.0;
        // std140: the array of floats and the columns are 16 bytes apart.
        let (from, to) = (i * 96, (1 - i) * 64);
        let id = uints(&[i as u32 + 7]);
        put(&mut input, from, &id);
        put(&mut expected, to, &id);
        let vector = floats(&[n + 1.0, n + 2.0, n + 3.0]);
        put(&mut input, from + 16, &vector);
        put(&mut expected, to + 16, &vector);
        for k in 0..2 {
            let w = floats(&[n + 10.0 + k as f32]);
            put(&mut input, from + 32 + k * 16, &w);
            put(&mut expected, to + 28 + k * 4, &w);
            let column = floats(&[n + 20.0 + k as f32, n + 30.0 + k as f32]);
            put(&mut input, from + 64 + k * 16, &column);
            put(&mut expected, to + 48 + k * 8, &column);
        }
    }
    // The second copy is of the first item, with one float changed.
    put(&mut expected, 64 + 32, &floats(&[-1.0]));
    let out = run(
        &device,
        include_bytes!("shaders/copies.spv"),
        &Run { data: vec![storage(0, vec![0; 128]), uniform(1, input)], ..Run::default() },
    );
    assert_eq!(as_floats(&out[0]), as_floats(&expected));
}

#[test]
fn precise_operations_stay_apart() {
    let Some(device) = common::device() else { return };
    let a = 1.0001f32;
    let out = run(
        &device,
        include_bytes!("shaders/precise.spv"),
        &Run { data: vec![storage(0, vec![0; 4]), storage(1, floats(&[a, a * a]))], ..Run::default() },
    );
    assert_eq!(as_floats(&out[0]), [0.0]);
}

#[test]
fn functions_of_single_numbers() {
    let Some(device) = common::device() else { return };
    let (a, b, c) = (0.6f32, -1.0f32, 2.0f32);
    let out = run(
        &device,
        include_bytes!("shaders/scalars.spv"),
        &Run { data: vec![storage(0, vec![0; 24]), storage(1, floats(&[a, b, c]))], ..Run::default() },
    );
    let refract = |i: f32, n: f32, eta: f32| {
        let d = n * i;
        let k = 1.0 - eta * eta * (1.0 - d * d);
        if k < 0.0 {
            0.0
        } else {
            eta * i - (eta * d + k.sqrt()) * n
        }
    };
    let want = [a, -a, refract(a, b, 1.0), refract(a, b, 0.5), refract(0.0, b, 2.0), a + (a - b).abs() - 1.0];
    for (got, want) in as_floats(&out[0]).iter().zip(want) {
        assert!((got - want).abs() < 1e-5, "{got} {want}");
    }
}
