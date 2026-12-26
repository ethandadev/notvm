//! What the tests share: the GPU, where there is one, and SPIR-V from the repository.

#![allow(dead_code)]

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{MTLCompileOptions, MTLCreateSystemDefaultDevice, MTLDevice, MTLLanguageVersion, MTLLibrary};

pub type Device = Retained<ProtocolObject<dyn MTLDevice>>;
pub type Library = Retained<ProtocolObject<dyn MTLLibrary>>;

/// The words of a SPIR-V file.
pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect()
}

/// Has Metal compile a source, as Metal 4 language.
pub fn compile(device: &Device, source: &str) -> Result<Library, String> {
    let options = MTLCompileOptions::new();
    options.setLanguageVersion(MTLLanguageVersion::Version4_0);
    device
        .newLibraryWithSource_options_error(&NSString::from_str(source), Some(&options))
        .map_err(|error| format!("{error}\n--- the source ---\n{source}"))
}

/// The GPU, or `None` where there is none or it has no Metal 4 language: the test then ends.
pub fn device() -> Option<Device> {
    let Some(device) = MTLCreateSystemDefaultDevice() else {
        eprintln!("no GPU: not run");
        return None;
    };
    if compile(&device, "kernel void probe() {}").is_err() {
        eprintln!("no Metal 4 language: not run");
        return None;
    }
    Some(device)
}
