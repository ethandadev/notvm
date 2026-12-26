//! The command set when virglrenderer is available: resources live on the host GPU, and the guest's OpenGL command
//! streams are replayed there. The 2D commands (console, cursor) go through the same resources.
use super::blob::{CMD_CREATE_BLOB, CMD_MAP_BLOB, CMD_SET_SCANOUT_BLOB, CMD_UNMAP_BLOB, RESP_MAP_INFO};
use super::journal::{self, Context};
use super::renderer::Renderer;
use super::*;
use crate::virgl::{Box3, ResourceArgs, Transfer, CAPSET_VENUS};
use notvm_core::surface::Surface;

const CMD_CAPSET_INFO: u32 = 0x108;
const CMD_CAPSET: u32 = 0x109;
const CMD_CTX_CREATE: u32 = 0x200;
const CMD_CTX_DESTROY: u32 = 0x201;
const CMD_CTX_ATTACH: u32 = 0x202;
const CMD_CTX_DETACH: u32 = 0x203;
const CMD_CREATE_3D: u32 = 0x204;
const CMD_TO_HOST_3D: u32 = 0x205;
const CMD_FROM_HOST_3D: u32 = 0x206;
const CMD_SUBMIT_3D: u32 = 0x207;
const RESP_CAPSET_INFO: u32 = 0x1102;
const RESP_CAPSET: u32 = 0x1103;
const ERR_CONTEXT: u32 = 0x1204;

const TEXTURE_2D: u32 = 2;
const BIND_RENDER_TARGET: u32 = 1 << 1;
const Y_0_TOP: u32 = 1;
const CAPSETS: [u32; 3] = [1, 2, CAPSET_VENUS];

/// The capability sets a guest is offered, in the order it asks for them: OpenGL's two, then Vulkan's.
pub(super) fn capsets(vulkan: bool) -> &'static [u32] {
    &CAPSETS[..if vulkan { 3 } else { 2 }]
}

/// A resource on the Mac's GPU: how it was made and where the guest's side of it is, which is all it takes to make
/// it again after a suspend.
pub(super) struct HostResource {
    pub(super) args: ResourceArgs,
    pub(super) backing: Vec<(u64, u32)>,
}

/// The most resources on the Mac's GPU at once, the most one may come to, and the most all may, in bytes as
/// [`estimated_bytes`] has them. The guest chooses the sizes, and the GPU's memory is the Mac's. The count is high
/// because games keep thousands of small textures: SuperTux holds over 5,000 tiles of 32x32 pixels, and with 4096 its
/// window stayed black. The byte total is what bounds the Mac's memory.
const MAX_HOSTED: usize = 65536;
const MAX_HOSTED_ONE: u128 = 512 << 20;
const MAX_HOSTED_ALL: u128 = 2 << 30;

/// The most layers and levels of detail below the first that a resource may have. Each is read by itself when the
/// machine is suspended, and a resume takes no more than this.
pub(super) const MAX_LAYERS: u32 = 1 << 16;
pub(super) const MAX_LAST_LEVEL: u32 = 31;

/// About how much memory a resource takes: its pixels, four bytes each unless it is a buffer, over every layer, face,
/// sample and the levels of detail below the first. Where the guest's formats are wider this is less than the truth,
/// by a small factor; where its numbers are wild, it is far above any limit.
fn estimated_bytes(a: &ResourceArgs) -> u128 {
    const BUFFER: u32 = 0;
    const CUBE: u32 = 4;
    const CUBE_ARRAY: u32 = 8;
    let (w, h, d) = (u128::from(a.width.max(1)), u128::from(a.height.max(1)), u128::from(a.depth.max(1)));
    let layers = u128::from(a.array_size.max(1)) * if matches!(a.target, CUBE | CUBE_ARRAY) { 6 } else { 1 };
    let (bytes, rest) = if a.target == BUFFER { (1, 1) } else { (4, h * d) };
    // The product of numbers as large as these can be does not fit in 128 bits.
    let one = [bytes, rest, layers, u128::from(a.nr_samples.max(1))].into_iter().fold(w, u128::saturating_mul);
    if a.last_level > 0 {
        one.saturating_add(one / 3)
    } else {
        one
    }
}

/// Whether the guest may have one more resource like `a` on the GPU, given those it has.
fn may_host(hosted: &HashMap<u32, HostResource>, a: &ResourceArgs) -> Result<(), u32> {
    if a.last_level > MAX_LAST_LEVEL || a.array_size.max(a.depth) > MAX_LAYERS {
        return Err(ERR_PARAMETER);
    }
    let one = estimated_bytes(a);
    if hosted.len() >= MAX_HOSTED || one > MAX_HOSTED_ONE {
        return Err(ERR_NO_MEMORY);
    }
    let held: u128 = hosted.values().map(|r| estimated_bytes(&r.args)).sum();
    if held + one > MAX_HOSTED_ALL {
        return Err(ERR_NO_MEMORY);
    }
    Ok(())
}

/// Whether a new context speaks Vulkan (true) or OpenGL (false), from the word `F_CONTEXT_INIT` adds to the command:
/// its low byte is a capability set, or 0 for OpenGL. A protocol we do not speak is refused rather than taken for
/// OpenGL, whose commands it would not be.
fn speaks_vulkan(context_init: u32) -> Result<bool, u32> {
    match context_init & 0xff {
        0..=2 => Ok(false),
        CAPSET_VENUS => Ok(true),
        _ => Err(ERR_PARAMETER),
    }
}

/// The part of a resource that `area` puts on the screen. A buffer, which has no picture, can be hundreds of millions
/// of bytes "wide", and the window's picture would be made as large.
fn shown(area: Rect, a: &ResourceArgs) -> Result<Rect, u32> {
    let view = area.clip(a.width, a.height);
    // Nothing can be made of a picture of no size, a screenshot least of all.
    if view.w == 0 || view.h == 0 || view.w > MAX_SIDE || view.h > MAX_SIDE {
        return Err(ERR_PARAMETER);
    }
    Ok(view)
}

fn box2d(r: Rect) -> Box3 {
    Box3 { x: r.x, y: r.y, z: 0, width: r.w, height: r.h, depth: 1 }
}

impl Engine {
    pub(super) fn execute_3d(&mut self, gl: &mut dyn Renderer, req: &[u8]) -> Vec<u8> {
        let (kind, context) = (le32(req, 0), le32(req, 16));
        let result: Result<(u32, Vec<u8>), u32> = match kind {
            CMD_GET_DISPLAY_INFO => Ok((RESP_DISPLAY_INFO, self.display_info())),
            CMD_CAPSET_INFO => self.capset_info(gl, le32(req, 24)).map(|b| (RESP_CAPSET_INFO, b)),
            CMD_CAPSET => self.capset(gl, le32(req, 24)).map(|b| (RESP_CAPSET, b)),
            CMD_MAP_BLOB => self.map_blob(req).map(|b| (RESP_MAP_INFO, b)),
            _ => self.command_3d(gl, req, context).map(|()| (RESP_OK, Vec::new())),
        };
        let (status, body) = result.unwrap_or_else(|e| {
            if self.failures < 20 {
                self.failures += 1;
                let args: Vec<u32> = (0..12).map(|i| le32(req, 24 + i * 4)).collect();
                eprintln!("[notvm] GPU command {kind:#x} failed ({e:#x}), context {context}, arguments {args:?}");
            }
            (e, Vec::new())
        });
        // A fenced command is answered only once the GPU is done with it.
        if le32(req, 4) & FLAG_FENCE != 0 {
            let timeline = req.get(20).copied().unwrap_or(0) as u32;
            if le32(req, 4) & FLAG_RING != 0 && gl.is_vulkan(context) {
                if gl.context_fence(context, timeline, le64(req, 8)) {
                    self.hold_context = Some((context, timeline, le64(req, 8)));
                }
            } else if kind == CMD_SUBMIT_3D {
                self.hold = Some(gl.mark());
            } else {
                gl.finish();
            }
        }
        response(req, status, &body)
    }

    fn capset_info(&self, gl: &mut dyn Renderer, index: u32) -> Result<Vec<u8>, u32> {
        let id = *capsets(gl.has_vulkan()).get(index as usize).ok_or(ERR_PARAMETER)?;
        let (version, data) = gl.caps(id);
        Ok([id, version, data.len() as u32, 0].iter().flat_map(|w| w.to_le_bytes()).collect())
    }

    fn capset(&self, gl: &mut dyn Renderer, id: u32) -> Result<Vec<u8>, u32> {
        if !capsets(gl.has_vulkan()).contains(&id) {
            return Err(ERR_PARAMETER);
        }
        Ok(gl.caps(id).1)
    }

    fn command_3d(&mut self, gl: &mut dyn Renderer, req: &[u8], context: u32) -> Result<(), u32> {
        let ok = |done: bool, error: u32| if done { Ok(()) } else { Err(error) };
        let id = le32(req, 24);
        match le32(req, 0) {
            CMD_CREATE_2D => self.host_create(
                gl,
                ResourceArgs {
                    handle: id,
                    target: TEXTURE_2D,
                    format: le32(req, 28),
                    bind: BIND_RENDER_TARGET,
                    width: le32(req, 32),
                    height: le32(req, 36),
                    depth: 1,
                    array_size: 1,
                    last_level: 0,
                    nr_samples: 0,
                    flags: Y_0_TOP,
                },
            ),
            CMD_CREATE_3D => {
                let w = |i: usize| le32(req, 24 + i * 4);
                self.host_create(
                    gl,
                    ResourceArgs {
                        handle: id,
                        target: w(1),
                        format: w(2),
                        bind: w(3),
                        width: w(4),
                        height: w(5),
                        depth: w(6),
                        array_size: w(7),
                        last_level: w(8),
                        nr_samples: w(9),
                        flags: w(10),
                    },
                )
            }
            CMD_UNREF => {
                if !self.drop_blob(id) {
                    self.hosted.remove(&id).ok_or(ERR_RESOURCE)?;
                }
                gl.resource_unref(id);
                self.contexts.values_mut().for_each(|c| c.forget(id));
                for m in self.showing(id) {
                    self.blank(m);
                }
                Ok(())
            }
            CMD_ATTACH_BACKING => {
                let count = le32(req, 28);
                if count > MAX_BACKING_ENTRIES || req.len() < 32 + count as usize * 16 {
                    return Err(ERR_PARAMETER);
                }
                let backing: Vec<(u64, u32)> =
                    (0..count as usize).map(|i| (le64(req, 32 + i * 16), le32(req, 40 + i * 16))).collect();
                self.may_back(id, backing.len())?;
                let iov = self.iovecs(&backing).ok_or(ERR_PARAMETER)?;
                let resource = self.hosted.get_mut(&id).ok_or(ERR_RESOURCE)?;
                // SAFETY: the entries are in guest RAM, which outlives the renderer's thread's use of the device.
                ok(unsafe { gl.attach(id, iov) }, ERR_UNSPEC)?;
                resource.backing = backing;
                Ok(())
            }
            CMD_DETACH_BACKING => {
                self.hosted.get_mut(&id).ok_or(ERR_RESOURCE)?.backing.clear();
                gl.detach(id);
                Ok(())
            }
            CMD_SET_SCANOUT => {
                let (area, m, id) = (rect(req, 24), le32(req, 40) as usize, le32(req, 44));
                if m >= self.monitors.len() {
                    return Err(ERR_PARAMETER);
                }
                if id == 0 {
                    self.blank(m);
                    return Ok(());
                }
                let r = self.hosted.get(&id).ok_or(ERR_RESOURCE)?;
                let view = shown(area, &r.args)?;
                // As in 2D: a page flip must not blank the screen first.
                if self.monitors[m].scanout.is_some_and(|(_, old)| (old.w, old.h) != (view.w, view.h)) {
                    self.blank(m);
                }
                let monitor = &mut self.monitors[m];
                monitor.screen.set_picture_size(view.w, view.h);
                monitor.screen.set_source(id, view.x, view.y);
                monitor.scanout = Some((id, view));
                monitor.picture = None;
                // The guest flushes what it wants shown; copying it back from the GPU here too would do it twice.
                Ok(())
            }
            CMD_FLUSH => {
                let id = le32(req, 40);
                if self.blobs.contains_key(&id) {
                    return self.flush_blob(rect(req, 24), id);
                }
                if !self.hosted.contains_key(&id) {
                    return Err(ERR_RESOURCE);
                }
                for m in self.showing(id) {
                    if !self.hand_over(gl, m)? {
                        self.present(gl, m, rect(req, 24))?;
                    }
                }
                Ok(())
            }
            CMD_TRANSFER => {
                let (area, offset, id) = (rect(req, 24), le64(req, 40), le32(req, 48));
                let r = self.hosted.get(&id).ok_or(ERR_RESOURCE)?;
                if !gl.is_attached(id) {
                    return Ok(());
                }
                let t = Transfer {
                    resource: id,
                    context: 0,
                    level: 0,
                    stride: 0,
                    layer_stride: 0,
                    area: box2d(area.clip(r.args.width, r.args.height)),
                    offset,
                };
                ok(gl.upload(t), ERR_PARAMETER)
            }
            kind @ (CMD_TO_HOST_3D | CMD_FROM_HOST_3D) => {
                let t = Transfer {
                    resource: le32(req, 56),
                    context,
                    level: le32(req, 60),
                    stride: le32(req, 64),
                    layer_stride: le32(req, 68),
                    area: Box3 {
                        x: le32(req, 24),
                        y: le32(req, 28),
                        z: le32(req, 32),
                        width: le32(req, 36),
                        height: le32(req, 40),
                        depth: le32(req, 44),
                    },
                    offset: le64(req, 48),
                };
                self.hosted.get(&t.resource).ok_or(ERR_RESOURCE)?;
                if !gl.is_attached(t.resource) {
                    return Err(ERR_PARAMETER);
                }
                let done = if kind == CMD_TO_HOST_3D { gl.upload(t) } else { gl.download(t, None) };
                ok(done, ERR_PARAMETER)
            }
            CMD_CTX_CREATE => {
                let length = (le32(req, 24) as usize).min(64);
                let name = req.get(32..32 + length).unwrap_or(b"");
                if speaks_vulkan(le32(req, 28))? {
                    ok(gl.vulkan_context_create(context, name), ERR_CONTEXT)
                } else {
                    ok(gl.context_create(context, name), ERR_CONTEXT)?;
                    // The renderer takes making a context there is already, and keeps what that one holds.
                    self.contexts.entry(context).or_insert_with(|| Context::new(name));
                    Ok(())
                }
            }
            CMD_CTX_DESTROY => {
                gl.context_destroy(context);
                self.contexts.remove(&context);
                // Its fences will never be reported now.
                self.release(|held| held.0 == context);
                Ok(())
            }
            CMD_CTX_ATTACH => {
                gl.context_attach(context, id);
                // Only what there is can be made again, and only that is bounded in number.
                let room = self.room(context);
                if let Some(c) = self.contexts.get_mut(&context).filter(|_| self.hosted.contains_key(&id)) {
                    c.attach(id, room);
                }
                Ok(())
            }
            CMD_CTX_DETACH => {
                gl.context_detach(context, id);
                if let Some(c) = self.contexts.get_mut(&context) {
                    c.attached.remove(&id);
                }
                Ok(())
            }
            CMD_SUBMIT_3D => {
                let size = le32(req, 24) as usize;
                let bytes = req.get(32..32 + size).ok_or(ERR_PARAMETER)?;
                let mut words: Vec<u32> = bytes.chunks(4).map(|c| le32(c, 0)).collect();
                ok(gl.submit(context, &mut words), ERR_UNSPEC)?;
                let room = self.room(context);
                if let Some(c) = self.contexts.get_mut(&context) {
                    c.record(&words, room);
                }
                Ok(())
            }
            CMD_UPDATE_CURSOR => {
                let changed = self.host_cursor(gl, req)?;
                self.redraw(gl, &changed)
            }
            CMD_MOVE_CURSOR => {
                let changed = self.move_cursor(req)?;
                self.redraw(gl, &changed)
            }
            CMD_CREATE_BLOB => self.create_blob(gl, req, context),
            CMD_UNMAP_BLOB => self.unmap_blob(id),
            CMD_SET_SCANOUT_BLOB => self.set_scanout_blob(req),
            _ => Err(ERR_UNSPEC),
        }
    }

    /// How much journal `context` may keep, given what the others do.
    fn room(&self, context: u32) -> usize {
        let others = self.contexts.iter().filter(|(&id, _)| id != context).map(|(_, c)| c.held());
        journal::MOST_WORDS.saturating_sub(others.sum())
    }

    /// The renderer's view of pieces of guest memory, if they are all inside it.
    pub(super) fn iovecs(&self, backing: &[(u64, u32)]) -> Option<Vec<libc::iovec>> {
        backing
            .iter()
            .map(|&(address, len)| {
                self.ram
                    .host_at(address, len as usize)
                    .map(|base| libc::iovec { iov_base: base as *mut libc::c_void, iov_len: len as usize })
            })
            .collect()
    }

    fn host_create(&mut self, gl: &mut dyn Renderer, args: ResourceArgs) -> Result<(), u32> {
        if args.handle == 0 || self.hosted.contains_key(&args.handle) || self.blobs.contains_key(&args.handle) {
            return Err(ERR_RESOURCE);
        }
        may_host(&self.hosted, &args)?;
        if !gl.resource_create(args) {
            return Err(ERR_PARAMETER);
        }
        let r = HostResource { args, backing: Vec::new() };
        self.hosted.insert(args.handle, r);
        Ok(())
    }

    /// Show the resource of monitor `m` as a whole frame, which stays on the GPU all the way to the window. False
    /// if the shown part is not the size of the window's picture, which that path does not do.
    pub(super) fn hand_over(&mut self, gl: &mut dyn Renderer, m: usize) -> Result<bool, u32> {
        let Some((id, view)) = self.monitors[m].scanout else { return Ok(false) };
        // A blob on the screen has no texture; its flushes copy it.
        if self.blobs.contains_key(&id) || (view.w, view.h) != self.monitors[m].screen.picture_size() {
            return Ok(false);
        }
        let frames = &mut self.monitors[m].frames;
        // Frames of the size before are no use any more.
        if frames.first().is_some_and(|f| (f.width(), f.height()) != (view.w as usize, view.h as usize)) {
            frames.clear();
        }
        if frames.is_empty() {
            let new = || Surface::new(view.w as usize, view.h as usize).map(Arc::new);
            *frames = (0..4).map(|_| new()).collect::<Option<_>>().ok_or(ERR_NO_MEMORY)?;
        }
        // Let no more than two frames queue up behind the GPU.
        let queued = |held: &Held| matches!(held, Held::Frame(to, _) if *to == m);
        if self.held.iter().filter(|(_, held)| queued(held)).count() >= 2 {
            gl.finish();
        }
        // One that is neither on show here nor still being read by the window server, if there is one.
        let frames = &self.monitors[m].frames;
        let spare = |f: &&Arc<Surface>| Arc::strong_count(f) == 1;
        let free = frames.iter().filter(spare).find(|f| !f.in_use()).or_else(|| frames.iter().find(spare));
        let frame = free.ok_or(ERR_UNSPEC)?.clone();
        if !gl.present(id, view.x, view.y, &frame) {
            return Err(ERR_UNSPEC);
        }
        self.held.push_back((gl.mark(), Held::Frame(m, frame)));
        Ok(true)
    }

    /// The cursor is part of the frame, so moving it takes a new one on the monitors it changes.
    fn redraw(&mut self, gl: &mut dyn Renderer, monitors: &[usize]) -> Result<(), u32> {
        for &m in monitors {
            let on_its_way = |(_, held): &(u64, Held)| matches!(held, Held::Frame(to, _) if *to == m);
            if self.monitors[m].screen.surface().is_some() || self.held.iter().any(on_its_way) {
                self.hand_over(gl, m)?;
            }
        }
        Ok(())
    }

    /// Read the changed part of the resource monitor `m` shows back from the GPU into the window's picture.
    pub(super) fn present(&mut self, gl: &mut dyn Renderer, m: usize, area: Rect) -> Result<(), u32> {
        let Some((id, view)) = self.monitors[m].scanout else { return Ok(()) };
        let r = self.hosted.get(&id).ok_or(ERR_RESOURCE)?;
        let area = area.clip(r.args.width, r.args.height);
        let (x0, y0) = (area.x.max(view.x), area.y.max(view.y));
        let (x1, y1) = ((area.x + area.w).min(view.x + view.w), (area.y + area.h).min(view.y + view.h));
        if x0 >= x1 || y0 >= y1 || (x1 - x0) > MAX_SIDE || (y1 - y0) > MAX_SIDE {
            return Ok(());
        }
        let part = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
        let mut pixels = vec![0u32; part.w as usize * part.h as usize];
        let t = Transfer {
            resource: id,
            context: 0,
            level: 0,
            stride: part.w * 4,
            layer_stride: 0,
            area: box2d(part),
            offset: 0,
        };
        if !gl.download(t, Some(&mut pixels)) {
            return Err(ERR_UNSPEC);
        }
        pixels.iter_mut().for_each(|p| *p &= 0x00ff_ffff);
        self.monitors[m].screen.write_scanout(part.x - view.x, part.y - view.y, part.w, &pixels);
        Ok(())
    }

    /// The monitors whose picture the command changes.
    fn host_cursor(&mut self, gl: &mut dyn Renderer, req: &[u8]) -> Result<Vec<usize>, u32> {
        let (x, y, id) = (le32(req, 28), le32(req, 32), le32(req, 40));
        let m = self.cursor_monitor(req)?;
        if id == 0 {
            return Ok(self.hide_cursor(m));
        }
        let r = self.hosted.get(&id).ok_or(ERR_RESOURCE)?;
        if r.args.width != CURSOR_SIZE || r.args.height != CURSOR_SIZE {
            return Err(ERR_PARAMETER);
        }
        let mut pixels = vec![0u32; (CURSOR_SIZE * CURSOR_SIZE) as usize];
        let area = box2d(Rect { x: 0, y: 0, w: CURSOR_SIZE, h: CURSOR_SIZE });
        let t =
            Transfer { resource: id, context: 0, level: 0, stride: CURSOR_SIZE * 4, layer_stride: 0, area, offset: 0 };
        if !gl.download(t, Some(&mut pixels)) {
            return Err(ERR_UNSPEC);
        }
        let (hot_x, hot_y) = (le32(req, 44), le32(req, 48));
        Ok(self.put_cursor(m, Cursor { x, y, hot_x, hot_y, pixels }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(width: u32, height: u32, depth: u32) -> ResourceArgs {
        ResourceArgs {
            handle: 1,
            target: 3,
            format: 1,
            bind: 0,
            width,
            height,
            depth,
            array_size: 1,
            last_level: 0,
            nr_samples: 0,
            flags: 0,
        }
    }

    fn holding(sizes: &[ResourceArgs]) -> HashMap<u32, HostResource> {
        let held =
            sizes.iter().enumerate().map(|(i, a)| (i as u32 + 1, HostResource { args: *a, backing: Vec::new() }));
        held.collect()
    }

    #[test]
    fn vulkan_is_offered_only_when_it_runs() {
        assert_eq!(capsets(false), [1, 2]);
        assert_eq!(capsets(true), [1, 2, CAPSET_VENUS]);
    }

    #[test]
    fn a_context_of_a_protocol_we_do_not_speak_is_refused() {
        for opengl in [0, 1, 2, 0x100, 0xffff_ff00] {
            assert_eq!(speaks_vulkan(opengl), Ok(false), "{opengl:#x}");
        }
        assert_eq!(speaks_vulkan(CAPSET_VENUS), Ok(true));
        // gfxstream, cross-domain, Neptune and anything else.
        for other in [3, 5, 6, 7, 0xff] {
            assert_eq!(speaks_vulkan(other), Err(ERR_PARAMETER), "{other}");
        }
    }

    #[test]
    fn a_picture_wider_than_any_screen_is_not_shown() {
        let all = Rect { x: 0, y: 0, w: u32::MAX, h: u32::MAX };
        let screen = shown(all, &texture(MAX_SIDE, 1080, 1)).unwrap();
        assert_eq!((screen.w, screen.h), (MAX_SIDE, 1080));
        // A buffer of 512 MB is within what a guest may have. Its "picture" would take 2 GB here.
        let buffer = ResourceArgs { target: 0, ..texture(512 << 20, 1, 1) };
        assert_eq!(may_host(&HashMap::new(), &buffer), Ok(()));
        assert!(matches!(shown(all, &buffer), Err(ERR_PARAMETER)));
        assert!(shown(Rect { x: 9, y: 0, w: 64, h: 1 }, &buffer).is_ok());
        for nothing in [Rect { x: 0, y: 0, w: 0, h: 1 }, Rect { x: MAX_SIDE, y: 0, w: 1, h: 1 }] {
            assert!(matches!(shown(nothing, &texture(MAX_SIDE, 1080, 1)), Err(ERR_PARAMETER)));
        }
    }

    #[test]
    fn a_resource_of_any_size_the_guest_names_is_refused() {
        let none = HashMap::new();
        assert_eq!(may_host(&none, &texture(1920, 1080, 1)), Ok(()));
        assert_eq!(may_host(&none, &texture(8192, 8192, 1)), Ok(()));
        for wild in [texture(u32::MAX, u32::MAX, u32::MAX), texture(16384, 16384, 16), texture(8192, 8192, 8)] {
            assert!(may_host(&none, &wild).is_err(), "{}x{}x{}", wild.width, wild.height, wild.depth);
        }
        // Layers, faces, samples and levels count.
        let mut layered = texture(4096, 4096, 1);
        layered.array_size = 64;
        assert_eq!(may_host(&none, &layered), Err(ERR_NO_MEMORY));
        let mut cube = texture(4096, 4096, 1);
        cube.target = 4;
        assert!(estimated_bytes(&cube) > estimated_bytes(&texture(4096, 4096, 1)) * 5);
        // Every number as large as it can be, whose product does not fit in 128 bits.
        let mut most = texture(u32::MAX, u32::MAX, u32::MAX);
        (most.target, most.array_size, most.nr_samples, most.last_level) = (4, u32::MAX, u32::MAX, 1);
        assert!(estimated_bytes(&most) > MAX_HOSTED_ALL);
        assert_eq!(may_host(&none, &most), Err(ERR_PARAMETER));
        let mut levels = texture(1, 1, 1);
        levels.last_level = MAX_LAST_LEVEL + 1;
        assert_eq!(may_host(&none, &levels), Err(ERR_PARAMETER));
        let mut samples = texture(4096, 4096, 1);
        samples.nr_samples = u32::MAX;
        assert_eq!(may_host(&none, &samples), Err(ERR_NO_MEMORY));
        // A buffer is as long as its width.
        let mut buffer = texture(1 << 20, 1, 1);
        buffer.target = 0;
        assert_eq!(estimated_bytes(&buffer), 1 << 20);
    }

    #[test]
    fn the_resources_together_are_held_to_a_total_and_a_count() {
        let big = texture(8192, 4096, 1); // 128 MiB
        let held = holding(&[big; 15]);
        assert_eq!(may_host(&held, &big), Ok(()));
        let held = holding(&[big; 16]);
        assert_eq!(may_host(&held, &big), Err(ERR_NO_MEMORY));
        let small = texture(1, 1, 1);
        let many: Vec<_> = vec![small; MAX_HOSTED];
        assert_eq!(may_host(&holding(&many), &small), Err(ERR_NO_MEMORY));
        assert_eq!(may_host(&holding(&many[1..]), &small), Ok(()));
    }

    #[test]
    fn a_game_may_hold_thousands_of_small_textures() {
        // SuperTux's tiles: 32x32 each, over 5,000 at once.
        let tile = texture(32, 32, 1);
        let tiles = holding(&vec![tile; 10_000]);
        assert_eq!(may_host(&tiles, &tile), Ok(()));
    }
}
