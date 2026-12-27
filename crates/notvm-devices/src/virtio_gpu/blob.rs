//! Blob resources: memory the guest reaches directly, through a window in its address space that the adapter's
//! second BAR describes. Vulkan needs them for its command ring and for memory programs map.
//!
//! The window stays empty until the guest asks for a blob to be mapped; then that memory, ours or the renderer
//! process's, is put into the machine at the place asked for.
use super::renderer::Renderer;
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
pub(super) const CMD_SET_SCANOUT_BLOB: u32 = 0x10d;
/// Its header, rectangle, scanout, resource, size, format, padding, and four strides and offsets.
const SET_SCANOUT_BLOB_SIZE: usize = 96;

pub(super) const WINDOW_BAR: usize = 2;
/// All the blob memory a guest can have mapped at once, and all it can have on the host at once, mapped or not: the
/// memory is the Mac's. Every Vulkan allocation a program can map comes through here (on KosmicKrisp, which has one
/// kind of memory, that is nearly all of them), so games need GiBs: 0 A.D. ran out of the 256 MiB this once was.
/// Address space only; nothing is set aside until it is allocated.
pub(super) const WINDOW_SIZE: u64 = 4 << 30;
/// What the renderer says the graphics memory is, and gives the guest's programs in all. Less than the window, because
/// the driver's command rings, its pools and pictures of the 2D kind are in there too: with the whole of it told, the
/// last 256 MiB a program allocated could not be mapped.
const HEAP_SIZE: u64 = WINDOW_SIZE - (256 << 20);

/// The most graphics memory a machine of this hardware revision is told of; none for one from before that was limited,
/// which goes on being told of the driver's own heap.
pub(super) fn heap_limit(hardware: u32) -> Option<u64> {
    (hardware >= notvm_core::hardware::V1_4).then_some(HEAP_SIZE)
}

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
    /// The guest memory a blob made of it is, as addresses and lengths.
    backing: Vec<(u64, u32)>,
}

/// How the pixels of a blob shown on the screen lie in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Picture {
    offset: u64,
    stride: u64,
    width: u32,
    height: u32,
    /// Red and blue swapped relative to the window's `0x00RRGGBB`.
    rgb: bool,
}

impl Picture {
    /// The picture a `SET_SCANOUT_BLOB` describes. Only the first plane counts: the formats taken have one.
    fn of(req: &[u8]) -> Result<Picture, u32> {
        let (width, height, format) = (le32(req, 48), le32(req, 52), le32(req, 56));
        let rgb = match format {
            1..=2 => false,   // B8G8R8A8, B8G8R8X8
            67 | 134 => true, // R8G8B8A8, R8G8B8X8
            _ => return Err(ERR_PARAMETER),
        };
        let (stride, offset) = (u64::from(le32(req, 64)), u64::from(le32(req, 80)));
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) || stride < u64::from(width) * 4 {
            return Err(ERR_PARAMETER);
        }
        Ok(Picture { offset, stride, width, height, rgb })
    }

    /// Where in the blob the byte after the last pixel is. Every part is at most 32 bits or `MAX_SIDE`.
    fn end(&self) -> u64 {
        self.offset + self.stride * u64::from(self.height - 1) + u64::from(self.width) * 4
    }
}

impl Blob {
    /// How many bytes from the start of the blob can be read here: none of host memory that was not made mappable.
    fn readable(&self) -> u64 {
        match &self.memory {
            Some(_) => self.size,
            None if !self.on_host => self.size.min(self.backing.iter().map(|&(_, len)| u64::from(len)).sum()),
            None => 0,
        }
    }

    /// Copy `out.len()` bytes starting `at` bytes into the blob. False if they are not all readable.
    fn read(&self, ram: &GuestRam, at: u64, out: &mut [u8]) -> bool {
        if at.checked_add(out.len() as u64).is_none_or(|end| end > self.readable()) {
            return false;
        }
        match &self.memory {
            // SAFETY: the memory is at least `size` long, which the bytes are within. The guest and the renderer may
            // write it meanwhile, as they may guest RAM; any byte is a valid one.
            Some(m) => unsafe {
                std::ptr::copy_nonoverlapping(m.pointer().add(at as usize), out.as_mut_ptr(), out.len())
            },
            None => read_backing(ram, &self.backing, at, out),
        }
        true
    }

    /// How many pieces of guest memory it is made of.
    pub(super) fn pieces(&self) -> usize {
        self.backing.len()
    }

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
    pub(super) fn create_blob(&mut self, gl: &mut dyn Renderer, req: &[u8], context: u32) -> Result<(), u32> {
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
        // Host memory has no pieces of the guest's: the list would be kept and never counted.
        if memory == ON_HOST && count != 0 {
            return Err(ERR_PARAMETER);
        }
        self.may_back(id, count as usize)?;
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
        let backing = match memory {
            IN_GUEST => (0..count as usize).map(|i| (le64(req, 56 + i * 16), le32(req, 64 + i * 16))).collect(),
            _ => Vec::new(),
        };
        self.blobs.insert(id, Blob { size, on_host: memory == ON_HOST, memory: shared, at: None, backing });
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
        // The guest chose where the window is, which can be at the very end of the address space.
        let at = window.checked_add(offset).ok_or(ERR_PARAMETER)?;
        let memory = blob.memory.as_ref().ok_or(ERR_PARAMETER)?;
        let flags = HV_MEMORY_READ | HV_MEMORY_WRITE;
        // SAFETY: the memory is at least `size` long and is unmapped from the machine before it is let go.
        let mapped = unsafe { notvm_hv::map_memory(memory.pointer(), at, blob.size as usize, flags) };
        mapped.map_err(|e| {
            eprintln!("[notvm] GPU memory: {e}");
            ERR_UNSPEC
        })?;
        blob.at = Some(at);
        // Cached, as the memory is here; then padding.
        Ok([1u32, 0].iter().flat_map(|w| w.to_le_bytes()).collect())
    }

    pub(super) fn unmap_blob(&mut self, id: u32) -> Result<(), u32> {
        self.blobs.get_mut(&id).ok_or(ERR_RESOURCE)?.unmap();
        Ok(())
    }

    /// Show a blob on the screen, as `SET_SCANOUT` shows a picture. The guest flushes what it wants seen.
    pub(super) fn set_scanout_blob(&mut self, req: &[u8]) -> Result<(), u32> {
        if req.len() < SET_SCANOUT_BLOB_SIZE {
            return Err(ERR_PARAMETER);
        }
        let (area, m, id) = (rect(req, 24), le32(req, 40) as usize, le32(req, 44));
        if m >= self.monitors.len() {
            return Err(ERR_PARAMETER);
        }
        if id == 0 {
            self.blank(m);
            return Ok(());
        }
        let blob = self.blobs.get(&id).ok_or(ERR_RESOURCE)?;
        let picture = Picture::of(req)?;
        let view = area.clip(picture.width, picture.height);
        // A rectangle that had to be cut down was not inside the picture.
        if view.w == 0 || view.h == 0 || (view.w, view.h) != (area.w, area.h) || picture.end() > blob.readable() {
            return Err(ERR_PARAMETER);
        }
        // A page flip must not blank the screen first.
        if self.monitors[m].scanout.is_some_and(|(_, old)| (old.w, old.h) != (view.w, view.h)) {
            self.blank(m);
        }
        // Frames of the GPU's that are still on their way would come after this picture.
        self.held.retain(|(_, held)| !matches!(held, Held::Frame(to, _) if *to == m));
        let monitor = &mut self.monitors[m];
        monitor.screen.set_picture_size(view.w, view.h);
        monitor.screen.set_source(id, view.x, view.y);
        monitor.scanout = Some((id, view));
        monitor.picture = Some(picture);
        Ok(())
    }

    /// Copy the changed part of blob `id` to the screens that show it.
    pub(super) fn flush_blob(&mut self, area: Rect, id: u32) -> Result<(), u32> {
        for m in self.showing(id) {
            self.copy_blob(m, area)?;
        }
        Ok(())
    }

    /// Copy the changed part of the blob monitor `m` shows to its screen.
    fn copy_blob(&mut self, m: usize, area: Rect) -> Result<(), u32> {
        let monitor = &self.monitors[m];
        let (Some((id, view)), Some(picture)) = (monitor.scanout, monitor.picture) else { return Ok(()) };
        let blob = self.blobs.get(&id).ok_or(ERR_RESOURCE)?;
        // A whole frame of the GPU's on the screen is replaced whole, or the rest of the picture would be black.
        let area = if monitor.screen.surface().is_some() { view } else { area.clip(picture.width, picture.height) };
        let (x0, y0) = (area.x.max(view.x), area.y.max(view.y));
        let (x1, y1) = ((area.x + area.w).min(view.x + view.w), (area.y + area.h).min(view.y + view.h));
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let mut row = vec![0u8; (x1 - x0) as usize * 4];
        let mut pixels = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize);
        for y in y0..y1 {
            let at = picture.offset + u64::from(y) * picture.stride + u64::from(x0) * 4;
            if !blob.read(&self.ram, at, &mut row) {
                return Err(ERR_PARAMETER);
            }
            pixels.extend(row.as_chunks::<4>().0.iter().map(|b| {
                let p = u32::from_le_bytes(*b);
                let p = if picture.rgb { swap_red_blue(p) } else { p };
                p & 0x00ff_ffff
            }));
        }
        monitor.screen.write_scanout(x0 - view.x, y0 - view.y, x1 - x0, &pixels);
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
        Blob { size, on_host, memory: None, at: None, backing: Vec::new() }
    }

    const BASE: u64 = 0x1_0000_0000;

    /// An adapter without a renderer, with a screen of 4 by 2.
    fn adapter() -> (VirtioGpu, Arc<GuestRam>, Arc<Framebuffer>) {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let screen = Arc::new(Framebuffer::new(4, 2));
        let gpu = VirtioGpu::with_irq(ram.clone(), screen.clone(), Box::new(|_| {}), false);
        (gpu, ram, screen)
    }

    /// A `SET_SCANOUT_BLOB`: rectangle, scanout, resource, width, height, format, stride and offset.
    fn show(area: [u32; 4], id: u32, size: [u32; 2], format: u32, stride: u32, offset: u32) -> Vec<u8> {
        let mut req = vec![0; 24];
        req[..4].copy_from_slice(&CMD_SET_SCANOUT_BLOB.to_le_bytes());
        let words = [&area[..], &[0, id], &size, &[format, 0, stride, 0, 0, 0, offset, 0, 0, 0]].concat();
        words.iter().for_each(|w| req.extend_from_slice(&w.to_le_bytes()));
        req
    }

    /// A blob of the guest's memory at `BASE`, in two pieces that split a pixel.
    fn in_guest(size: u64) -> Blob {
        Blob { backing: vec![(BASE, 6), (BASE + 0x100, size as u32 - 6)], ..blob(size, false) }
    }

    /// Put `bytes` where `in_guest` has its memory.
    fn fill(ram: &GuestRam, bytes: &[u8]) {
        ram.write(BASE, &bytes[..6]);
        ram.write(BASE + 0x100, &bytes[6..]);
    }

    fn picture(screen: &Framebuffer) -> Vec<u32> {
        let mut p = Vec::new();
        screen.read_pixels(&mut p);
        p
    }

    /// Eight bytes before the picture, then two rows of four pixels with two pixels of padding each.
    fn padded(ram: &GuestRam) {
        let mut bytes = vec![0xeeu8; 4096];
        for y in 0..2u32 {
            for x in 0..4u32 {
                let at = 8 + (y * 24 + x * 4) as usize;
                bytes[at..at + 4].copy_from_slice(&(0xff00_0000 | (y * 4 + x)).to_le_bytes());
            }
        }
        fill(ram, &bytes);
    }

    #[test]
    fn only_a_machine_of_the_newest_hardware_is_told_of_the_memory_it_can_map() {
        use notvm_core::hardware::{V0_9, V1_0, V1_1, V1_2, V1_4};
        for older in [V0_9, V1_0, V1_1, V1_2] {
            assert_eq!(heap_limit(older), None, "revision {older}");
        }
        let told = heap_limit(V1_4).unwrap();
        assert!((3 << 30..WINDOW_SIZE).contains(&told), "{told}");
    }

    #[test]
    fn a_picture_left_by_a_vulkan_program_is_not_called_a_running_one() {
        let (gpu, _ram, _screen) = adapter();
        let mut gl = super::super::fuzzing::StandIn::willing();
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, blob(4096, true));
        let mut refused = |gl: &mut dyn Renderer| e.save_3d(gl, &mut notvm_core::state::Writer::default()).unwrap_err();
        assert!(refused(&mut gl).contains("has ended"));
        assert!(gl.vulkan_context_create(1, b"vkcube"));
        assert!(refused(&mut gl).starts_with("quit the programs that use Vulkan"));
    }

    #[test]
    fn a_blob_is_shown_with_its_stride_and_offset() {
        let (gpu, ram, screen) = adapter();
        padded(&ram);
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(4096));
        e.set_scanout_blob(&show([0, 0, 4, 2], 1, [4, 2], 2, 24, 8)).unwrap();
        assert_eq!(picture(&screen), [0; 8], "nothing shows before a flush");
        e.flush_blob(Rect { x: 0, y: 0, w: 4, h: 2 }, 1).unwrap();
        assert_eq!(picture(&screen), [0, 1, 2, 3, 4, 5, 6, 7]);

        // Only what is flushed changes.
        ram.write(BASE + 0x100 + 8 - 6 + 24 + 4, &0x55u32.to_le_bytes());
        ram.write(BASE + 0x100 + 8 - 6 + 24 + 8, &0x66u32.to_le_bytes());
        e.flush_blob(Rect { x: 1, y: 1, w: 1, h: 1 }, 1).unwrap();
        assert_eq!(picture(&screen), [0, 1, 2, 3, 4, 0x55, 6, 7]);
        // A flush of everything and more is cut to the picture, and one of another resource does nothing.
        e.flush_blob(Rect { x: 0, y: 0, w: u32::MAX, h: u32::MAX }, 9).unwrap();
        e.flush_blob(Rect { x: 0, y: 0, w: u32::MAX, h: u32::MAX }, 1).unwrap();
        assert_eq!(picture(&screen), [0, 1, 2, 3, 4, 0x55, 0x66, 7]);
    }

    #[test]
    fn part_of_a_blob_can_be_shown_and_red_and_blue_swapped() {
        let (gpu, ram, screen) = adapter();
        let mut bytes = vec![0u8; 4096];
        bytes[..16].copy_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]);
        fill(&ram, &bytes);
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(4096));
        // The right half of a picture of 4 by 1, in R8G8B8A8.
        e.set_scanout_blob(&show([2, 0, 2, 1], 1, [4, 1], 67, 16, 0)).unwrap();
        e.flush_blob(Rect { x: 0, y: 0, w: 4, h: 1 }, 1).unwrap();
        assert_eq!(screen.picture_size(), (2, 1));
        assert_eq!(picture(&screen), [0x070809, 0x0a0b0c]);
    }

    #[test]
    fn a_blob_scanout_that_does_not_fit_is_refused() {
        let (gpu, _, screen) = adapter();
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(4096));
        let all = [0, 0, 4, 2];
        let max = u32::MAX;
        let cases = [
            (show(all, 7, [4, 2], 2, 16, 0), ERR_RESOURCE),
            (show(all, 1, [4, 2], 3, 16, 0), ERR_PARAMETER),
            (show(all, 1, [0, 2], 2, 16, 0), ERR_PARAMETER),
            (show(all, 1, [4, 0], 2, 16, 0), ERR_PARAMETER),
            (show(all, 1, [MAX_SIDE + 1, 2], 2, max, 0), ERR_PARAMETER),
            (show(all, 1, [4, max], 2, 16, 0), ERR_PARAMETER),
            // A row does not fit in its stride.
            (show(all, 1, [4, 2], 2, 15, 0), ERR_PARAMETER),
            // The rectangle is empty or not inside the picture.
            (show([0, 0, 0, 2], 1, [4, 2], 2, 16, 0), ERR_PARAMETER),
            (show([1, 0, 4, 2], 1, [4, 2], 2, 16, 0), ERR_PARAMETER),
            (show([max, max, max, max], 1, [4, 2], 2, 16, 0), ERR_PARAMETER),
            // The last pixel is past the end of the blob.
            (show(all, 1, [4, 2], 2, 16, 4096 - 31), ERR_PARAMETER),
            (show(all, 1, [4, 2], 2, 4096, 0), ERR_PARAMETER),
            (show(all, 1, [4, 2], 2, max, max), ERR_PARAMETER),
            (show(all, 1, [4, 2], 2, 16, 0)[..95].to_vec(), ERR_PARAMETER),
        ];
        for (i, (req, error)) in cases.iter().enumerate() {
            assert_eq!(e.set_scanout_blob(req), Err(*error), "case {i}");
        }
        let mut second = show(all, 1, [4, 2], 2, 16, 0);
        second[40] = 1; // there is one scanout
        assert_eq!(e.set_scanout_blob(&second), Err(ERR_PARAMETER));
        assert_eq!(e.monitors[0].scanout.map(|s| s.0), None);
        assert_eq!(screen.changes(), None, "the screen was not touched");
        // Up to the last byte of the blob is inside it.
        assert_eq!(e.set_scanout_blob(&show(all, 1, [4, 2], 2, 16, 4096 - 32)), Ok(()));
    }

    #[test]
    fn a_blob_after_a_frame_of_the_gpus_is_drawn_whole() {
        let (gpu, ram, screen) = adapter();
        padded(&ram);
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(4096));
        e.set_scanout_blob(&show([0, 0, 4, 2], 1, [4, 2], 2, 24, 8)).unwrap();
        screen.present(Arc::new(Surface::new(4, 2).unwrap()));
        // One pixel is flushed, but the rest of the frame before is not there to keep.
        e.flush_blob(Rect { x: 0, y: 0, w: 1, h: 1 }, 1).unwrap();
        assert_eq!(picture(&screen), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn a_blob_that_cannot_be_read_is_not_shown() {
        let (gpu, _, _) = adapter();
        let mut e = gpu.engine.lock().unwrap();
        // Host memory that was not made mappable, and guest memory shorter than the blob says it is.
        e.blobs.insert(1, blob(4096, true));
        e.blobs.insert(2, Blob { backing: vec![(BASE, 16)], ..blob(4096, false) });
        assert_eq!(e.set_scanout_blob(&show([0, 0, 4, 2], 1, [4, 2], 2, 16, 0)), Err(ERR_PARAMETER));
        assert_eq!(e.set_scanout_blob(&show([0, 0, 4, 2], 2, [4, 2], 2, 16, 0)), Err(ERR_PARAMETER));
        assert_eq!(e.set_scanout_blob(&show([0, 0, 4, 1], 2, [4, 1], 2, 16, 0)), Ok(()));
    }

    #[test]
    fn host_memory_of_a_blob_is_read_within_its_bounds() {
        let (gpu, _, screen) = adapter();
        let file = scratch_file(&[[7u8, 0, 0, 0]; 1024].concat());
        let mut port = MemoryPort::new().unwrap();
        let memory = of(&file, 4096, &mut port).unwrap();
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, Blob { memory: Some(memory), ..blob(4096, true) });
        e.set_scanout_blob(&show([0, 0, 4, 2], 1, [4, 2], 1, 16, 4096 - 32)).unwrap();
        e.flush_blob(Rect { x: 0, y: 0, w: 4, h: 2 }, 1).unwrap();
        assert_eq!(picture(&screen), [7; 8]);
        let mut out = [0; 8];
        assert!(!e.blobs[&1].read(&e.ram, 4092, &mut out));
        assert!(!e.blobs[&1].read(&e.ram, u64::MAX, &mut out));
    }

    #[test]
    fn the_screen_goes_black_when_the_blob_on_it_goes() {
        let (gpu, ram, screen) = adapter();
        fill(&ram, &[0x11; 4096]);
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(4096));
        let on = show([0, 0, 4, 2], 1, [4, 2], 2, 16, 0);
        let all = Rect { x: 0, y: 0, w: 4, h: 2 };
        e.set_scanout_blob(&on).unwrap();
        e.flush_blob(all, 1).unwrap();
        assert_eq!(picture(&screen), [0x11_1111; 8]);
        e.set_scanout_blob(&show([0; 4], 0, [0, 0], 0, 0, 0)).unwrap();
        assert_eq!(picture(&screen), [0; 8]);
        // Nothing is shown until the guest asks again.
        e.flush_blob(all, 1).unwrap();
        assert_eq!(picture(&screen), [0; 8]);
    }

    #[test]
    fn survives_any_blob_scanout_the_guest_names() {
        use crate::fuzz::Rng;
        let (gpu, _, screen) = adapter();
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, in_guest(8192));
        e.blobs.insert(2, blob(4096, true));
        // Pieces of guest memory that are not there.
        e.blobs.insert(3, Blob { backing: vec![(0, 4096), (u64::MAX, u32::MAX)], ..blob(8192, false) });
        let (mut rng, mut shown) = (Rng::new(1), 0);
        for _ in 0..20_000 {
            let mut small = |below: u64| {
                if rng.below(16) == 0 {
                    rng.value() as u32
                } else {
                    rng.below(below) as u32
                }
            };
            let (id, size) = (small(5), [small(70).saturating_add(1), small(70).saturating_add(1)]);
            // Mostly the whole picture, or nothing much would be taken.
            let area =
                if small(4) == 0 { [small(70), small(70), small(70), small(70)] } else { [0, 0, size[0], size[1]] };
            let (format, stride, offset) = (small(3), small(400), small(100));
            let mut req = show(area, id, size, format, stride, offset);
            if small(32) == 0 {
                req.truncate(small(96) as usize);
            }
            shown += u32::from(e.set_scanout_blob(&req).is_ok() && id != 0);
            let area = Rect { x: small(70), y: small(70), w: small(70), h: small(70) };
            let _ = e.flush_blob(area, small(5));
        }
        assert!(shown > 100, "only {shown} pictures were taken, so little was tried");
        picture(&screen);
    }

    /// A file holding `contents`, with no name left behind.
    fn scratch_file(contents: &[u8]) -> File {
        // Tests run side by side, so each file needs a name of its own.
        static FILES: AtomicU64 = AtomicU64::new(0);
        let nth = FILES.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("notvm-blob-test-{}-{nth}", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        let file = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file
    }

    #[test]
    fn host_memory_in_blobs_is_bounded() {
        let held = [blob(WINDOW_SIZE - PAGE, true), blob(WINDOW_SIZE, false)];
        assert_eq!(may_hold(held.iter(), PAGE), Ok(()));
        assert_eq!(may_hold(held.iter(), 2 * PAGE), Err(ERR_NO_MEMORY));
        assert_eq!(may_hold(held.iter(), u64::MAX), Err(ERR_NO_MEMORY));
    }

    #[test]
    fn a_window_at_the_end_of_the_address_space_maps_nothing_past_it() {
        let (gpu, _, _) = adapter();
        let file = scratch_file(&[0; 4096]);
        let mut port = MemoryPort::new().unwrap();
        let memory = of(&file, 4096, &mut port).unwrap();
        let mut e = gpu.engine.lock().unwrap();
        e.blobs.insert(1, Blob { memory: Some(memory), ..blob(4096, true) });
        e.window.store(u64::MAX - 0xfff, Ordering::Release);
        // Resource 1, padding, and an offset of one page.
        let mut req = vec![0; 24];
        [1u32, 0, PAGE as u32, 0].iter().for_each(|w| req.extend_from_slice(&w.to_le_bytes()));
        assert_eq!(e.map_blob(&req), Err(ERR_PARAMETER));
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
