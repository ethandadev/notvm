//! A prototype, to decide whether to change the translator: what a heavy draw costs Metal when all
//! roots lie in one block and the draw names its own by `base_instance`, against an address for each
//! draw in the argument table. It draws both ways, checks that the pictures are the same, and prints
//! the time of encoding. Run it in release:
//!
//! `cargo run --release -p notvm-vk --example root_offset`

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = prototype::run() {
        println!("{error:?}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
mod prototype {
    use std::time::Instant;

    use notvm_msl::reference;
    use notvm_mtl::api::*;
    use notvm_mtl::metal::Metal;
    use notvm_mtl::{Frame, Gpu, PAGE};

    const DRAWS: u32 = 10_000;
    const ROUNDS: usize = 41;
    const WIDTH: u32 = 1280;
    const HEIGHT: u32 = 720;
    /// The bytes of the bench's root.
    const ROOT: u64 = 80;
    /// Where things are in the one heap of buffers.
    const ROOTS: u64 = 0;
    const VERTICES: u64 = 1 << 20;
    const SET: u64 = VERTICES + 4096;
    const UNIFORMS: u64 = SET + 256;
    const PICTURE: u64 = 2 << 20;

    /// The bench's vertex shader, with its root the one that the draw's base instance says.
    fn by_offset() -> String {
        reference::BENCH_VERTEX
            .replace(
                "constant Root& root [[buffer(0)]]",
                "constant Root* roots [[buffer(0)]], uint at [[base_instance]]",
            )
            .replace("    constant U& u", "    constant Root& root = roots[at];\n    constant U& u")
    }

    fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
        values.into_iter().flat_map(f32::to_le_bytes).collect()
    }

    pub fn run() -> Result<()> {
        let gpu = Metal::new()?;
        let size = (PICTURE + u64::from(WIDTH * HEIGHT * 4)).next_multiple_of(PAGE);
        let buffers = gpu.new_heap(size)?;
        let desc = TextureDesc {
            format: PixelFormat::BGRA8Unorm,
            width: WIDTH,
            height: HEIGHT,
            target: true,
            sampled: false,
            levels: 1,
            layers: 1,
            bytes_per_row: None,
            views: false,
        };
        let pixels = gpu.new_heap(gpu.texture_requirements(&desc)?.size.next_multiple_of(PAGE))?;
        let texture = gpu.new_texture(&pixels, 0, &desc)?;
        gpu.set_resident(&[&buffers, &pixels], &[])?;
        let address = gpu.heap_address(&buffers);

        let triangle = [-0.1, -0.1, 0.0, 1.0, 0.1, -0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0];
        gpu.write(&buffers, VERTICES, &floats([triangle; 64].concat()))?;
        gpu.write(&buffers, UNIFORMS, &floats([0.5; 1024]))?;
        let descriptor = [(address + UNIFORMS).to_le_bytes(), 16u64.to_le_bytes()].concat();
        gpu.write(&buffers, SET, &descriptor)?;
        for i in 0..DRAWS {
            let mut root = [(address + SET).to_le_bytes(), u64::from((i & 255) * 16).to_le_bytes()].concat();
            let x = (i % 100) as f32 * 0.018 - 0.9;
            let y = (i / 100) as f32 * 0.018 - 0.9;
            root.extend(floats([0.1, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, 0.0, 1.0]));
            gpu.write(&buffers, ROOTS + u64::from(i) * ROOT.next_multiple_of(16), &root)?;
        }

        let fragment = gpu.new_library(reference::BENCH_FRAGMENT)?;
        let pipeline = |source: &str| -> Result<_> {
            let vertex = gpu.new_library(source)?;
            gpu.new_pipeline(&PipelineDesc {
                vertex: Function { library: &vertex, name: reference::VERTEX_ENTRY },
                fragment: Some(Function { library: &fragment, name: reference::FRAGMENT_ENTRY }),
                buffers: &[VertexBuffer { index: 1, stride: 16, per_instance: false }],
                attributes: &[VertexAttribute { location: 0, index: 1, format: VertexFormat::Float4, offset: 0 }],
                topology: Topology::Triangles,
                colors: &[ColorTarget { format: desc.format, write_mask: 15, blend: None }],
            })
        };
        let pipelines = [pipeline(reference::BENCH_VERTEX)?, pipeline(&by_offset())?];
        let queue = gpu.new_queue()?;
        let mut frame = gpu.new_frame()?;
        let mut done = 0;

        println!("medians of {ROUNDS} rounds of {DRAWS} draws, ns a draw");
        println!("{:<40}{:>12}{:>12}", "a draw and before it", "an address", "an offset");
        for (name, new_vertices) in [("a new root", false), ("a new vertex buffer and root (heavy)", true)] {
            let mut times = [Vec::new(), Vec::new()];
            let mut pictures = [Vec::new(), Vec::new()];
            for _ in 0..ROUNDS {
                // In turn, so that both see the same of the Mac.
                for (way, by_offset) in [false, true].into_iter().enumerate() {
                    let start = Instant::now();
                    frame.begin()?;
                    let colors = [ColorAttachment { texture: &texture, load: Load::Clear([0.0; 4]), store: true }];
                    frame.begin_pass(&colors, None);
                    frame.set_pipeline(&pipelines[way]);
                    let (width, height) = (WIDTH as f32, HEIGHT as f32);
                    frame.set_viewport(Viewport { width, height, far: 1.0, ..Viewport::default() });
                    frame.set_scissor(Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT });
                    frame.set_address(Stages::Vertex, 1, address + VERTICES);
                    frame.set_address(Stages::Both, 0, address + ROOTS);
                    for i in 0..DRAWS {
                        if new_vertices {
                            frame.set_address(Stages::Vertex, 1, address + VERTICES + u64::from(i & 15) * 48);
                        }
                        if !by_offset {
                            frame.set_address(Stages::Both, 0, address + ROOTS + u64::from(i) * ROOT);
                        }
                        let first_instance = if by_offset { i } else { 0 };
                        let topology = Topology::Triangles;
                        frame.draw(Draw { topology, first: 0, count: 3, first_instance, instances: 1 });
                    }
                    frame.end_pass();
                    frame.barrier();
                    let part = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT }.into();
                    let rows = Rows { offset: PICTURE, bytes_per_row: WIDTH * 4 };
                    frame.copy_texture_to_buffer(&texture, part, &buffers, rows);
                    frame.end()?;
                    times[way].push(start.elapsed());
                    done += 1;
                    gpu.commit(&queue, &[&frame], done)?;
                    if !gpu.wait(&queue, done, 10_000_000_000)? {
                        return Err(Error::Invalid("a frame that did not end"));
                    }
                    pictures[way].resize((WIDTH * HEIGHT * 4) as usize, 0);
                    gpu.read(&buffers, PICTURE, &mut pictures[way])?;
                }
            }
            if pictures[0] != pictures[1] || pictures[0].iter().all(|&byte| byte == 0) {
                return Err(Error::Invalid("pictures that differ, or are empty"));
            }
            let each = times.map(|mut times| {
                times.sort();
                times[ROUNDS / 2].as_secs_f64() * 1e9 / f64::from(DRAWS)
            });
            println!("{name:<40}{:>12.1}{:>12.1}", each[0], each[1]);
        }
        Ok(())
    }
}
