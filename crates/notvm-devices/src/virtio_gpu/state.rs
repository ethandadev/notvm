//! Suspending the adapter: its registers, queues and the guest's pictures. What the Mac's GPU holds for a guest
//! with 3D is in `accel_state`.

use super::{Engine, Rect, Resource, VirtioGpu, MAX_PIXELS_TOTAL, MAX_SIDE, QUEUES};
use notvm_core::fb::{Cursor, CURSOR_SIZE};
use notvm_core::state::{damaged, Reader, Writer};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

/// How long the renderer is given to say what it holds, or to make it again.
const PATIENCE: Duration = Duration::from_secs(120);
const NO_ANSWER: &str = "the GPU did not answer";

impl Engine {
    fn save(&self, w: &mut Writer) {
        for q in &self.queues {
            w.u16(q.size);
            w.bool(q.ready);
            [q.desc, q.avail, q.used].iter().for_each(|&v| w.u64(v));
            // In 2D every command taken has been answered.
            w.u16(q.next_used);
        }
        w.u32(self.resources.len() as u32);
        for (&id, r) in &self.resources {
            w.u32(id);
            w.u32(r.width);
            w.u32(r.height);
            w.bool(r.rgb);
            w.bytes(&r.pixels.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>());
            w.u32(r.backing.len() as u32);
            for &(address, len) in &r.backing {
                w.u64(address);
                w.u32(len);
            }
        }
        self.save_scanout(0, w);
        w.u32(self.monitors[0].cursor_resource);
        self.save_cursor(0, w);
        self.save_wanted(0, w);
        // The other monitors come last, so that what one monitor saves is what it always was.
        for m in 1..self.monitors.len() {
            self.save_scanout(m, w);
            w.u32(self.monitors[m].cursor_resource);
            self.save_cursor(m, w);
            self.save_wanted(m, w);
        }
    }

    fn save_scanout(&self, m: usize, w: &mut Writer) {
        let scanout = self.monitors[m].scanout;
        w.bool(scanout.is_some());
        if let Some((id, view)) = scanout {
            [id, view.x, view.y, view.w, view.h].iter().for_each(|&v| w.u32(v));
        }
    }

    fn save_cursor(&self, m: usize, w: &mut Writer) {
        let cursor = self.monitors[m].screen.cursor_at();
        w.bool(cursor.is_some());
        if let Some((x, y, hot_x, hot_y)) = cursor {
            [x, y, hot_x, hot_y].iter().for_each(|&v| w.u32(v));
        }
    }

    fn save_wanted(&self, m: usize, w: &mut Writer) {
        w.u32(self.monitors[m].wanted.0);
        w.u32(self.monitors[m].wanted.1);
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        for q in &mut self.queues {
            (q.size, q.ready) = (r.u16()?, r.bool()?);
            (q.desc, q.avail, q.used) = (r.u64()?, r.u64()?, r.u64()?);
            q.next_used = r.u16()?;
            q.next_avail = q.next_used;
        }
        self.resources.clear();
        let mut total = 0;
        for _ in 0..r.u32()? {
            let (id, width, height, rgb) = (r.u32()?, r.u32()?, r.u32()?, r.bool()?);
            if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
                return Err(damaged());
            }
            total += width as usize * height as usize;
            let bytes = r.bytes()?;
            if total > MAX_PIXELS_TOTAL || bytes.len() != width as usize * height as usize * 4 {
                return Err(damaged());
            }
            let pixels = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            let backing = (0..r.u32()?).map(|_| Ok((r.u64()?, r.u32()?))).collect::<Result<Vec<_>, String>>()?;
            self.resources.insert(id, Resource { width, height, rgb, pixels, backing });
        }
        self.restore_scanout(0, r)?;
        self.monitors[0].cursor_resource = r.u32()?;
        self.restore_cursor(0, r)?;
        self.monitors[0].wanted = (r.u32()?, r.u32()?);
        for m in 1..self.monitors.len() {
            self.restore_scanout(m, r)?;
            self.monitors[m].cursor_resource = r.u32()?;
            self.restore_cursor(m, r)?;
            self.monitors[m].wanted = (r.u32()?, r.u32()?);
        }
        Ok(())
    }

    fn restore_scanout(&mut self, m: usize, r: &mut Reader) -> Result<(), String> {
        self.monitors[m].scanout = None;
        if r.bool()? {
            let id = r.u32()?;
            let view = Rect { x: r.u32()?, y: r.u32()?, w: r.u32()?, h: r.u32()? };
            self.monitors[m].screen.set_picture_size(view.w, view.h);
            self.monitors[m].screen.set_source(id, view.x, view.y);
            self.monitors[m].scanout = Some((id, view));
            // Put the picture back: what the Mac showed is not part of the guest's memory. One on the GPU is put
            // back once it has been made again.
            if let Some(shown) = self.resources.get(&id) {
                let (width, height) = (shown.width, shown.height);
                if view.x as u64 + view.w as u64 > width as u64 || view.y as u64 + view.h as u64 > height as u64 {
                    return Err(damaged());
                }
                self.show(m, Rect { x: 0, y: 0, w: width, h: height }).map_err(|_| damaged())?;
            }
        }
        Ok(())
    }

    fn restore_cursor(&mut self, m: usize, r: &mut Reader) -> Result<(), String> {
        if r.bool()? {
            let (x, y, hot_x, hot_y) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
            let image = self.resources.get(&self.monitors[m].cursor_resource);
            // The guest may have thrown the image away after showing it; then the next move brings a new one.
            if let Some(image) = image.filter(|i| (i.width, i.height) == (CURSOR_SIZE, CURSOR_SIZE)) {
                let pixels =
                    image.pixels.iter().map(|&p| if image.rgb { super::swap_red_blue(p) } else { p }).collect();
                self.monitors[m].screen.set_cursor(Some(Cursor { x, y, hot_x, hot_y, pixels }));
            }
        }
        Ok(())
    }
}

impl VirtioGpu {
    pub(super) fn save_state(&self, w: &mut Writer) -> Result<(), String> {
        let regs = &self.regs;
        w.u32(regs.device_feature_select);
        w.u32(regs.driver_feature_select);
        w.u64(regs.driver_features);
        w.u8(regs.status);
        w.u16(regs.queue_select);
        let events = *self.events.lock().unwrap();
        w.u32(events.0);
        w.u8(events.1);
        // The worker holds the engine while it runs commands, so this waits for it to be done with them.
        let engine = self.engine.lock().unwrap();
        w.u8(self.irq.lock().unwrap().isr);
        engine.save(w);
        drop(engine);
        w.bool(self.accelerated);
        if self.accelerated {
            let (reply, saved) = channel();
            let _ = self.kick.send(super::Work::Save(reply));
            w.bytes(&saved.recv_timeout(PATIENCE).map_err(|_| NO_ANSWER)??);
        }
        Ok(())
    }

    pub(super) fn restore_state(&mut self, r: &mut Reader) -> Result<(), String> {
        let regs = &mut self.regs;
        regs.device_feature_select = r.u32()?;
        regs.driver_feature_select = r.u32()?;
        regs.driver_features = r.u64()?;
        regs.status = r.u8()?;
        regs.queue_select = r.u16()?;
        *self.events.lock().unwrap() = (r.u32()?, r.u8()?);
        let isr = r.u8()?;
        let mut engine = self.engine.lock().unwrap();
        self.irq.lock().unwrap().isr = isr;
        engine.restore(r)?;
        drop(engine);
        if r.bool()? != self.accelerated {
            return Err("turn 3D acceleration back to how it was when the machine was suspended".into());
        }
        if self.accelerated {
            let (reply, restored) = channel();
            let _ = self.kick.send(super::Work::Restore(r.bytes()?.to_vec(), reply));
            restored.recv_timeout(PATIENCE).map_err(|_| NO_ANSWER)??;
        }
        Ok(())
    }

    /// Have the worker look at every queue.
    pub(super) fn kick_all(kick: &Sender<super::Work>) {
        (0..QUEUES).for_each(|q| {
            let _ = kick.send(super::Work::Queue(q));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    fn command(kind: u32, fields: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0; 24];
        bytes[..4].copy_from_slice(&kind.to_le_bytes());
        fields.iter().for_each(|f| bytes.extend_from_slice(&f.to_le_bytes()));
        bytes
    }

    #[test]
    fn every_monitor_is_back_after_a_restore_and_one_saves_what_it_did() {
        const BASE: u64 = 0x4000_0000;
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let adapter =
            |screen: &Arc<Framebuffer>| VirtioGpu::with_irq(ram.clone(), screen.clone(), Box::new(|_| {}), false);
        let screen = Arc::new(Framebuffer::new(64, 64));
        let second = screen.add_monitor();
        let before = adapter(&screen);
        let pixels: Vec<u8> = (0..8u32).flat_map(|p| (p * 0x11).to_le_bytes()).collect();
        ram.write(BASE, &pixels);
        {
            let mut e = before.engine.lock().unwrap();
            e.execute(&command(CMD_CREATE_2D, &[1, 1, 4, 2]));
            e.execute(&command(CMD_ATTACH_BACKING, &[1, 1, BASE as u32, 0, 32, 0]));
            e.execute(&command(CMD_TRANSFER, &[0, 0, 4, 2, 0, 0, 1, 0]));
            e.execute(&command(CMD_SET_SCANOUT, &[0, 0, 2, 2, 0, 1]));
            e.execute(&command(CMD_SET_SCANOUT, &[2, 0, 2, 2, 1, 1]));
            e.execute(&command(CMD_FLUSH, &[0, 0, 4, 2, 1, 0]));
            e.execute(&command(CMD_CREATE_2D, &[2, 1, 64, 64]));
            e.execute(&command(CMD_UPDATE_CURSOR, &[1, 1, 1, 0, 2, 0, 0]));
            e.execute(&command(CMD_CREATE_2D, &[3, 1, 64, 64]));
            e.execute(&command(CMD_UPDATE_CURSOR, &[0, 3, 3, 0, 3, 0, 0]));
            e.monitors[1].wanted = (800, 600);
        }
        let mut w = Writer::default();
        before.save_state(&mut w).unwrap();

        let shown = Arc::new(Framebuffer::new(64, 64));
        let other = shown.add_monitor();
        let mut after = adapter(&shown);
        let mut r = Reader::new(&w.0);
        after.restore_state(&mut r).unwrap();
        r.finish().unwrap();
        for (was, is) in [(&screen, &shown), (&second, &other)] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            assert_eq!(was.read_pixels(&mut a), is.read_pixels(&mut b));
            assert_eq!((a, was.cursor_at()), (b, is.cursor_at()));
        }
        assert_eq!(after.engine.lock().unwrap().monitors[1].wanted, (800, 600));
        let images: Vec<u32> = after.engine.lock().unwrap().monitors.iter().map(|m| m.cursor_resource).collect();
        assert_eq!(images, [3, 2]);

        // One monitor writes nothing about others.
        let lone = Arc::new(Framebuffer::new(64, 64));
        let one = adapter(&lone);
        let mut w = Writer::default();
        one.save_state(&mut w).unwrap();
        let pair = Arc::new(Framebuffer::new(64, 64));
        pair.add_monitor();
        let mut both = Writer::default();
        adapter(&pair).save_state(&mut both).unwrap();
        assert_eq!(both.0.len(), w.0.len() + 1 + 4 + 1 + 8, "a second monitor adds only its own part at the end");
    }

    #[test]
    fn the_picture_is_back_after_a_restore() {
        const BASE: u64 = 0x4000_0000;
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let adapter =
            |screen: &Arc<Framebuffer>| VirtioGpu::with_irq(ram.clone(), screen.clone(), Box::new(|_| {}), false);
        let screen = Arc::new(Framebuffer::new(64, 64));
        let mut before = adapter(&screen);
        let pixels: Vec<u8> = (0..4u32).flat_map(|p| (p * 0x11).to_le_bytes()).collect();
        ram.write(BASE, &pixels);
        {
            let mut e = before.engine.lock().unwrap();
            e.execute(&command(CMD_CREATE_2D, &[1, 1, 2, 2]));
            e.execute(&command(CMD_ATTACH_BACKING, &[1, 1, BASE as u32, 0, 16, 0]));
            e.execute(&command(CMD_TRANSFER, &[0, 0, 2, 2, 0, 0, 1, 0]));
            e.execute(&command(CMD_SET_SCANOUT, &[0, 0, 2, 2, 0, 1]));
            e.execute(&command(CMD_FLUSH, &[0, 0, 2, 2, 1, 0]));
        }
        before.regs.status = 15;
        let mut w = Writer::default();
        before.save_state(&mut w).unwrap();

        let shown = Arc::new(Framebuffer::new(64, 64));
        let mut after = adapter(&shown);
        let mut r = Reader::new(&w.0);
        after.restore_state(&mut r).unwrap();
        r.finish().unwrap();
        let (mut was, mut is) = (Vec::new(), Vec::new());
        assert_eq!(screen.read_pixels(&mut was), shown.read_pixels(&mut is));
        assert_eq!((was, after.regs.status), (is, 15));
    }
}
