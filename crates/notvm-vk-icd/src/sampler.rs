//! Samplers.

use ash::vk;
use notvm_vk::{Address, Border, Compare, Filter, SamplerDesc};

use crate::device::device;
use crate::handle::*;

fn filter(of: vk::Filter) -> VkResult<Filter> {
    match of {
        vk::Filter::NEAREST => Ok(Filter::Nearest),
        vk::Filter::LINEAR => Ok(Filter::Linear),
        _ => Err(REFUSED),
    }
}

fn address(of: vk::SamplerAddressMode) -> VkResult<Address> {
    Ok(match of {
        vk::SamplerAddressMode::REPEAT => Address::Repeat,
        vk::SamplerAddressMode::MIRRORED_REPEAT => Address::MirrorRepeat,
        vk::SamplerAddressMode::CLAMP_TO_EDGE => Address::ClampToEdge,
        vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE => Address::MirrorClampToEdge,
        vk::SamplerAddressMode::CLAMP_TO_BORDER => Address::ClampToBorder,
        _ => return Err(REFUSED),
    })
}

pub fn compare(of: vk::CompareOp) -> VkResult<Compare> {
    Ok(match of {
        vk::CompareOp::NEVER => Compare::Never,
        vk::CompareOp::LESS => Compare::Less,
        vk::CompareOp::EQUAL => Compare::Equal,
        vk::CompareOp::LESS_OR_EQUAL => Compare::LessEqual,
        vk::CompareOp::GREATER => Compare::Greater,
        vk::CompareOp::NOT_EQUAL => Compare::NotEqual,
        vk::CompareOp::GREATER_OR_EQUAL => Compare::GreaterEqual,
        vk::CompareOp::ALWAYS => Compare::Always,
        _ => return Err(REFUSED),
    })
}

/// The core's description of a sampler. A bias of the level, flags and whatever a chain adds are
/// refused.
fn desc(info: &vk::SamplerCreateInfo<'_>) -> VkResult<SamplerDesc> {
    if !info.flags.is_empty() || !info.p_next.is_null() || info.mip_lod_bias != 0.0 {
        return Err(REFUSED);
    }
    let mip = match info.mipmap_mode {
        vk::SamplerMipmapMode::NEAREST => Filter::Nearest,
        vk::SamplerMipmapMode::LINEAR => Filter::Linear,
        _ => return Err(REFUSED),
    };
    // Vulkan says "no mipmaps" only as NEAREST, and the core takes pixel coordinates only without.
    let normalized = info.unnormalized_coordinates == vk::FALSE;
    if !normalized && mip != Filter::Nearest {
        return Err(REFUSED);
    }
    let border = match info.border_color {
        vk::BorderColor::FLOAT_TRANSPARENT_BLACK | vk::BorderColor::INT_TRANSPARENT_BLACK => Border::TransparentBlack,
        vk::BorderColor::FLOAT_OPAQUE_BLACK | vk::BorderColor::INT_OPAQUE_BLACK => Border::OpaqueBlack,
        vk::BorderColor::FLOAT_OPAQUE_WHITE | vk::BorderColor::INT_OPAQUE_WHITE => Border::OpaqueWhite,
        _ => return Err(REFUSED),
    };
    let anisotropy = if info.anisotropy_enable == vk::FALSE { 1.0 } else { info.max_anisotropy.clamp(1.0, 16.0) };
    Ok(SamplerDesc {
        min: filter(info.min_filter)?,
        mag: filter(info.mag_filter)?,
        mip: normalized.then_some(mip),
        address: [address(info.address_mode_u)?, address(info.address_mode_v)?, address(info.address_mode_w)?],
        border,
        min_lod: info.min_lod,
        max_lod: info.max_lod,
        anisotropy: anisotropy as u8,
        compare: (info.compare_enable != vk::FALSE).then(|| compare(info.compare_op)).transpose()?,
        normalized,
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_sampler(
    handle_: vk::Device,
    info: *const vk::SamplerCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Sampler,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Sampler::null();
        *out = handle(device.core.create_sampler(&desc(info)?).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_sampler(
    handle: vk::Device,
    sampler: vk::Sampler,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_sampler(id(sampler)).ok()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sampler_of_vulkan_in_the_words_of_the_core() {
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_anisotropy(8.0)
            .max_lod(vk::LOD_CLAMP_NONE)
            .border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE);
        let made = desc(&info).unwrap();
        assert_eq!((made.min, made.mag, made.mip), (Filter::Nearest, Filter::Linear, Some(Filter::Nearest)));
        assert_eq!(made.address, [Address::ClampToEdge, Address::Repeat, Address::Repeat]);
        assert_eq!((made.anisotropy, made.compare, made.normalized), (1, None, true));
        assert_eq!(made.border, Border::OpaqueWhite);
        let both = info.anisotropy_enable(true).compare_enable(true).compare_op(vk::CompareOp::LESS);
        let made = desc(&both).unwrap();
        assert_eq!((made.anisotropy, made.compare), (8, Some(Compare::Less)));
        assert_eq!(desc(&info.mip_lod_bias(1.0)), Err(REFUSED));
        let pixels = desc(&info.unnormalized_coordinates(true)).unwrap();
        assert_eq!((pixels.mip, pixels.normalized), (None, false));
        let levels = info.unnormalized_coordinates(true).mipmap_mode(vk::SamplerMipmapMode::LINEAR);
        assert_eq!(desc(&levels), Err(REFUSED));
    }
}
