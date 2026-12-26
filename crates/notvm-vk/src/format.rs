//! The formats of images and vertex attributes, with Vulkan's numbers and Metal's names.

use notvm_mtl::api::{PixelFormat, VertexFormat};

/// The formats we know. The numbers are Vulkan's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Format {
    R8Unorm = 9,
    R8G8Unorm = 16,
    R8G8B8A8Unorm = 37,
    R8G8B8A8Uint = 41,
    R8G8B8A8Srgb = 43,
    B8G8R8A8Unorm = 44,
    B8G8R8A8Srgb = 50,
    A2B10G10R10Unorm = 64,
    R16Sfloat = 76,
    R16G16B16A16Sfloat = 97,
    R32Uint = 98,
    R32Sint = 99,
    R32Sfloat = 100,
    R32G32Sfloat = 103,
    R32G32B32Sfloat = 106,
    R32G32B32A32Sfloat = 109,
    D16Unorm = 124,
    D32Sfloat = 126,
}

impl Format {
    pub const ALL: [Self; 18] = [
        Self::R8Unorm,
        Self::R8G8Unorm,
        Self::R8G8B8A8Unorm,
        Self::R8G8B8A8Uint,
        Self::R8G8B8A8Srgb,
        Self::B8G8R8A8Unorm,
        Self::B8G8R8A8Srgb,
        Self::A2B10G10R10Unorm,
        Self::R16Sfloat,
        Self::R16G16B16A16Sfloat,
        Self::R32Uint,
        Self::R32Sint,
        Self::R32Sfloat,
        Self::R32G32Sfloat,
        Self::R32G32B32Sfloat,
        Self::R32G32B32A32Sfloat,
        Self::D16Unorm,
        Self::D32Sfloat,
    ];

    pub fn from_vulkan(number: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|&format| format as u32 == number)
    }

    /// The pixels of an image of this format, if there may be one.
    pub fn pixel(self) -> Option<PixelFormat> {
        Some(match self {
            Self::R8Unorm => PixelFormat::R8Unorm,
            Self::R8G8Unorm => PixelFormat::RG8Unorm,
            Self::R8G8B8A8Unorm => PixelFormat::RGBA8Unorm,
            Self::R8G8B8A8Srgb => PixelFormat::RGBA8UnormSrgb,
            Self::B8G8R8A8Unorm => PixelFormat::BGRA8Unorm,
            Self::B8G8R8A8Srgb => PixelFormat::BGRA8UnormSrgb,
            Self::A2B10G10R10Unorm => PixelFormat::RGB10A2Unorm,
            Self::R16Sfloat => PixelFormat::R16Float,
            Self::R16G16B16A16Sfloat => PixelFormat::RGBA16Float,
            Self::R32Sfloat => PixelFormat::R32Float,
            Self::R32G32B32A32Sfloat => PixelFormat::RGBA32Float,
            Self::D16Unorm => PixelFormat::Depth16Unorm,
            Self::D32Sfloat => PixelFormat::Depth32Float,
            _ => return None,
        })
    }

    /// A vertex attribute of this format, if there may be one, and its size in bytes.
    pub fn vertex(self) -> Option<(VertexFormat, u32)> {
        Some(match self {
            Self::R32Sfloat => (VertexFormat::Float, 4),
            Self::R32G32Sfloat => (VertexFormat::Float2, 8),
            Self::R32G32B32Sfloat => (VertexFormat::Float3, 12),
            Self::R32G32B32A32Sfloat => (VertexFormat::Float4, 16),
            Self::R8G8B8A8Uint => (VertexFormat::UChar4, 4),
            Self::R8G8B8A8Unorm => (VertexFormat::UChar4Normalized, 4),
            Self::R32Uint => (VertexFormat::UInt, 4),
            Self::R32Sint => (VertexFormat::Int, 4),
            _ => return None,
        })
    }

    pub fn is_depth(self) -> bool {
        matches!(self, Self::D16Unorm | Self::D32Sfloat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_is_found_by_its_number_and_is_good_for_something() {
        for format in Format::ALL {
            assert_eq!(Format::from_vulkan(format as u32), Some(format));
            assert!(format.pixel().is_some() || format.vertex().is_some(), "{format:?}");
        }
        assert_eq!(Format::from_vulkan(0), None);
    }
}
