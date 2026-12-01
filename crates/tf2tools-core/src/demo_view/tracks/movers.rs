//! Moving brush models (doors, gates, lifts) keyed by their map model number.

use crate::demo_view::mesh::angle_matrix;

/// Largest position step a pruned sample may hide, in map units.
const PRUNE_UNITS: f32 = 1. / 16.;
/// Largest angle step a pruned sample may hide, in degrees.
const PRUNE_DEGREES: f32 = 0.05;

/// One brush model `*N` placed by its origin and angles at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MoverPose {
    model: u32,
    origin: [f32; 3],
    angles: [f32; 3],
}

impl MoverPose {
    /// Brush model `*model` at `origin` turned by `angles` (pitch, yaw, roll in degrees).
    pub fn new(model: u32, origin: [f32; 3], angles: [f32; 3]) -> Self {
        Self {
            model,
            origin,
            angles,
        }
    }

    /// The brush model number N of the map's `*N`.
    pub fn model(&self) -> u32 {
        self.model
    }

    /// Where the model's local origin sits, in map units.
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// Pitch, yaw and roll in degrees.
    pub fn angles(&self) -> [f32; 3] {
        self.angles
    }

    /// Model-to-map transform as three rows of rotation then translation.
    pub fn matrix(&self) -> [[f32; 4]; 3] {
        let r = angle_matrix(self.angles);
        let o = self.origin;
        [0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], o[i]])
    }
}

/// `next` moved by whole turns to lie within 180 degrees of `prev`.
#[cfg_attr(not(test), expect(dead_code, reason = "the track builder uses it"))]
pub(crate) fn unwrap_angle(prev: f32, next: f32) -> f32 {
    prev + wrap(next - prev)
}

// An angle difference folded into -180..180.
fn wrap(delta: f32) -> f32 {
    (delta + 180.).rem_euclid(360.) - 180.
}

/// The pose a fraction `t` of the way from `a` to `b`, angles turning the short way round.
#[cfg_attr(not(test), expect(dead_code, reason = "the track builder uses it"))]
pub(crate) fn lerp_pose(a: &MoverPose, b: &MoverPose, t: f32) -> MoverPose {
    let mix = |x: f32, y: f32| x + (y - x) * t;
    MoverPose {
        model: a.model,
        origin: [0, 1, 2].map(|i| mix(a.origin[i], b.origin[i])),
        angles: [0, 1, 2].map(|i| a.angles[i] + wrap(b.angles[i] - a.angles[i]) * t),
    }
}

/// Whether `b`, at tick `tb`, lies close enough to the line from `a` at `ta` to `c` at `tc`
/// that dropping it changes no drawn pose by more than the prune tolerances.
#[cfg_attr(not(test), expect(dead_code, reason = "the track builder uses it"))]
pub(crate) fn collinear(a: (u32, &MoverPose), b: (u32, &MoverPose), c: (u32, &MoverPose)) -> bool {
    let span = c.0.saturating_sub(a.0);
    if span == 0 {
        return false;
    }
    let t = (b.0.saturating_sub(a.0)) as f32 / span as f32;
    let line = lerp_pose(a.1, c.1, t);
    let near = |x: [f32; 3], y: [f32; 3], tol: f32| (0..3).all(|i| (x[i] - y[i]).abs() <= tol);
    near(line.origin, b.1.origin, PRUNE_UNITS)
        && (0..3).all(|i| wrap(line.angles[i] - b.1.angles[i]).abs() <= PRUNE_DEGREES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(origin: [f32; 3], angles: [f32; 3]) -> MoverPose {
        MoverPose::new(4, origin, angles)
    }

    #[test]
    fn the_matrix_is_the_mesh_rotation_beside_the_origin() {
        let p = pose([10., -20., 30.], [15., 100., -5.]);
        let r = angle_matrix(p.angles());
        let m = p.matrix();
        for row in 0..3 {
            assert_eq!(m[row][..3], r[row]);
            assert_eq!(m[row][3], p.origin()[row]);
        }
    }

    #[test]
    fn an_unwrapped_angle_stays_within_half_a_turn() {
        assert_eq!(unwrap_angle(359., 1.), 361.);
        assert_eq!(unwrap_angle(1., 359.), -1.);
        assert_eq!(unwrap_angle(720., 10.), 730.);
        assert_eq!(unwrap_angle(0., 90.), 90.);
    }

    #[test]
    fn the_blend_turns_the_short_way_past_zero() {
        let a = pose([0.; 3], [0., 359., 0.]);
        let b = pose([0.; 3], [0., 1., 0.]);
        let mid = lerp_pose(&a, &b, 0.5);
        let yaw = mid.angles()[1].rem_euclid(360.);
        assert!(yaw < 1e-3 || yaw > 360. - 1e-3, "{yaw}");
    }

    #[test]
    fn the_blend_moves_the_origin_linearly_and_holds_at_the_ends() {
        let a = pose([0., 0., 0.], [0.; 3]);
        let b = pose([100., -40., 8.], [0., 90., 0.]);
        let q = lerp_pose(&a, &b, 0.25);
        assert_eq!(q.origin(), [25., -10., 2.]);
        assert_eq!(q.angles()[1], 22.5);
        assert_eq!(q.model(), 4);
        assert_eq!(lerp_pose(&a, &b, 0.).origin(), a.origin());
        assert_eq!(lerp_pose(&a, &b, 1.).origin(), b.origin());
    }

    #[test]
    fn a_sample_on_the_line_is_collinear_and_one_off_it_is_not() {
        let a = pose([0.; 3], [0.; 3]);
        let c = pose([100., 0., 0.], [0., 90., 0.]);
        let on = pose([50.03, 0., 0.], [0., 45.04, 0.]);
        assert!(collinear((0, &a), (5, &on), (10, &c)));
        let off = pose([50.2, 0., 0.], [0., 45., 0.]);
        assert!(!collinear((0, &a), (5, &off), (10, &c)));
        let turned = pose([50., 0., 0.], [0., 45.2, 0.]);
        assert!(!collinear((0, &a), (5, &turned), (10, &c)));
    }

    #[test]
    fn a_held_sample_before_motion_is_not_collinear() {
        let rest = pose([0.; 3], [0.; 3]);
        let moved = pose([0., 0., 64.], [0.; 3]);
        assert!(!collinear((0, &rest), (9, &rest), (10, &moved)));
        assert!(collinear((0, &rest), (9, &rest), (10, &rest)));
    }
}
