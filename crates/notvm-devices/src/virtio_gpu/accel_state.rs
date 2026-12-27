//! Suspending with 3D. The renderer cannot say what it holds, so the adapter keeps how each thing was made (the
//! resources' arguments, the contexts' journals) and reads the pictures and buffers back from the GPU. On resume it
//! all is made again, under the same numbers. Vulkan's state is in another process and cannot be had.

use super::accel::{HostResource, MAX_LAST_LEVEL, MAX_LAYERS};
use super::journal::Context;
use super::renderer::Renderer;
use super::{damaged_if, Engine, Rect, CURSOR_SIZE};
use crate::virgl::ResourceArgs;
use notvm_core::fb::Cursor;
use notvm_core::state::{Reader, Writer};

/// The most resources and contexts a saved machine is believed to have had.
const MOST: u32 = 1 << 20;

/// The most bytes of pictures and buffers a suspended machine keeps on any Mac, and so the most a resume reads. Besides
/// being on the GPU they are twice in the Mac's memory while the file is written and while it is read, so a smaller Mac
/// writes less ([`Room::most_saved`](super::accel::Room::most_saved)). What was never drawn into takes nothing.
pub const MOST_SAVED: usize = 4 << 30;

/// What `save_3d` cannot keep.
pub(super) const VULKAN_IN_USE: &str = "quit the programs that use Vulkan before suspending";
/// The desktop may keep the picture of such a program after its window is gone.
const VULKAN_LEFT: &str = "the desktop still holds a picture of a Vulkan program that has ended; \
    open and close another 3D program, or restart the desktop, and suspend again";
const TOO_MUCH: &str = "the programs in the guest hold too many pictures to be kept; close some and try again";

const TEXTURE_3D: u32 = 3;

/// The sizes of one level of a resource: width, height and the number of layers, which are read one at a time.
fn extent(a: &ResourceArgs, level: u32) -> (u32, u32, u32) {
    let small = |v: u32| v.checked_shr(level).unwrap_or(0).max(1);
    let layers = if a.target == TEXTURE_3D { small(a.depth) } else { a.array_size.max(1) };
    (small(a.width), small(a.height), layers)
}

fn args_words(a: &ResourceArgs) -> [u32; 11] {
    let ResourceArgs { handle, target, format, bind, width, height, depth, array_size, last_level, nr_samples, flags } =
        *a;
    [handle, target, format, bind, width, height, depth, array_size, last_level, nr_samples, flags]
}

impl Engine {
    pub(super) fn save_3d(&mut self, gl: &mut dyn Renderer, w: &mut Writer) -> Result<(), String> {
        if gl.vulkan_in_use() {
            return Err(VULKAN_IN_USE.into());
        }
        if !self.blobs.is_empty() {
            return Err(VULKAN_LEFT.into());
        }
        let mut ids: Vec<u32> = self.hosted.keys().copied().collect();
        ids.sort_unstable();
        w.u32(ids.len() as u32);
        let most = self.gpu_room.most_saved();
        for id in ids {
            let r = &self.hosted[&id];
            args_words(&r.args).iter().for_each(|&v| w.u32(v));
            w.u32(r.backing.len() as u32);
            for &(address, len) in &r.backing {
                w.u64(address);
                w.u32(len);
            }
            // The samples of a multisampled picture cannot be read; they are drawn anew for each frame anyway.
            if r.args.nr_samples > 1 {
                continue;
            }
            for level in 0..=r.args.last_level {
                let (width, height, layers) = extent(&r.args, level);
                for layer in 0..layers {
                    // What cannot be read is left empty.
                    let contents = gl.read_layer(id, level, layer, (width, height, layers)).unwrap_or_default();
                    let used = contents.iter().rposition(|&b| b != 0).map_or(0, |last| last + 1);
                    if w.0.len() + used > most {
                        return Err(TOO_MUCH.into());
                    }
                    w.bytes(&contents[..used]);
                }
            }
        }
        w.u32(self.contexts.len() as u32);
        for (&id, context) in &self.contexts {
            if context.lost {
                return Err("a program in the guest has too much 3D state to be kept; close it and try again".into());
            }
            w.u32(id);
            context.save(w);
        }
        self.save_host_cursor(0, w);
        // As in 2D, the other monitors come last.
        (1..self.monitors.len()).for_each(|m| self.save_host_cursor(m, w));
        Ok(())
    }

    fn save_host_cursor(&self, m: usize, w: &mut Writer) {
        let cursor = self.monitors[m].screen.cursor();
        w.bool(cursor.is_some());
        if let Some(c) = cursor {
            [c.x, c.y, c.hot_x, c.hot_y].iter().for_each(|&v| w.u32(v));
            w.bytes(&c.pixels.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>());
        }
    }

    fn restore_host_cursor(&mut self, m: usize, r: &mut Reader) -> Result<(), String> {
        if r.bool()? {
            let (x, y, hot_x, hot_y) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
            let bytes = damaged_if(r.bytes()?, |b| b.len() != (CURSOR_SIZE * CURSOR_SIZE * 4) as usize)?;
            let pixels = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            self.monitors[m].screen.set_cursor(Some(Cursor { x, y, hot_x, hot_y, pixels }));
        }
        Ok(())
    }

    /// Make everything again in a renderer that has nothing. The scanout has been read by then.
    pub(super) fn restore_3d(&mut self, gl: &mut dyn Renderer, r: &mut Reader) -> Result<(), String> {
        for _ in 0..damaged_if(r.u32()?, |&n| n > MOST)? {
            let mut a = [0; 11];
            for v in &mut a {
                *v = r.u32()?;
            }
            let [handle, target, format, bind, width, height, depth, array_size, last_level, nr_samples, flags] = a;
            let args = ResourceArgs {
                handle,
                target,
                format,
                bind,
                width,
                height,
                depth,
                array_size,
                last_level,
                nr_samples,
                flags,
            };
            if !gl.resource_create(args) {
                return Err("the Mac's GPU cannot make one of the guest's pictures again".into());
            }
            let count = damaged_if(r.u32()?, |&n| n > super::MAX_BACKING_ENTRIES)?;
            let backing = (0..count).map(|_| Ok((r.u64()?, r.u32()?))).collect::<Result<Vec<_>, String>>()?;
            if !backing.is_empty() {
                let iov = damaged_if(self.iovecs(&backing), Option::is_none)?.unwrap_or_default();
                // SAFETY: the entries are in guest RAM, which outlives the renderer's thread's use of the device.
                if !unsafe { gl.attach(handle, iov) } {
                    return Err("the guest's memory could not be given back to the GPU".into());
                }
            }
            self.hosted.insert(handle, HostResource { args, backing });
            if nr_samples > 1 {
                continue;
            }
            for level in 0..=damaged_if(last_level, |&l| l > MAX_LAST_LEVEL)? {
                let (width, height, layers) = extent(&args, level);
                for layer in 0..damaged_if(layers, |&n| n > MAX_LAYERS)? {
                    let contents = r.bytes()?;
                    if !contents.is_empty() {
                        gl.write_layer(handle, level, layer, (width, height, layers), contents);
                    }
                }
            }
        }
        // The contents were written in a context of the renderer's own. The guest's would not see them before they are
        // with the GPU: a program found its older pictures black.
        gl.finish();
        for _ in 0..damaged_if(r.u32()?, |&n| n > MOST)? {
            let id = r.u32()?;
            let context = Context::restore(r)?;
            if !gl.context_create(id, &context.name) {
                return Err("a 3D context could not be made again".into());
            }
            context.attached.iter().for_each(|&resource| gl.context_attach(id, resource));
            // One command at a time, so that one the renderer will not take does not cost the others.
            for mut command in context.replay(|resource| self.hosted.contains_key(&resource)) {
                gl.submit(id, &mut command);
            }
            self.contexts.insert(id, context);
        }
        for m in 0..self.monitors.len() {
            self.restore_host_cursor(m, r)?;
        }
        // Put the pictures back on the windows.
        for m in 0..self.monitors.len() {
            let Some((id, view)) = self.monitors[m].scanout else { continue };
            let shown = damaged_if(self.hosted.get(&id), Option::is_none)?.map(|s| (s.args.width, s.args.height));
            let (width, height) = shown.unwrap_or_default();
            if view.x as u64 + view.w as u64 > width as u64 || view.y as u64 + view.h as u64 > height as u64 {
                return Err(notvm_core::state::damaged());
            }
            if !matches!(self.hand_over(gl, m), Ok(true)) {
                let _ = self.present(gl, m, Rect { x: 0, y: 0, w: width, h: height });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_and_levels() {
        let a = ResourceArgs { target: 2, width: 16, height: 4, depth: 1, array_size: 1, ..ResourceArgs::default() };
        assert_eq!(extent(&a, 3), (2, 1, 1));
        assert_eq!(extent(&ResourceArgs { target: TEXTURE_3D, depth: 8, ..a }, 1), (8, 2, 4));
        assert_eq!(extent(&ResourceArgs { target: 4, array_size: 6, ..a }, 1), (8, 2, 6));
        assert_eq!(extent(&a, 40), (1, 1, 1));
    }
}
