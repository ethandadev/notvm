//! Draws the same frames on any Vulkan driver, and compares times and pictures
//! (`docs/own-vulkan-plan.md`). **A stub:** it draws nothing yet.

use ash::vk;

/// The size of the picture that every row draws.
const EXTENT: vk::Extent2D = vk::Extent2D { width: 1280, height: 720 };

fn main() {
    eprintln!("vkbench: not written yet ({}x{})", EXTENT.width, EXTENT.height);
    std::process::exit(2);
}
