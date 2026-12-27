//! Where the monitors of a guest with several lie in its desktop, which the guest's tablet is spread over: an absolute
//! pointer says a place of the whole desktop, not of a monitor.
//!
//! The host is not told the guest's arrangement. Where every monitor shows a part of one picture, as X does, the parts
//! say it, and stay right when the user moves the monitors about in the guest. Otherwise (a picture for each monitor,
//! as Wayland compositors make) they are taken to be side by side, the first on the left, tops level.

use crate::input::{along, POINTER_MAX};
use notvm_core::fb::Framebuffer;

/// A monitor as the guest drives it: the size of its picture, and what [`Framebuffer::source`] says.
pub type Shown = ((u32, u32), Option<(u32, u32, u32)>);

/// Whether monitor `number` is part of the desktop: one the guest shows something on (`own`), or else the first
/// while it shows nothing on `any`.
pub fn takes_pointer(number: usize, own: bool, any: bool) -> bool {
    own || (number == 0 && !any)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Debug, PartialEq)]
pub struct Desktop {
    /// `None` for a monitor the guest shows nothing on, which is no part of its desktop.
    monitors: Vec<Option<Area>>,
    width: u32,
    height: u32,
}

impl Desktop {
    /// The desktop of the machine whose first monitor is `first`.
    pub fn read(first: &Framebuffer) -> Desktop {
        let shown = |fb: &Framebuffer| (fb.picture_size(), fb.source());
        let mut all = vec![shown(first)];
        all.extend(first.other_monitors().iter().map(|fb| shown(fb)));
        Desktop::of(&all)
    }

    /// The first monitor counts while the guest shows nothing on any: firmware and early boot draw there.
    pub fn of(monitors: &[Shown]) -> Desktop {
        let any = monitors.iter().any(|m| m.1.is_some());
        let lit = |number: usize, shown: &Shown| takes_pointer(number, shown.1.is_some(), any);
        let mut used = monitors.iter().enumerate().filter(|&(n, m)| lit(n, m)).map(|(_, m)| m.1);
        // One picture behind all of them, of which each shows its part.
        let first = used.next().flatten().map(|(resource, ..)| resource);
        let one = first.is_some() && used.all(|source| source.map(|s| s.0) == first);
        let parts = || monitors.iter().enumerate().filter(|&(n, m)| lit(n, m)).filter_map(|(_, m)| m.1);
        let left = parts().map(|(_, x, _)| x).min().unwrap_or(0);
        let top = parts().map(|(_, _, y)| y).min().unwrap_or(0);
        let mut beside = 0;
        let areas: Vec<Option<Area>> = monitors
            .iter()
            .enumerate()
            .map(|(number, shown)| {
                if !lit(number, shown) {
                    return None;
                }
                let (width, height) = shown.0;
                let (x, y) = match shown.1 {
                    Some((_, x, y)) if one => (x - left, y - top),
                    _ => (beside, 0),
                };
                beside += width;
                Some(Area { x, y, width, height })
            })
            .collect();
        let width = areas.iter().flatten().map(|a| a.x + a.width).max().unwrap_or(0).max(1);
        let height = areas.iter().flatten().map(|a| a.y + a.height).max().unwrap_or(0).max(1);
        Desktop { monitors: areas, width, height }
    }

    fn area(&self, monitor: usize) -> Option<Area> {
        self.monitors.get(monitor).copied().flatten()
    }

    /// The tablet's place for the middle of a pixel of `monitor`, so that rounding in the guest lands on it.
    pub fn pixel(&self, monitor: usize, (x, y): (u32, u32)) -> Option<(u16, u16)> {
        let area = self.area(monitor)?;
        let middle =
            |at: u32, size: u32| ((u64::from(at) * 2 + 1) * u64::from(POINTER_MAX) / (u64::from(size) * 2)) as u16;
        Some((middle(area.x + x, self.width), middle(area.y + y, self.height)))
    }

    /// The tablet's place for a pointer at `at`, in pixels of the picture of `monitor`, which is shown `scale` times
    /// their size. `within` says the pointer is in that monitor's window, where the bars beside the picture count as
    /// its edge; dragged out of it, the pointer goes on into the rest of the desktop.
    pub fn pointer(&self, monitor: usize, at: (f64, f64), scale: f64, within: bool) -> Option<(u16, u16)> {
        let area = self.area(monitor)?;
        let place = |at: f64, from: u32, size: u32, whole: u32| {
            let at = if within { at.clamp(0.0, (f64::from(size) - 1.0 / scale).max(0.0)) } else { at };
            along((f64::from(from) + at) * scale, f64::from(whole) * scale)
        };
        Some((place(at.0, area.x, area.width, self.width), place(at.1, area.y, area.height, self.height)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (u32, u32) = (1000, 500);

    fn areas(desktop: &Desktop) -> Vec<Option<(u32, u32)>> {
        desktop.monitors.iter().map(|a| a.map(|a| (a.x, a.y))).collect()
    }

    #[test]
    fn a_picture_each_puts_the_monitors_side_by_side() {
        let desktop = Desktop::of(&[(HD, Some((1, 0, 0))), ((800, 600), Some((2, 0, 0)))]);
        assert_eq!(areas(&desktop), [Some((0, 0)), Some((1000, 0))]);
        assert_eq!((desktop.width, desktop.height), (1800, 600));
    }

    #[test]
    fn parts_of_one_picture_say_where_the_monitors_are() {
        // The second moved to the left of the first in the guest's settings.
        let desktop = Desktop::of(&[(HD, Some((7, 800, 0))), ((800, 600), Some((7, 0, 0)))]);
        assert_eq!(areas(&desktop), [Some((800, 0)), Some((0, 0))]);
        // Below, and then a clone, as a console makes.
        let below = Desktop::of(&[(HD, Some((7, 0, 0))), (HD, Some((7, 0, 500)))]);
        assert_eq!((areas(&below), below.width, below.height), (vec![Some((0, 0)), Some((0, 500))], 1000, 1000));
        let clone = Desktop::of(&[(HD, Some((7, 0, 0))), (HD, Some((7, 0, 0)))]);
        assert_eq!((areas(&clone), clone.width), (vec![Some((0, 0)), Some((0, 0))], 1000));
    }

    #[test]
    fn a_monitor_the_guest_leaves_dark_takes_no_room() {
        let desktop = Desktop::of(&[(HD, Some((1, 0, 0))), (HD, None), (HD, Some((3, 0, 0)))]);
        assert_eq!(areas(&desktop), [Some((0, 0)), None, Some((1000, 0))]);
        assert_eq!(desktop.pointer(1, (10.0, 10.0), 1.0, true), None);
        // Firmware draws on the first without a driver.
        let early = Desktop::of(&[(HD, None), (HD, None)]);
        assert_eq!((areas(&early), early.width), (vec![Some((0, 0)), None], 1000));
    }

    #[test]
    fn the_first_monitor_switched_off_takes_no_room_either() {
        let desktop = Desktop::of(&[(HD, None), (HD, Some((7, 0, 0)))]);
        assert_eq!(areas(&desktop), [None, Some((0, 0))]);
        assert_eq!(desktop.width, 1000);
        assert_eq!(desktop.pointer(1, (0.0, 250.0), 1.0, true).unwrap().0, 0);
    }

    #[test]
    fn a_pixel_of_either_monitor_has_its_place_in_the_whole() {
        let desktop = Desktop::of(&[(HD, Some((1, 0, 0))), (HD, Some((2, 0, 0)))]);
        let back = |value: u16, whole: u32| u32::from(value) * whole / (u32::from(POINTER_MAX) + 1);
        for (monitor, x, whole_x) in [(0, 0, 0), (0, 999, 999), (1, 0, 1000), (1, 999, 1999)] {
            let (at, down) = desktop.pixel(monitor, (x, 250)).unwrap();
            assert_eq!((back(at, 2000), back(down, 500)), (whole_x, 250), "{monitor} {x}");
        }
        assert_eq!(desktop.pixel(2, (0, 0)), None);
        // One monitor is as it always was.
        let one = Desktop::of(&[(HD, Some((1, 0, 0)))]);
        assert_eq!(one.pixel(0, (10, 20)), Some((344, 1343)));
    }

    #[test]
    fn the_pointer_keeps_to_its_window_and_crosses_when_dragged_out() {
        let desktop = Desktop::of(&[(HD, Some((1, 0, 0))), (HD, Some((2, 0, 0)))]);
        let across = |monitor, x, within| desktop.pointer(monitor, (x, 100.0), 1.0, within).unwrap().0;
        let half = POINTER_MAX / 2;
        // The bar right of the first picture is its last column, not the second monitor's first.
        assert!(across(0, 1100.0, true) < half);
        assert!(across(0, 1100.0, false) > half);
        assert!(across(1, 0.0, true) > half);
        assert!(across(1, -100.0, false) < half);
        // The desktop's own edges are reached, and nothing goes past them.
        assert_eq!(across(0, -5000.0, false), 0);
        assert_eq!(across(1, 999.0, true), POINTER_MAX);
        assert_eq!(across(1, 5000.0, false), POINTER_MAX);
    }
}
