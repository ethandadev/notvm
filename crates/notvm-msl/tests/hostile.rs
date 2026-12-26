//! Spoiled SPIR-V: no panic, no loop without end, no output out of proportion to the input.
//!
//! The shaders in the repository are spoiled by their words and by their instructions, cut, and
//! joined to each other, from a fixed seed. `NOTVM_HOSTILE_SECONDS` runs it for longer than the
//! short while of `cargo test`, and `NOTVM_HOSTILE_SEED` from another start:
//!
//! ```sh
//! NOTVM_HOSTILE_SECONDS=600 cargo test --release -p notvm-msl --test hostile -- --nocapture
//! ```

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use notvm_msl::{translate, Binding, DescriptorKind, Error, Layout, Options, SetLayout, Stage};

const STAGES: [Stage; 3] = [Stage::Vertex, Stage::Fragment, Stage::Compute];
const KINDS: [DescriptorKind; 8] = [
    DescriptorKind::UniformBuffer,
    DescriptorKind::StorageBuffer,
    DescriptorKind::UniformBufferDynamic,
    DescriptorKind::StorageBufferDynamic,
    DescriptorKind::CombinedImageSampler,
    DescriptorKind::SampledImage,
    DescriptorKind::Sampler,
    DescriptorKind::StorageImage,
];

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

struct Seed {
    words: Vec<u32>,
    stage: Stage,
    layout: Layout,
}

fn layout(kinds: &[[usize; 4]; 2]) -> Layout {
    let sets = kinds
        .iter()
        .map(|set| {
            let bindings = set.iter().zip(0..).map(|(&kind, number)| Binding {
                number,
                kind: KINDS[kind],
                count: if number == 1 { 3 } else { 1 },
            });
            SetLayout::new(bindings.collect()).unwrap()
        })
        .collect();
    Layout::new(sets, 128).unwrap()
}

/// The stage and layout under which a shader of ours translates.
fn seed(words: Vec<u32>) -> Seed {
    for stage in STAGES {
        let mut kinds = [[0usize; 4]; 2];
        for _ in 0..64 {
            let layout = layout(&kinds);
            let options = Options { stage, entry: "main", layout: &layout, specialization: &[] };
            match translate(&words, &options) {
                Ok(_) => return Seed { words, stage, layout },
                Err(Error::Descriptor { set, binding }) => {
                    let kind = &mut kinds[set as usize][binding as usize];
                    *kind = (*kind + 1) % KINDS.len();
                }
                Err(Error::NoEntry) => break,
                Err(error) => panic!("a shader of ours is refused: {error}"),
            }
        }
    }
    panic!("no layout fits a shader of ours");
}

fn seeds() -> Vec<Seed> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in ["tests/shaders", "../../tools/vkbench/shaders"] {
        for entry in std::fs::read_dir(root.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "spv") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(files.len() >= 16);
    files
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path).unwrap();
            seed(bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect())
        })
        .collect()
}

/// Where each instruction is.
fn instructions(words: &[u32]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 5;
    while at < words.len() {
        let count = ((words[at] >> 16) as usize).max(1).min(words.len() - at);
        out.push((at, at + count));
        at += count;
    }
    out
}

fn spoil(random: &mut Random, words: &mut Vec<u32>, other: &[u32]) {
    let all = instructions(words);
    if all.is_empty() || words.len() < 6 {
        return;
    }
    let (from, to) = all[random.below(all.len())];
    match random.below(12) {
        // An operand becomes another id, which is the change that reaches furthest.
        0..=3 if to - from > 1 => {
            let at = from + 1 + random.below(to - from - 1);
            words[at] = random.below(words[3] as usize + 2) as u32;
        }
        4 => {
            let at = random.below(words.len());
            words[at] = match random.below(4) {
                0 => random.next() as u32,
                1 => u32::MAX,
                2 => random.below(8) as u32,
                _ => words[random.below(words.len())],
            };
        }
        // Another opcode with the same operands.
        5 => words[from] = (words[from] & 0xffff_0000) | random.below(420) as u32,
        6 => {
            words.drain(from..to);
        }
        7 => {
            let copy = words[from..to].to_vec();
            let (at, _) = all[random.below(all.len())];
            words.splice(at..at, copy);
        }
        8 => words.truncate(random.below(words.len()) + 1),
        // Join: a piece of another shader.
        9 => {
            let theirs = instructions(other);
            if !theirs.is_empty() {
                let start = random.below(theirs.len());
                let end = (start + 1 + random.below(20)).min(theirs.len());
                let piece = other[theirs[start].0..theirs[end - 1].1].to_vec();
                words.splice(from..from, piece);
                words[3] = words[3].max(other.get(3).copied().unwrap_or(0));
            }
        }
        // A branch goes elsewhere.
        _ => {
            let labels: Vec<u32> =
                all.iter().filter(|i| words[i.0] & 0xffff == 248 && i.1 > i.0 + 1).map(|i| words[i.0 + 1]).collect();
            let branches: Vec<(usize, usize)> =
                all.iter().copied().filter(|i| matches!(words[i.0] & 0xffff, 246 | 247 | 249..=251)).collect();
            if !labels.is_empty() && !branches.is_empty() {
                let (from, to) = branches[random.below(branches.len())];
                if to - from > 1 {
                    let at = from + 1 + random.below(to - from - 1);
                    words[at] = labels[random.below(labels.len())];
                }
            }
        }
    }
}

/// A module written by hand: each instruction is its opcode and operands.
fn assemble(instructions: &[(u16, Vec<u32>)]) -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0300, 0, 100_000, 0];
    for (op, operands) in instructions {
        words.push((operands.len() as u32 + 1) << 16 | u32::from(*op));
        words.extend(operands);
    }
    words
}

const MAIN: u32 = 0x6e69_616d;

/// A module whose `main` (id 1) has the body; ids 2 and 3 are `void` and its function's type.
fn module(model: u32, interface: &[u32], declarations: &[(u16, Vec<u32>)], body: &[(u16, Vec<u32>)]) -> Vec<u32> {
    let mut entry = vec![model, 1, MAIN, 0];
    entry.extend(interface);
    let mut all = vec![(17, vec![1]), (14, vec![0, 1]), (15, entry)];
    if model == 5 {
        all.push((16, vec![1, 17, 1, 1, 1]));
    }
    // The imports and the decorations come before the types, as the caller lists them.
    all.extend([(19, vec![2]), (33, vec![3, 2])]);
    all.extend_from_slice(declarations);
    all.extend([(54, vec![2, 1, 0, 3]), (248, vec![4])]);
    all.extend_from_slice(body);
    all.extend([(253, vec![]), (56, vec![])]);
    assemble(&all)
}

fn hand(words: &[u32], stage: Stage, layout: &Layout) -> Result<String, Error> {
    let options = Options { stage, entry: "main", layout, specialization: &[] };
    translate(words, &options).map(|msl| msl.source)
}

fn no_resources() -> Layout {
    Layout::new(Vec::new(), 0).unwrap()
}

#[test]
fn an_array_of_nothing_between_stages_is_refused_at_once() {
    let words = module(
        0,
        &[10],
        &[
            (71, vec![10, 30, 0]),
            (30, vec![5]),
            (21, vec![6, 32, 0]),
            (43, vec![6, 7, u32::MAX]),
            (28, vec![8, 5, 7]),
            (28, vec![9, 8, 7]),
            (32, vec![11, 3, 9]),
            (59, vec![11, 10, 3]),
        ],
        &[],
    );
    let got = hand(&words, Stage::Vertex, &no_resources());
    assert!(matches!(got, Err(Error::Unsupported(_))), "{got:?}");

    // Structures of two of the one before, every member at location 0: twice as many parts each.
    let mut declarations = vec![(71, vec![10, 30, 0]), (22, vec![20, 32])];
    for k in 0..18 {
        declarations.extend([(72, vec![21 + k, 0, 30, 0]), (72, vec![21 + k, 1, 30, 0])]);
        declarations.push((30, vec![21 + k, 20 + k, 20 + k]));
    }
    declarations.extend([(32, vec![11, 3, 38]), (59, vec![11, 10, 3])]);
    let words = module(0, &[10], &declarations, &[]);
    let got = hand(&words, Stage::Vertex, &no_resources());
    assert!(matches!(got, Err(Error::Unsupported(_))), "{got:?}");
}

/// One storage buffer at 0.0.
fn one_buffer() -> Layout {
    let buffer = Binding { number: 0, kind: DescriptorKind::StorageBuffer, count: 1 };
    Layout::new(vec![SetLayout::new(vec![buffer]).unwrap()], 0).unwrap()
}

/// The declarations of a block, the type `block`, in the storage buffer 0.0 as variable 90.
fn buffer_of(block: u32) -> Vec<(u16, Vec<u32>)> {
    vec![
        (71, vec![block, 2]),
        (71, vec![90, 34, 0]),
        (71, vec![90, 33, 0]),
        (32, vec![91, 12, block]),
        (59, vec![91, 90, 12]),
    ]
}

#[test]
fn strides_that_mean_nothing_do_not_multiply_the_output() {
    const MEMBERS: u32 = 500;
    // The structure 6 has many floats; the block 7 has it many times, each with another
    // MatrixStride.
    let mut declarations = vec![(22, vec![5, 32])];
    let mut inner = vec![6];
    let mut outer = vec![7];
    for i in 0..MEMBERS {
        declarations.push((72, vec![6, i, 35, i * 4]));
        declarations.push((72, vec![7, i, 35, i * 4 * MEMBERS]));
        declarations.push((72, vec![7, i, 7, 16 + i]));
        inner.push(5);
        outer.push(6);
    }
    declarations.extend([(30, inner), (30, outer)]);
    declarations.extend(buffer_of(7));
    let words = module(5, &[], &declarations, &[(61, vec![7, 92, 90])]);
    let source = hand(&words, Stage::Compute, &one_buffer()).unwrap();
    assert!(source.len() < 200_000, "{} bytes", source.len());
}

#[test]
fn a_wide_structure_costs_no_more_for_each_use() {
    const MEMBERS: u32 = 10_000;
    const USES: u32 = 20_000;
    let mut declarations = vec![(22, vec![5, 32]), (21, vec![8, 32, 0]), (43, vec![8, 9, 0]), (32, vec![10, 12, 5])];
    let mut block = vec![7];
    for i in 0..MEMBERS {
        declarations.push((72, vec![7, i, 35, i * 4]));
        block.push(5);
    }
    declarations.push((30, block));
    declarations.extend(buffer_of(7));
    // Access chains, and loads of the whole structure.
    let mut body: Vec<(u16, Vec<u32>)> = (0..USES).map(|i| (65, vec![10, 100 + i, 90, 9])).collect();
    body.extend((0..USES / 4).map(|i| (61, vec![7, 50_000 + i, 90])));
    let words = module(5, &[], &declarations, &body);
    let began = Instant::now();
    hand(&words, Stage::Compute, &one_buffer()).unwrap();
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
}

#[test]
fn an_offset_beyond_64_bits_is_refused() {
    const DEPTH: u32 = 20;
    let mut declarations = vec![(22, vec![20, 32]), (21, vec![8, 32, 0])];
    declarations.extend([(43, vec![8, 9, 0]), (43, vec![8, 11, u32::MAX])]);
    declarations.push((32, vec![10, 12, 20]));
    for k in 0..DEPTH {
        declarations.push((71, vec![21 + k, 6, 1 << 28]));
        declarations.push((29, vec![21 + k, 20 + k]));
    }
    declarations.extend([(72, vec![7, 0, 35, 0]), (30, vec![7, 20 + DEPTH])]);
    declarations.extend(buffer_of(7));
    let mut chain = vec![10, 100, 90, 9];
    chain.extend([11; DEPTH as usize]);
    let words = module(5, &[], &declarations, &[(65, chain)]);
    let got = hand(&words, Stage::Compute, &one_buffer());
    assert!(matches!(got, Err(Error::Limit(_))), "{got:?}");
}

#[test]
fn an_output_with_only_an_initialiser_is_written() {
    let declarations = [
        (71, vec![10, 30, 0]),
        (22, vec![5, 32]),
        (23, vec![6, 5, 4]),
        (43, vec![5, 7, 1.0f32.to_bits()]),
        (44, vec![6, 8, 7, 7, 7, 7]),
        (32, vec![9, 3, 6]),
        (59, vec![9, 10, 3, 8]),
    ];
    let words = module(4, &[10], &declarations, &[]);
    let source = hand(&words, Stage::Fragment, &no_resources()).unwrap();
    assert!(source.contains("[[color(0)]]"), "{source}");
}

#[test]
fn debug_information_in_a_function_is_passed_over() {
    // The words of "NonSemantic.Shader.DebugInfo.100".
    let mut import = vec![30];
    let name = b"NonSemantic.Shader.DebugInfo.100\0\0\0\0";
    import.extend(name.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)));
    let mut words = module(5, &[], &[], &[(12, vec![2, 31, 30, 1])]);
    // The import belongs before the memory model, which follows the header and `OpCapability`.
    words.splice(7..7, assemble(&[(11, import)]).split_off(5));
    hand(&words, Stage::Compute, &no_resources()).unwrap();
}

#[test]
fn spoiled_shaders_are_refused_or_translated_in_proportion() {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let seconds = number("NOTVM_HOSTILE_SECONDS");
    let time = Duration::from_secs(seconds.unwrap_or(5));
    let mut random = Random(number("NOTVM_HOSTILE_SEED").unwrap_or(0x6e6f_7476_6d5f_6d73).max(1));
    let seeds = seeds();

    // A translation that never ends would hang the test, so another thread watches.
    let done = Arc::new(AtomicU64::new(0));
    let watched = Arc::clone(&done);
    std::thread::spawn(move || {
        let mut last = 0;
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let now = watched.load(Ordering::Relaxed);
            if now == u64::MAX {
                return;
            }
            if now == last {
                eprintln!("one translation has run for 30 seconds: case {now}");
                std::process::abort();
            }
            last = now;
        }
    });

    let start = Instant::now();
    let (mut cases, mut translated, mut slowest) = (0u64, 0u64, Duration::ZERO);
    // Without a set time `cargo test` stops at a number of cases, so that it always tries the same.
    while start.elapsed() < time && (seconds.is_some() || cases < 20_000) {
        let seed = &seeds[random.below(seeds.len())];
        let other = &seeds[random.below(seeds.len())].words;
        let mut words = seed.words.clone();
        let most = 1 << random.below(5);
        for _ in 0..1 + random.below(most) {
            spoil(&mut random, &mut words, other);
        }
        let specialization = [(random.below(6) as u32, random.next() as u32 >> random.below(32))];
        let options = Options {
            stage: if random.below(50) == 0 { STAGES[random.below(3)] } else { seed.stage },
            entry: "main",
            layout: &seed.layout,
            specialization: if random.below(4) == 0 { &specialization } else { &[] },
        };
        let began = Instant::now();
        if let Ok(msl) = translate(&words, &options) {
            translated += 1;
            assert!(msl.source.len() <= (1 << 17) + words.len() * 192, "case {cases}: {} bytes", msl.source.len());
        }
        slowest = slowest.max(began.elapsed());
        cases += 1;
        done.store(cases, Ordering::Relaxed);
    }
    done.store(u64::MAX, Ordering::Relaxed);
    println!("{cases} cases, {translated} translated, the slowest {slowest:?}");
}
