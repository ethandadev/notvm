//! How large the guest's picture is shown: fitted to the window, or each of its pixels as one or two of the screen's.

use notvm_core::fb::MIN_SIZE;

/// Fitted to the window, at 100%, or at 200%.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Zoom {
    #[default]
    Fit,
    Actual,
    Double,
}

impl Zoom {
    pub(crate) fn number(self) -> u8 {
        match self {
            Zoom::Fit => 0,
            Zoom::Actual => 1,
            Zoom::Double => 2,
        }
    }

    pub(crate) fn from_number(number: u8) -> Option<Zoom> {
        [Zoom::Fit, Zoom::Actual, Zoom::Double].into_iter().find(|z| z.number() == number)
    }

    /// The guest screen to ask for in a window of `width` by `height` pixels, so that the whole of it shows.
    pub(crate) fn guest_size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Zoom::Double => (width / 2, height / 2),
            _ => (width, height),
        }
    }

    /// The zoom to show a picture of `picture` pixels at in `area`: fitted, if a guest that follows the window is
    /// already at the smallest screen it can have and that does not fit, since what is cut off cannot be reached.
    pub(crate) fn in_area(self, area: Area, picture: (u32, u32)) -> Zoom {
        let (width, height) = self.guest_size(area.width as u32, area.height as u32);
        let whole = shown(area, picture, self);
        let stuck = |asked: u32, least: u32, picture: u32, size: f64, room: f64| {
            asked < least && picture <= least && size > room
        };
        if stuck(width, MIN_SIZE.0, picture.0, whole.width, area.width)
            || stuck(height, MIN_SIZE.1, picture.1, whole.height, area.height)
        {
            Zoom::Fit
        } else {
            self
        }
    }

    pub(crate) fn words(self) -> &'static str {
        match self {
            Zoom::Fit => "Fit to window",
            Zoom::Actual => "100%",
            Zoom::Double => "200%",
        }
    }
}

/// A part of a window, in its pixels, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where a picture of `picture` pixels shows in `area`. Fitted, that is all of the area (the picture keeps its shape
/// inside it); otherwise it is centred on whole pixels, and cut off at the edges if it is the larger.
pub(crate) fn shown(area: Area, picture: (u32, u32), zoom: Zoom) -> Area {
    let factor = match zoom {
        Zoom::Fit => return area,
        Zoom::Actual => 1.0,
        Zoom::Double => 2.0,
    };
    let (width, height) = (f64::from(picture.0) * factor, f64::from(picture.1) * factor);
    let centred = |start: f64, room: f64, size: f64| start + ((room - size) / 2.0).floor();
    Area { x: centred(area.x, area.width, width), y: centred(area.y, area.height, height), width, height }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{guest_position, POINTER_MAX};

    /// The guest's pointer for the Mac's at `at`, as the window works it out.
    fn pointer(area: Area, picture: (u32, u32), zoom: Zoom, at: (f64, f64)) -> (u16, u16) {
        let shown = shown(area, picture, zoom);
        let picture = (f64::from(picture.0), f64::from(picture.1));
        guest_position((shown.width, shown.height), picture, (at.0 - shown.x, at.1 - shown.y))
    }

    const WINDOW: Area = Area { x: 0.0, y: 0.0, width: 2000.0, height: 1000.0 };
    const HALF: u16 = POINTER_MAX / 2 + 1;

    #[test]
    fn a_smaller_picture_is_centred_at_its_own_size_or_twice_it() {
        let actual = shown(WINDOW, (800, 400), Zoom::Actual);
        assert_eq!(actual, Area { x: 600.0, y: 300.0, width: 800.0, height: 400.0 });
        let double = shown(WINDOW, (800, 400), Zoom::Double);
        assert_eq!(double, Area { x: 200.0, y: 100.0, width: 1600.0, height: 800.0 });
        assert_eq!(shown(WINDOW, (800, 400), Zoom::Fit), WINDOW);
    }

    #[test]
    fn the_pointer_is_on_the_picture_wherever_it_shows() {
        for zoom in [Zoom::Fit, Zoom::Actual, Zoom::Double] {
            let (x, y) = pointer(WINDOW, (800, 400), zoom, (1000.0, 500.0));
            assert!(x.abs_diff(HALF) < 60 && y.abs_diff(HALF) < 60, "{zoom:?} {x} {y}");
        }
        assert_eq!(pointer(WINDOW, (800, 400), Zoom::Actual, (600.0, 300.0)), (0, 0));
        assert_eq!(pointer(WINDOW, (800, 400), Zoom::Double, (1799.0, 899.0)), (POINTER_MAX, POINTER_MAX));
        // Beside the picture the pointer stays on its edge.
        assert_eq!(pointer(WINDOW, (800, 400), Zoom::Actual, (100.0, 950.0)), (0, POINTER_MAX));
    }

    #[test]
    fn a_picture_cut_off_still_maps_what_shows() {
        // 3200 wide in a window of 2000: 600 pixels are lost on each side.
        let area = shown(WINDOW, (1600, 800), Zoom::Double);
        assert_eq!((area.x, area.y), (-600.0, -300.0));
        let (x, _) = pointer(WINDOW, (1600, 800), Zoom::Double, (0.0, 500.0));
        assert!(x.abs_diff((600.0 / 3199.0 * f64::from(POINTER_MAX)) as u16) <= 1, "{x}");
    }

    #[test]
    fn a_guest_that_can_be_no_smaller_is_fitted() {
        let window = |width: f64, height: f64| Area { x: 0.0, y: 0.0, width, height };
        for (width, height) in [(1280.0, 800.0), (1024.0, 768.0)] {
            assert_eq!(Zoom::Double.in_area(window(width, height), MIN_SIZE), Zoom::Fit, "{width}x{height}");
        }
        assert_eq!(Zoom::Actual.in_area(window(600.0, 400.0), MIN_SIZE), Zoom::Fit);
        assert_eq!(Zoom::Double.in_area(window(1920.0, 1200.0), (960, 600)), Zoom::Double);
        assert_eq!(Zoom::Double.in_area(window(1280.0, 960.0), MIN_SIZE), Zoom::Double);
        // A guest that does not follow the window keeps its zoom, cut off as it may be.
        assert_eq!(Zoom::Double.in_area(window(1200.0, 700.0), (1920, 1080)), Zoom::Double);
    }

    #[test]
    fn a_guest_at_twice_the_size_is_asked_for_half_the_pixels() {
        assert_eq!(Zoom::Double.guest_size(2000, 1000), (1000, 500));
        assert_eq!(Zoom::Actual.guest_size(2000, 1000), (2000, 1000));
    }
}
