//! A laptop's lid closing as a machine is suspended and opening as it resumes: where the picture's corners are and how
//! bright it is at each moment, and the matrix that puts them there. With Reduce Motion there is no movement.
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::f64::consts::FRAC_PI_2;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    /// On suspend: from upright to shut.
    Close,
    /// On resume: from shut to upright.
    Open,
}

impl Move {
    pub fn lasts(self) -> Duration {
        match self {
            Move::Close => Duration::from_millis(350),
            Move::Open => Duration::from_millis(450),
        }
    }
}

/// How far a shut lid has turned: just short of a right angle, where the picture would be a line.
const SHUT: f64 = FRAC_PI_2 * 0.96;
/// How far the eye is from the hinge, in heights of the picture.
const EYE: f64 = 4.0;

/// The lid at one moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Lid {
    /// How far it has turned towards the viewer about its bottom edge, in radians: 0 is upright.
    angle: f64,
}

impl Lid {
    /// The lid `since` the movement began, or nothing: once it is over, and always with Reduce Motion.
    pub fn at(movement: Move, since: Duration, reduce_motion: bool) -> Option<Lid> {
        if reduce_motion || since >= movement.lasts() {
            return None;
        }
        let t = since.as_secs_f64() / movement.lasts().as_secs_f64();
        // Slow to start and to stop.
        let eased = t * t * (3.0 - 2.0 * t);
        let shut = match movement {
            Move::Close => eased,
            Move::Open => 1.0 - eased,
        };
        Some(Lid { angle: shut * SHUT })
    }

    /// The corners of a `width` by `height` picture: top left, top right, bottom right, bottom left. The bottom edge
    /// is the hinge and stays; the top one comes down and, nearer the eye, grows wider.
    pub fn corners(self, width: f64, height: f64) -> [(f64, f64); 4] {
        let near = EYE / (EYE - self.angle.sin());
        let top = height * (1.0 - self.angle.cos());
        let out = width * (near - 1.0) / 2.0;
        [(-out, top), (width + out, top), (width, height), (0.0, height)]
    }

    /// The matrix, as Core Animation's `CATransform3D` has its sixteen numbers, that puts a picture where
    /// [`Lid::corners`] says. The picture is `height` high, centred on `centre` across and standing on `hinge`, both
    /// measured from the point the matrix is applied about; `up` is 1 where y grows upwards and -1 where it grows
    /// downwards.
    pub fn transform(self, centre: f64, hinge: f64, height: f64, up: f64) -> [f64; 16] {
        // A point `v` above the hinge is seen at `k * v / (1 - s * v)`, and that much wider across.
        let s = self.angle.sin() / (EYE * height);
        let k = self.angle.cos() * (1.0 - height * s);
        let w = 1.0 + s * up * hinge;
        #[rustfmt::skip]
        let matrix = [
            1.0, 0.0, 0.0, 0.0,
            -centre * s * up, k - hinge * s * up, 0.0, -s * up,
            0.0, 0.0, 1.0, 0.0,
            centre * s * up * hinge, hinge * (w - k), 0.0, w,
        ];
        matrix
    }

    /// How much of the picture's light is left, from 1 upright to 0.25 shut.
    pub fn brightness(self) -> f64 {
        1.0 - 0.75 * self.angle / SHUT
    }
}

/// Whether the Mac is set to reduce motion, in which case there is no lid to see.
pub fn reduce_motion() -> bool {
    // SAFETY: the shared workspace, which any thread may ask, and a property of it that says yes or no.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn there_is_none_with_reduce_motion_or_once_it_is_over() {
        for movement in [Move::Close, Move::Open] {
            assert_eq!(Lid::at(movement, ms(0), true), None);
            assert_eq!(Lid::at(movement, ms(100), true), None);
            assert_eq!(Lid::at(movement, movement.lasts(), false), None);
        }
    }

    #[test]
    fn closing_starts_upright_and_comes_down_without_turning_back() {
        let flat = Lid::at(Move::Close, ms(0), false).unwrap();
        assert_eq!(flat.corners(1600.0, 1000.0), [(0.0, 0.0), (1600.0, 0.0), (1600.0, 1000.0), (0.0, 1000.0)]);
        assert_eq!(flat.brightness(), 1.0);
        let mut last = flat;
        for t in 1..350 {
            let now = Lid::at(Move::Close, ms(t), false).unwrap();
            let (top, before) = (now.corners(1600.0, 1000.0)[0], last.corners(1600.0, 1000.0)[0]);
            assert!(top.1 >= before.1 && top.1 < 1000.0 && top.0 <= before.0, "at {t}: {before:?} then {top:?}");
            assert!(now.brightness() <= last.brightness() && now.brightness() >= 0.25);
            last = now;
        }
        assert!(last.corners(1600.0, 1000.0)[0].1 > 900.0);
    }

    #[test]
    fn the_matrix_puts_the_corners_where_the_lid_has_them() {
        let (width, height) = (1600.0, 1000.0);
        let lid = Lid::at(Move::Close, ms(200), false).unwrap();
        // With the matrix applied about the middle of the picture, about a corner, and either way up.
        for (anchor, up) in [((800.0, 500.0), -1.0), ((0.0, 0.0), -1.0), ((0.0, 0.0), 1.0), ((400.0, 900.0), 1.0)] {
            // Downwards, as `corners` counts, or upwards.
            let there = |(x, y): (f64, f64)| (x - anchor.0, if up < 0.0 { y } else { height - y } - anchor.1);
            let hinge = there((0.0, height)).1;
            let m = lid.transform(width / 2.0 - anchor.0, hinge, height, up);
            let flat = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
            for (corner, expected) in flat.into_iter().zip(lid.corners(width, height)) {
                let (x, y) = there(corner);
                let w = x * m[3] + y * m[7] + m[15];
                let seen = ((x * m[0] + y * m[4] + m[12]) / w, (x * m[1] + y * m[5] + m[13]) / w);
                let expected = there(expected);
                assert!(
                    (seen.0 - expected.0).abs() < 1e-6 && (seen.1 - expected.1).abs() < 1e-6,
                    "{anchor:?} {up}: {seen:?} and not {expected:?}"
                );
            }
        }
    }

    /// Either answer will do: in a debug build the call also checks that the message's types are AppKit's.
    #[test]
    fn the_mac_is_asked_about_reduce_motion() {
        let _ = reduce_motion();
    }

    #[test]
    fn opening_is_closing_backwards() {
        let shutting = Lid::at(Move::Close, ms(70), false).unwrap();
        let opening = Lid::at(Move::Open, ms(360), false).unwrap();
        assert!((shutting.angle - opening.angle).abs() < 1e-9);
        assert_eq!(Lid::at(Move::Open, ms(0), false).unwrap().angle, SHUT);
    }
}
