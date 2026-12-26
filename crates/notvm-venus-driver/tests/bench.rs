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
