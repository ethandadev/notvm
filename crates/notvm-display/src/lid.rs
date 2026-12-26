//! A laptop's lid closing as a machine is suspended and opening as it resumes: where the picture's corners are and how
//! bright it is at each moment. Arithmetic only, with y growing downwards; with Reduce Motion there is no movement.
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

    /// How much of the picture's light is left, from 1 upright to 0.25 shut.
    pub fn brightness(self) -> f64 {
        1.0 - 0.75 * self.angle / SHUT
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
    fn opening_is_closing_backwards() {
        let shutting = Lid::at(Move::Close, ms(70), false).unwrap();
        let opening = Lid::at(Move::Open, ms(360), false).unwrap();
        assert!((shutting.angle - opening.angle).abs() < 1e-9);
        assert_eq!(Lid::at(Move::Open, ms(0), false).unwrap().angle, SHUT);
    }
}
