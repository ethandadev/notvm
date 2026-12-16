//! Blob resources: memory the guest reaches directly, through a window in its address space that the adapter's
//! second BAR describes. Vulkan needs them for its command ring and for memory programs map.
//!
//! The window stays empty until the guest asks for a blob to be mapped; then that memory, ours or the renderer
//! process's, is put into the machine at the place asked for.
use super::*;
use crate::shared_memory::SharedMemory;
use crate::virgl::BlobArgs;
use notvm_hv::ffi::{HV_MEMORY_READ, HV_MEMORY_WRITE};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::Arc;

pub(super) const CMD_CREATE_BLOB: u32 = 0x10c;
pub(super) const CMD_MAP_BLOB: u32 = 0x208;
pub(super) const CMD_UNMAP_BLOB: u32 = 0x209;
pub(super) const RESP_MAP_INFO: u32 = 0x1106;

pub(super) const WINDOW_BAR: usize = 2;
/// All the blob memory a guest can have mapped at once, and all it can have on the host at once, mapped or not: the
/// memory is the Mac's. Every Vulkan allocation a program can map comes through here (on KosmicKrisp, which has one
/// kind of memory, that is nearly all of them), so games need GiBs: 0 A.D. ran out of the 256 MiB this once was.
/// Address space only; nothing is set aside until it is allocated.
pub(super) const WINDOW_SIZE: u64 = 4 << 30;

/// Blobs a guest can have at once, so that it cannot use up the host's mappings.
const MAX_BLOBS: usize = 4096;
/// `VIRTIO_GPU_BLOB_MEM_GUEST` and `..._HOST3D`.
const IN_GUEST: u32 = 1;
const ON_HOST: u32 = 2;
/// `VIRTIO_GPU_BLOB_FLAG_USE_MAPPABLE`.
const MAPPABLE: u32 = 1;
/// The guest's page: what blobs are sized and placed by.
const PAGE: u64 = 4096;
/// What a file starts with that stands for memory sent to the port; see the renderer's `vkr_apple_memory.c`.
const SENT: &[u8; 8] = b"NVMACH01";

/// The virtio capability that says where the window is: shared memory region 1, the whole of the BAR.
pub(super) fn window_capability() -> Vec<u8> {
    // Type, BAR, region, padding, offset, length, and the high halves of both.
    let mut capability = vec![8, WINDOW_BAR as u8, 1, 0, 0];
    for word in [0, WINDOW_SIZE as u32, 0, (WINDOW_SIZE >> 32) as u32] {
        capability.extend_from_slice(&word.to_le_bytes());
    }
    capability
}

/// The size of the window the guest was told of, as its configuration space has it. A machine suspended by a notvm
/// with another size cannot be resumed with this one: its driver and BAR addresses are for the old size.
pub(super) fn window_told(cfg: &PciConfig) -> Option<u64> {
    let mut at = cfg.read(0x34, 1) as usize;
    // The list is in the order it was made, so a damaged one that loops is cut off.
    for _ in 0..48 {
        if at == 0 {
            break;
        }
        // Vendor capability, shared memory type.
        if cfg.read(at, 1) == 9 && cfg.read(at + 3, 1) == 8 {
            return Some(cfg.read(at + 12, 4) | cfg.read(at + 20, 4) << 32);
        }
        at = cfg.read(at + 1, 1) as usize;
    }
    None
}

enum Memory {
    /// Sent to the port: GPU memory in the renderer process.
    Sent(Arc<SharedMemory>),
    /// A shared file, mapped here.
    File { pointer: *mut u8, size: usize },
}

// SAFETY: the pointer is to a mapping this structure owns, which any thread may use.
unsafe impl Send for Memory {}

impl Memory {
    fn pointer(&self) -> *mut u8 {
        match self {
            Memory::Sent(m) => m.pointer(),
            Memory::File { pointer, .. } => *pointer,
        }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        if let Memory::File { pointer, size } = *self {
            // SAFETY: the mapping made in `of`, which the guest no longer reaches.
            unsafe { libc::munmap(pointer.cast(), size) };
        }
    }
}

pub(super) struct Blob {
    size: u64,
    /// Made of host memory rather than the guest's own, so it counts against [`WINDOW_SIZE`].
    on_host: bool,
    memory: Option<Memory>,
    /// Where in the machine it is mapped.
    at: Option<u64>,
}

impl Blob {
    fn unmap(&mut self) {
        if let Some(at) = self.at.take() {
            if let Err(e) = notvm_hv::unmap_memory(at, self.size as usize) {
                eprintln!("[notvm] GPU memory: {e}");
            }
        }
    }
}

/// Whether the guest may have `size` more bytes of host memory in blobs, given those it has.
fn may_hold<'a>(blobs: impl Iterator<Item = &'a Blob>, size: u64) -> Result<(), u32> {
    let held: u64 = blobs.filter(|b| b.on_host).map(|b| b.size).sum();
    if held.saturating_add(size) > WINDOW_SIZE {
        return Err(ERR_NO_MEMORY);
    }
    Ok(())
}

/// The memory a blob's file stands for.
fn of(file: &File, size: u64, port: &mut MemoryPort) -> Option<Memory> {
    let mut start = [0u8; 16];
    file.read_exact_at(&mut start, 0).ok()?;
    if start[..8] == *SENT {
        let memory = port.take(u64::from_le_bytes(start[8..].try_into().ok()?))?;
        return (memory.size() as u64 >= size).then(|| Memory::Sent(Arc::new(memory)));
    }
    if file.metadata().ok()?.len() < size {
        return None;
    }
    // SAFETY: a new mapping of a file at least this long, at a place the kernel chooses.
    let pointer = unsafe {
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        libc::mmap(std::ptr::null_mut(), size as usize, prot, libc::MAP_SHARED, file.as_raw_fd(), 0)
    };
    (pointer != libc::MAP_FAILED).then_some(Memory::File { pointer: pointer.cast(), size: size as usize })
}

impl Engine {
    pub(super) fn create_blob(&mut self, gl: &mut Virgl, req: &[u8], context: u32) -> Result<(), u32> {
        let (id, memory, flags, count) = (le32(req, 24), le32(req, 28), le32(req, 32), le32(req, 36));
        let (blob_id, size) = (le64(req, 40), le64(req, 48));
        if !gl.has_vulkan() || !matches!(memory, IN_GUEST | ON_HOST) {
            return Err(ERR_PARAMETER);
        }
        if id == 0 || self.hosted.contains_key(&id) || self.blobs.contains_key(&id) {
            return Err(ERR_RESOURCE);
        }
        if self.blobs.len() >= MAX_BLOBS {
            return Err(ERR_NO_MEMORY);
        }
        if size == 0 || size > WINDOW_SIZE || size % PAGE != 0 {
            return Err(ERR_PARAMETER);
        }
        if memory == ON_HOST {
            may_hold(self.blobs.values(), size)?;
        }
        if count > MAX_BACKING_ENTRIES || req.len() < 56 + count as usize * 16 {
            return Err(ERR_PARAMETER);
        }
        let mut iov = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            let (addr, len) = (le64(req, 56 + i * 16), le32(req, 64 + i * 16) as usize);
            let Some(base) = self.ram.host_at(addr, len) else {
                return Err(ERR_PARAMETER);
            };
            iov.push(libc::iovec { iov_base: base as *mut libc::c_void, iov_len: len });
        }
        let args = BlobArgs { handle: id, context, memory, flags, id: blob_id, size, iov: std::ptr::null(), count: 0 };
        // SAFETY: the entries are in guest RAM, which outlives the resource.
        if !unsafe { gl.blob_create(args, iov) } {
            return Err(ERR_UNSPEC);
        }
        let shared = if memory == ON_HOST && flags & MAPPABLE != 0 {
            let found = gl.blob_file(id).zip(self.port.as_mut()).and_then(|(file, port)| of(&file, size, port));
            if found.is_none() {
                gl.resource_unref(id);
                return Err(ERR_UNSPEC);
            }
            if let Some(Memory::Sent(memory)) = &found {
                gl.set_pages(id, memory);
            }
            found
        } else {
            None
        };
        self.blobs.insert(id, Blob { size, on_host: memory == ON_HOST, memory: shared, at: None });
        Ok(())
    }

    pub(super) fn map_blob(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (id, offset) = (le32(req, 24), le64(req, 32));
        let window = self.window.load(Ordering::Acquire);
        let blob = self.blobs.get_mut(&id).ok_or(ERR_RESOURCE)?;
        let inside = offset.checked_add(blob.size).is_some_and(|end| end <= WINDOW_SIZE);
        if window == 0 || blob.at.is_some() || !inside || offset % PAGE != 0 {
            return Err(ERR_PARAMETER);
        }
        let memory = blob.memory.as_ref().ok_or(ERR_PARAMETER)?;
        let flags = HV_MEMORY_READ | HV_MEMORY_WRITE;
        // SAFETY: the memory is at least `size` long and is unmapped from the machine before it is let go.
        let mapped = unsafe { notvm_hv::map_memory(memory.pointer(), window + offset, blob.size as usize, flags) };
        mapped.map_err(|e| {
            eprintln!("[notvm] GPU memory: {e}");
            ERR_UNSPEC
        })?;
        blob.at = Some(window + offset);
        // Cached, as the memory is here; then padding.
        Ok([1u32, 0].iter().flat_map(|w| w.to_le_bytes()).collect())
    }

    pub(super) fn unmap_blob(&mut self, id: u32) -> Result<(), u32> {
        self.blobs.get_mut(&id).ok_or(ERR_RESOURCE)?.unmap();
        Ok(())
    }

    /// Forget blob `id`, taking it out of the machine first. False if there is none.
    pub(super) fn drop_blob(&mut self, id: u32) -> bool {
        self.blobs.remove(&id).map(|mut blob| blob.unmap()).is_some()
    }

    pub(super) fn unmap_all(&mut self) {
        self.blobs.values_mut().for_each(Blob::unmap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(size: u64, on_host: bool) -> Blob {
        Blob { size, on_host, memory: None, at: None }
    }

    #[test]
    fn host_memory_in_blobs_is_bounded() {
        let held = [blob(WINDOW_SIZE - PAGE, true), blob(WINDOW_SIZE, false)];
        assert_eq!(may_hold(held.iter(), PAGE), Ok(()));
        assert_eq!(may_hold(held.iter(), 2 * PAGE), Err(ERR_NO_MEMORY));
        assert_eq!(may_hold(held.iter(), u64::MAX), Err(ERR_NO_MEMORY));
    }

    #[test]
    fn the_capability_says_the_whole_window() {
        let mut cfg = PciConfig::new(0x1af4, 0x1050, 0x030000, 0x1af4, 16, 1);
        cfg.add_vendor_capability(&[1, 0, 0]);
        assert_eq!(window_told(&cfg), None);
        cfg.add_vendor_capability(&window_capability());
        assert_eq!(window_told(&cfg), Some(WINDOW_SIZE));
    }
}
