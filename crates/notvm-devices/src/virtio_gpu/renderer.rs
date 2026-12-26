//! What the adapter asks of the renderer. A trait, so that tests can put a stand-in where virglrenderer and the Mac's
//! GPU are, and throw at the adapter whatever a guest might.
use crate::shared_memory::SharedMemory;
use crate::virgl::{BlobArgs, ResourceArgs, Transfer, Virgl};
use notvm_core::surface::Surface;
use std::sync::Arc;

/// Each does what the method of [`Virgl`] with its name does.
pub(super) trait Renderer {
    fn has_vulkan(&self) -> bool;
    fn is_vulkan(&self, context: u32) -> bool;
    fn vulkan_in_use(&self) -> bool;
    fn caps(&mut self, set: u32) -> (u32, Vec<u8>);
    fn context_create(&mut self, id: u32, name: &[u8]) -> bool;
    fn vulkan_context_create(&mut self, id: u32, name: &[u8]) -> bool;
    fn context_destroy(&mut self, id: u32);
    fn context_attach(&mut self, context: u32, resource: u32);
    fn context_detach(&mut self, context: u32, resource: u32);
    fn context_fence(&mut self, context: u32, timeline: u32, fence: u64) -> bool;
    fn finished_fences(&mut self) -> Vec<(u32, u32, u64)>;
    fn submit(&mut self, context: u32, commands: &mut [u32]) -> bool;
    fn resource_create(&mut self, args: ResourceArgs) -> bool;
    fn resource_unref(&mut self, id: u32);
    fn is_attached(&self, id: u32) -> bool;
    fn detach(&mut self, id: u32);
    fn upload(&mut self, t: Transfer) -> bool;
    fn download(&mut self, t: Transfer, into: Option<&mut [u32]>) -> bool;
    fn read_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32)) -> Option<Vec<u8>>;
    fn write_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32), contents: &[u8]) -> bool;
    fn set_pages(&mut self, id: u32, memory: &Arc<SharedMemory>);
    fn blob_file(&mut self, id: u32) -> Option<std::fs::File>;
    fn present(&mut self, resource: u32, x: u32, y: u32, surface: &Surface) -> bool;
    fn mark(&self) -> u64;
    fn reached(&mut self, mark: u64) -> bool;
    fn finish(&mut self);
    /// # Safety
    /// As [`Virgl::attach`].
    unsafe fn attach(&mut self, id: u32, iov: Vec<libc::iovec>) -> bool;
    /// # Safety
    /// As [`Virgl::blob_create`].
    unsafe fn blob_create(&mut self, args: BlobArgs, iov: Vec<libc::iovec>) -> bool;
}

impl Renderer for Virgl {
    fn has_vulkan(&self) -> bool {
        Virgl::has_vulkan(self)
    }

    fn is_vulkan(&self, context: u32) -> bool {
        Virgl::is_vulkan(self, context)
    }

    fn vulkan_in_use(&self) -> bool {
        Virgl::vulkan_in_use(self)
    }

    fn caps(&mut self, set: u32) -> (u32, Vec<u8>) {
        Virgl::caps(self, set)
    }

    fn context_create(&mut self, id: u32, name: &[u8]) -> bool {
        Virgl::context_create(self, id, name)
    }

    fn vulkan_context_create(&mut self, id: u32, name: &[u8]) -> bool {
        Virgl::vulkan_context_create(self, id, name)
    }

    fn context_destroy(&mut self, id: u32) {
        Virgl::context_destroy(self, id)
    }

    fn context_attach(&mut self, context: u32, resource: u32) {
        Virgl::context_attach(self, context, resource)
    }

    fn context_detach(&mut self, context: u32, resource: u32) {
        Virgl::context_detach(self, context, resource)
    }

    fn context_fence(&mut self, context: u32, timeline: u32, fence: u64) -> bool {
        Virgl::context_fence(self, context, timeline, fence)
    }

    fn finished_fences(&mut self) -> Vec<(u32, u32, u64)> {
        Virgl::finished_fences(self)
    }

    fn submit(&mut self, context: u32, commands: &mut [u32]) -> bool {
        Virgl::submit(self, context, commands)
    }

    fn resource_create(&mut self, args: ResourceArgs) -> bool {
        Virgl::resource_create(self, args)
    }

    fn resource_unref(&mut self, id: u32) {
        Virgl::resource_unref(self, id)
    }

    fn is_attached(&self, id: u32) -> bool {
        Virgl::is_attached(self, id)
    }

    fn detach(&mut self, id: u32) {
        Virgl::detach(self, id)
    }

    fn upload(&mut self, t: Transfer) -> bool {
        Virgl::upload(self, t)
    }

    fn download(&mut self, t: Transfer, into: Option<&mut [u32]>) -> bool {
        Virgl::download(self, t, into)
    }

    fn read_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32)) -> Option<Vec<u8>> {
        Virgl::read_layer(self, id, level, layer, size)
    }

    fn write_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32), contents: &[u8]) -> bool {
        Virgl::write_layer(self, id, level, layer, size, contents)
    }

    fn set_pages(&mut self, id: u32, memory: &Arc<SharedMemory>) {
        Virgl::set_pages(self, id, memory)
    }

    fn blob_file(&mut self, id: u32) -> Option<std::fs::File> {
        Virgl::blob_file(self, id)
    }

    fn present(&mut self, resource: u32, x: u32, y: u32, surface: &Surface) -> bool {
        Virgl::present(self, resource, x, y, surface)
    }

    fn mark(&self) -> u64 {
        Virgl::mark(self)
    }

    fn reached(&mut self, mark: u64) -> bool {
        Virgl::reached(self, mark)
    }

    fn finish(&mut self) {
        Virgl::finish(self)
    }

    unsafe fn attach(&mut self, id: u32, iov: Vec<libc::iovec>) -> bool {
        // SAFETY: the caller's promise is the one asked for.
        unsafe { Virgl::attach(self, id, iov) }
    }

    unsafe fn blob_create(&mut self, args: BlobArgs, iov: Vec<libc::iovec>) -> bool {
        // SAFETY: as above.
        unsafe { Virgl::blob_create(self, args, iov) }
    }
}
