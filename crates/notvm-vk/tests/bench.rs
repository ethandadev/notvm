//! The whole way of a frame, on the GPU that only remembers.

mod common;

use notvm_mtl::fake::Fake;
use notvm_vk::sync::Fence;
use notvm_vk::*;

#[test]
fn the_benchs_frame_runs_and_runs_again() {
    // What is in the memory does not matter to a GPU that does not draw.
    let scene = common::scene(Fake::new(), |_, _| {}).unwrap();
    let mut frame = scene.record(20).unwrap();
    let fence = Fence::new(false);
    for _ in 0..2 {
        let submit = Submit { waits: &[], commands: vec![&mut frame], signals: &[] };
        scene.device.submit(vec![submit], Some(&fence)).unwrap();
        assert_eq!(scene.device.wait_fences(&[&fence], true, 1_000_000_000), Ok(true));
        fence.reset();
    }
    assert_eq!(scene.device.queue().completed(), Ok(2));
    assert!(scene.device.map(scene.picture_memory).unwrap().1 >= 1280 * 720 * 4);
}

#[test]
fn a_command_buffer_goes_through_its_states() {
    let device = Device::new(Fake::new()).unwrap();
    let mut buffer = CommandBuffer::default();
    assert!(device.end(&mut buffer).is_err());
    device.begin(&mut buffer, true).unwrap();
    assert!(device.begin(&mut buffer, true).is_err());
    let submit =
        |buffer: &mut _| device.submit(vec![Submit { waits: &[], commands: vec![buffer], signals: &[] }], None);
    assert!(submit(&mut buffer).is_err());
    device.end(&mut buffer).unwrap();
    submit(&mut buffer).unwrap();
    assert!(submit(&mut buffer).is_err());
}

#[test]
fn ids_of_destroyed_objects_are_refused() {
    let device = Device::new(Fake::new()).unwrap();
    let buffer = device.create_buffer(&BufferDesc { size: 100 }).unwrap();
    let memory = device.allocate(100).unwrap();
    assert_eq!(device.bind_buffer(buffer, memory, 1 << 14), Err(Error::Range));
    assert_eq!(device.bind_buffer(buffer, memory, 8), Err(Error::Invalid("buffer binding")));
    device.bind_buffer(buffer, memory, 32).unwrap();
    device.free(memory).unwrap();
    assert_eq!(device.map(memory), Err(Error::Stale));
    device.destroy_buffer(buffer).unwrap();
    assert_eq!(device.destroy_buffer(buffer), Err(Error::Stale));
}
