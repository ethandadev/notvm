//! The bench's shaders written by hand in Metal's language, by [`crate::layout`]. They are what the
//! translator's output for `tools/vkbench/shaders` must draw the same as, and what the driver's
//! core is tested with until the translator is there.

use crate::{Binding, DescriptorKind, Error, Layout, SetLayout};

/// Entry [`VERTEX_ENTRY`]: `bench.vert`.
pub const BENCH_VERTEX: &str = include_str!("reference/bench.vert.metal");
/// Entry [`FRAGMENT_ENTRY`]: `bench.frag` with a scale of 1.
pub const BENCH_FRAGMENT: &str = include_str!("reference/bench.frag.metal");
pub const VERTEX_ENTRY: &str = "vertex_main";
pub const FRAGMENT_ENTRY: &str = "fragment_main";

/// The bench's pipeline layout: a dynamic uniform buffer at 0.0 and 64 bytes of push constants.
pub fn bench_layout() -> Result<Layout, Error> {
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
    Layout::new(vec![SetLayout::new(vec![binding])?], 64)
}
