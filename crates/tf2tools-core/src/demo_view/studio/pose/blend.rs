//! Sequence blending: grid cells and quaternion helpers.

use crate::demo_view::studio::{BonePose, Sequence};

/// An animation's timing and the horizontal distance one loop travels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Clip {
    pub(crate) frames: usize,
    pub(crate) fps: f32,
    pub(crate) stride: f32,
}

/// Animations by merged index: their timing and loop stride, and their pose at a frame.
pub(crate) trait Clips {
    fn clip(&self, anim: usize) -> Option<Clip>;
    fn sample(&self, anim: usize, frame: f32, out: &mut [BonePose]);
}

/// Hamilton product, quaternions [x, y, z, w].
pub(crate) fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// `q`'s rotation angle scaled by `t` about the same axis, keeping the sign of w.
pub(crate) fn qscale(q: [f32; 4], t: f32) -> [f32; 4] {
    let sin_half = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
    if sin_half < 1e-6 {
        return [0., 0., 0., 1.];
    }
    // Scale the w >= 0 twin (the shorter turn), then give the result back q's sign.
    let sign = if q[3] < 0. { -1. } else { 1. };
    let half = sin_half.atan2(q[3] * sign) * t;
    let k = half.sin() / sin_half;
    [q[0] * k, q[1] * k, q[2] * k, half.cos() * sign]
}

/// Where `values` put grid axis `axis` of `seq`: (cell, fraction 0..=1).
pub(crate) fn axis_cell(seq: &Sequence, axis: usize, values: &[f32]) -> (usize, f32) {
    let n = seq.grid[axis];
    let Some(param) = seq.params[axis] else {
        return (0, 0.);
    };
    if n <= 1 {
        return (0, 0.);
    }
    let v = values
        .get(param)
        .copied()
        .filter(|v| v.is_finite())
        .unwrap_or(0.);
    // Too few keys for the grid is a malformed file; fall back to the parameter range.
    if let Some(keys) = seq
        .pose_keys
        .as_ref()
        .map(|k| &k[axis])
        .filter(|k| k.len() >= n)
    {
        // Walk segments forward; the fraction is signed so descending keys work too.
        let mut i = 0;
        let mut f = (v - keys[0]) / (keys[1] - keys[0]);
        while f > 1. && i < n - 2 {
            i += 1;
            f = (v - keys[i]) / (keys[i + 1] - keys[i]);
        }
        return (i, if f.is_finite() { f.clamp(0., 1.) } else { 0. });
    }
    let (start, end) = (seq.param_start[axis], seq.param_end[axis]);
    let range = end - start;
    let setting = if range == 0. {
        0.
    } else {
        ((v - start) / range).clamp(0., 1.)
    };
    if n == 2 {
        return (0, setting);
    }
    let scaled = setting * (n - 1) as f32;
    let i = (scaled.floor() as usize).min(n - 2);
    (i, scaled - i as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::pose::test_model::{grid, near, quat_z};

    #[test]
    fn qscale_scales_the_angle_about_the_same_axis() {
        let q = quat_z(90.);
        assert!(near(&qscale(q, 0.5), &quat_z(45.), 1e-5));
        assert!(near(&qscale(q, 0.), &[0., 0., 0., 1.], 1e-6));
        assert!(near(&qscale(q, 1.), &q, 1e-5));
        assert!(near(&qmul(quat_z(30.), quat_z(60.)), &quat_z(90.), 1e-5));
    }

    #[test]
    fn qscale_keeps_the_axis_when_w_is_negative() {
        let same = |a: [f32; 4], b: [f32; 4]| near(&a, &b, 1e-5) || near(&a, &b.map(|x| -x), 1e-5);
        let neg = quat_z(200.);
        assert!(neg[3] < 0.);
        assert!(same(qscale(neg, 1.), neg));
        assert!(same(qscale(neg, 0.5), quat_z(-80.)));
    }

    #[test]
    fn an_axis_without_keys_splits_its_range_into_cells() {
        let p = [Some(0), None];
        let two = grid("a", [2, 1], p, [0., 0.], [10., 0.], vec![0, 1]);
        assert_eq!(axis_cell(&two, 0, &[2.5]), (0, 0.25));
        assert_eq!(axis_cell(&two, 0, &[-5.]), (0, 0.));
        assert_eq!(axis_cell(&two, 0, &[50.]), (0, 1.));
        let three = grid("b", [3, 1], p, [-1., 0.], [1., 0.], vec![0, 1, 2]);
        assert_eq!(axis_cell(&three, 0, &[0.5]), (1, 0.5));
        assert_eq!(axis_cell(&three, 0, &[1.]), (1, 1.));
        assert_eq!(axis_cell(&three, 0, &[-1.]), (0, 0.));
        assert_eq!(
            axis_cell(&three, 1, &[0.5]),
            (0, 0.),
            "an axis with no parameter sits on cell 0"
        );
    }

    #[test]
    fn pose_keys_find_their_segment_in_either_direction() {
        let mut down = grid("aim", [1, 4], [None, Some(0)], [0.; 2], [0.; 2], vec![0; 4]);
        down.pose_keys = Some([vec![0.], vec![90., 45., 0., -45.]]);
        let (i, f) = axis_cell(&down, 1, &[30.]);
        assert!(i == 1 && (f - 1. / 3.).abs() < 1e-6, "{i} {f}");
        assert_eq!(axis_cell(&down, 1, &[90.]), (0, 0.));
        assert_eq!(axis_cell(&down, 1, &[-45.]), (2, 1.));
        assert_eq!(
            axis_cell(&down, 1, &[120.]),
            (0, 0.),
            "past the first key clamps"
        );
        let mut up = down.clone();
        up.pose_keys = Some([vec![0.], vec![-45., 0., 45., 90.]]);
        let (i, f) = axis_cell(&up, 1, &[30.]);
        assert!(i == 1 && (f - 2. / 3.).abs() < 1e-6, "{i} {f}");
    }
}
