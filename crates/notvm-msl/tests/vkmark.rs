//! vkmark's shaders, which are not ours to keep here: they are read from the folder that
//! `NOTVM_SPIRV_DIR` names, and the test passes quietly without it. Metal compiles what comes out;
//! what it draws is not checked, so the sampling of textures is only compiled.

mod common;

use notvm_msl::{translate, Binding, DescriptorKind, Error, Layout, SetLayout, Stage};

/// The layouts that vkmark's scenes have among them.
fn layouts() -> Vec<Layout> {
    use DescriptorKind::{CombinedImageSampler as Texture, UniformBuffer as Uniform};
    [[Uniform, Texture], [Texture, Uniform], [Uniform, Uniform], [Texture, Texture]]
        .into_iter()
        .map(|kinds| {
            let bindings = kinds.into_iter().zip(0..).map(|(kind, number)| Binding { number, kind, count: 1 });
            let set = SetLayout::new(bindings.collect()).unwrap();
            Layout::new(vec![set], 256).unwrap()
        })
        .collect()
}

#[test]
fn vkmarks_shaders_compile() {
    let Some(dir) = std::env::var_os("NOTVM_SPIRV_DIR") else { return };
    let device = common::device();
    let layouts = layouts();
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    let mut translated = 0;
    let mut failed = Vec::new();
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| n.ends_with(".spv")) else { continue };
        let stage = if name.ends_with(".vert.spv") {
            Stage::Vertex
        } else if name.ends_with(".frag.spv") {
            Stage::Fragment
        } else {
            Stage::Compute
        };
        let words = common::words(&std::fs::read(&path).unwrap());
        let mut result = Err(Error::NoEntry);
        for layout in &layouts {
            let options = notvm_msl::Options { stage, entry: "main", layout, specialization: &[] };
            result = translate(&words, &options);
            if !matches!(result, Err(Error::Descriptor { .. })) {
                break;
            }
        }
        match result {
            Ok(msl) => {
                translated += 1;
                if let Some(Err(error)) = device.as_ref().map(|d| common::compile(d, &msl.source)) {
                    failed.push(format!("{name}: {error}"));
                }
            }
            Err(error) => failed.push(format!("{name}: {error}")),
        }
    }
    println!("{translated} translated");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(translated > 0, "no shader in NOTVM_SPIRV_DIR");
}
