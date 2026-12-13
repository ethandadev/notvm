//! Device models exposed to the guest.
pub mod balloon;
pub mod battery;
pub mod chipset;
pub mod dylib;
pub mod e1000;
pub mod flash;
#[cfg(test)]
mod fuzz;
pub mod hda;
pub mod image;
pub mod irqline;
pub mod libusb;
pub mod msix;
pub mod nvme;
pub mod pci;
pub mod pl011;
pub mod pl031;
pub mod shared_memory;
pub mod tpm;
pub mod usb_camera;
pub mod usb_disk;
pub mod usb_display;
pub mod usb_net;
pub mod virgl;
pub mod virtio;
pub mod virtio_gpu;
pub mod virtiofs;
pub mod xhci;
