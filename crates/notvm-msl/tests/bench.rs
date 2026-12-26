//! The bench's three shaders, translated and compiled.

mod common;

use notvm_msl::{reference, translate, Options, Stage};

const VERTEX: &[u8] = include_bytes!("../../../tools/vkbench/shaders/bench.vert.spv");
const FRAGMENT: &[u8] = include_bytes!("../../../tools/vkbench/shaders/bench.frag.spv");
const HALF: &[u8] = include_bytes!("../../../tools/vkbench/shaders/half.frag.spv");

#[test]
fn the_benchs_shaders_compile() {
    let layout = reference::bench_layout().unwrap();
    let device = common::device();
    for (bytes, stage) in [(VERTEX, Stage::Vertex), (FRAGMENT, Stage::Fragment), (HALF, Stage::Fragment)] {
        let options = Options { stage, entry: "main", layout: &layout, specialization: &[] };
        let msl = translate(&common::words(bytes), &options).unwrap();
        println!("{}", msl.source);
        assert_eq!(msl, translate(&common::words(bytes), &options).unwrap());
        assert_eq!((msl.sets, msl.push), (u32::from(stage == Stage::Vertex), stage == Stage::Vertex));
        if let Some(device) = &device {
            common::compile(device, &msl.source).unwrap();
        }
    }
}
