//! The bench's frame drawn by the translated shaders and by the reference ones: the same pixels.

mod common;

use std::ptr::NonNull;

use common::{compile, Device, Library};
use notvm_msl::{reference, translate, Options, Stage};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLDevice,
    MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderStages, MTLResourceOptions, MTLResourceUsage,
    MTLSize, MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage, MTLVertexDescriptor, MTLVertexFormat,
};

const SIDE: usize = 64;

fn buffer(device: &Device, bytes: &[u8]) -> Retained<ProtocolObject<dyn MTLBuffer>> {
    let buffer =
        device.newBufferWithLength_options(bytes.len(), MTLResourceOptions::StorageModeShared).expect("a buffer");
    // SAFETY: the buffer is new, shared and of this length.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.contents().as_ptr().cast(), bytes.len()) };
    buffer
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Draws one triangle and gives the picture.
fn draw(device: &Device, vertex: (&Library, &str), fragment: (&Library, &str)) -> Vec<u8> {
    let layout = reference::bench_layout().unwrap();
    let function = |(library, name): (&Library, &str)| library.newFunctionWithName(&NSString::from_str(name)).unwrap();

    let attributes = MTLVertexDescriptor::vertexDescriptor();
    // SAFETY: index 0 and buffer 1 are within Metal's limits.
    unsafe {
        let attribute = attributes.attributes().objectAtIndexedSubscript(0);
        attribute.setFormat(MTLVertexFormat::Float4);
        attribute.setOffset(0);
        attribute.setBufferIndex(1);
        attributes.layouts().objectAtIndexedSubscript(1).setStride(16);
    }
    let pipeline = MTLRenderPipelineDescriptor::new();
    pipeline.setVertexFunction(Some(&function(vertex)));
    pipeline.setFragmentFunction(Some(&function(fragment)));
    pipeline.setVertexDescriptor(Some(&attributes));
    // SAFETY: the first colour attachment exists.
    unsafe { pipeline.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
    let pipeline = device.newRenderPipelineStateWithDescriptor_error(&pipeline).expect("a pipeline");

    // SAFETY: a plain 2D texture of a small size.
    let target = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::RGBA8Unorm,
            SIDE,
            SIDE,
            false,
        )
    };
    target.setUsage(MTLTextureUsage::RenderTarget);
    let target = device.newTextureWithDescriptor(&target).expect("a texture");

    // Two colours, the second behind a dynamic offset of 256.
    let mut colours = vec![0u8; 512];
    colours[..16].copy_from_slice(&floats(&[1.0, 1.0, 1.0, 1.0]));
    colours[256..272].copy_from_slice(&floats(&[0.25, 0.5, 0.75, 1.0]));
    let colours = buffer(device, &colours);
    let mut set = Vec::new();
    set.extend(colours.gpuAddress().to_le_bytes());
    set.extend(16u64.to_le_bytes());
    let set = buffer(device, &set);

    let mut root = vec![0u8; layout.root_size() as usize];
    root[..8].copy_from_slice(&set.gpuAddress().to_le_bytes());
    let dynamic = layout.dynamic_offset(0).unwrap() as usize;
    root[dynamic..dynamic + 4].copy_from_slice(&256u32.to_le_bytes());
    // By columns: a matrix that is nothing like its transpose.
    let matrix = [0.9, 0.2, 0.0, 0.0, -0.3, 0.7, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.15, -0.2, 0.0, 1.0];
    let push = layout.push_offset() as usize;
    root[push..push + 64].copy_from_slice(&floats(&matrix));
    let root = buffer(device, &root);
    let vertices = buffer(device, &floats(&[-0.8, -0.8, 0.0, 1.0, 0.8, -0.5, 0.0, 1.0, -0.1, 0.9, 0.0, 1.0]));

    let pass = MTLRenderPassDescriptor::renderPassDescriptor();
    // SAFETY: the first colour attachment exists.
    let colour = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
    colour.setTexture(Some(&target));
    colour.setLoadAction(MTLLoadAction::Clear);
    colour.setStoreAction(MTLStoreAction::Store);
    colour.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0 });

    let queue = device.newCommandQueue().expect("a queue");
    let commands = queue.commandBuffer().expect("a command buffer");
    let encoder = commands.renderCommandEncoderWithDescriptor(&pass).expect("an encoder");
    encoder.setRenderPipelineState(&pipeline);
    // SAFETY: the buffers live until the commands have completed, and the draw stays in them.
    unsafe {
        encoder.setVertexBuffer_offset_atIndex(Some(&root), 0, 0);
        encoder.setFragmentBuffer_offset_atIndex(Some(&root), 0, 0);
        encoder.setVertexBuffer_offset_atIndex(Some(&vertices), 0, 1);
        for used in [&set, &colours] {
            encoder.useResource_usage_stages(
                ProtocolObject::from_ref(&**used),
                MTLResourceUsage::Read,
                MTLRenderStages::Vertex,
            );
        }
        encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
    }
    encoder.endEncoding();
    commands.commit();
    commands.waitUntilCompleted();
    assert_eq!(commands.status(), MTLCommandBufferStatus::Completed);

    let mut pixels = vec![0u8; SIDE * SIDE * 4];
    let region =
        MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: SIDE, height: SIDE, depth: 1 } };
    // SAFETY: the slice holds the whole region at this stride.
    unsafe {
        target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
            NonNull::new(pixels.as_mut_ptr().cast()).unwrap(),
            SIDE * 4,
            region,
            0,
        );
    }
    pixels
}

#[test]
fn the_benchs_shaders_draw_what_the_reference_draws() {
    let Some(device) = common::device() else { return };
    let layout = reference::bench_layout().unwrap();
    let ours = |bytes: &[u8], stage| {
        let options = Options { stage, entry: "main", layout: &layout, specialization: &[] };
        let msl = translate(&common::words(bytes), &options).unwrap();
        (compile(&device, &msl.source).unwrap(), msl.entry)
    };
    let vertex = ours(include_bytes!("../../../tools/vkbench/shaders/bench.vert.spv"), Stage::Vertex);
    let fragment = ours(include_bytes!("../../../tools/vkbench/shaders/bench.frag.spv"), Stage::Fragment);
    let half = ours(include_bytes!("../../../tools/vkbench/shaders/half.frag.spv"), Stage::Fragment);
    let by_hand = compile(&device, reference::BENCH_VERTEX).unwrap();
    let by_hand_too = compile(&device, reference::BENCH_FRAGMENT).unwrap();

    let expected = draw(&device, (&by_hand, reference::VERTEX_ENTRY), (&by_hand_too, reference::FRAGMENT_ENTRY));
    let drawn = draw(&device, (&vertex.0, &vertex.1), (&fragment.0, &fragment.1));
    let lit = expected.as_chunks::<4>().0.iter().filter(|p| p[2] > 100).count();
    assert!(lit > 500 && lit < SIDE * SIDE / 2 + 500, "the reference drew {lit} pixels");
    assert_eq!(drawn, expected);

    // The other fragment shader halves every colour, so it is not the same picture.
    let halved = draw(&device, (&vertex.0, &vertex.1), (&half.0, &half.1));
    assert!(halved
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0.iter())
        .all(|(h, e)| { (0..3).all(|i| (i32::from(h[i]) - i32::from(e[i]) / 2).abs() <= 1) }));
    assert_ne!(halved, expected);
}
