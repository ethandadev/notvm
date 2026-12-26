//! The bench program's pictures, from the guest's bytes to Metal and back through mapped memory.
//! The hashes are those `vkbench` prints through the Vulkan loader.

#![cfg(target_os = "macos")]

mod common;

use common::*;
use notvm_mtl::metal::Metal;
use notvm_venus_driver::CoreDriver;

fn write(guest: &Guest<Metal>, memory: u64, bytes: &[u8]) {
    let (address, size) = guest.map(memory);
    assert!(bytes.len() as u64 <= size);
    // SAFETY: `map` gives `size` bytes that live while the memory does, and nothing is submitted
    // while they are written. The crate under test has no `unsafe`, and the processor's view of
    // the memory is only an address.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len()) };
}

fn read(guest: &Guest<Metal>, memory: u64) -> Vec<u8> {
    let (address, size) = guest.map(memory);
    // SAFETY: as in `write`; the GPU is done with all that was submitted.
    unsafe { std::slice::from_raw_parts(address as *const u8, size as usize) }.to_vec()
}

#[test]
fn the_pictures_of_the_bench() {
    if Metal::new().is_err() {
        eprintln!("no GPU here: not tried");
        return;
    }
    let mut guest = Guest::new(CoreDriver::new(Box::new(Metal::new)));
    guest.must(&setup());
    write(&guest, VERTEX_MEMORY, &vertex_data());
    write(&guest, UNIFORM_MEMORY, &uniform_data());
    let rows = [
        (Row::Triangle, 0x359c_d55c_472e_8f83_u64),
        (Row::Draws(2000), 0x0d51_22dd_ee07_c0c3),
        (Row::Draws(10000), 0x5249_a82f_3474_c983),
    ];
    for (row, expected) in rows {
        guest.must(&frame(row));
        guest.finish();
        guest.must(&copy());
        guest.finish();
        let picture = read(&guest, READBACK_MEMORY);
        assert_eq!(hash(&picture), expected, "{row:?}");
    }
}

/// Whatever format and usage a guest names, the image is made or refused: Metal's validation
/// aborts on a texture that should not have been asked for.
#[test]
#[allow(clippy::needless_update)]
fn an_image_of_any_format_is_made_or_refused() {
    use notvm_venus::generated::*;
    if Metal::new().is_err() {
        eprintln!("no GPU here: not tried");
        return;
    }
    let mut guest = Guest::new(CoreDriver::new(Box::new(Metal::new)));
    guest.must(&setup());
    let memory = 0x1000;
    guest.must(&[Step {
        command: Command::AllocateMemory(Box::new(AllocateMemory {
            device: DEVICE,
            allocate_info: VkMemoryAllocateInfo { allocation_size: 1 << 20, ..Default::default() },
            memory,
            ..Default::default()
        })),
        reply: true,
    }]);
    let mut made = 0;
    let mut next = memory + 1;
    for format in 0..200 {
        for usage in [0x1, 0x4, 0x11, 0x21, 0x31] {
            let (image, view) = (next, next + 1);
            next += 2;
            let extent = VkExtent3D { width: 16, height: 16, depth: 1 };
            let create_info = VkImageCreateInfo {
                image_type: 1,
                format,
                extent,
                mip_levels: 1,
                array_layers: 1,
                samples: 1,
                usage,
                ..Default::default()
            };
            let command = Command::CreateImage(Box::new(CreateImage {
                device: DEVICE,
                create_info,
                image,
                ..Default::default()
            }));
            if guest.run(&[Step { command, reply: true }]) != [0] {
                continue;
            }
            made += 1;
            let bind = Command::BindImageMemory(Box::new(BindImageMemory {
                device: DEVICE,
                image,
                memory,
                memory_offset: 0,
                ..Default::default()
            }));
            let subresource_range =
                VkImageSubresourceRange { aspect_mask: 1, level_count: 1, layer_count: 1, ..Default::default() };
            let create_info =
                VkImageViewCreateInfo { image, view_type: 1, format, subresource_range, ..Default::default() };
            let see = Command::CreateImageView(Box::new(CreateImageView {
                device: DEVICE,
                create_info,
                view,
                ..Default::default()
            }));
            guest.run(&[Step { command: bind, reply: true }, Step { command: see, reply: true }]);
        }
    }
    assert!(made > 0, "not one image");
}
