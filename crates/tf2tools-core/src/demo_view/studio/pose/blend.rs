//! Sequence blending: grid cells, delta and non-delta layers, and autolayers.

use std::cell::Cell;

use crate::demo_view::studio::values::blend;
use crate::demo_view::studio::{BonePose, MAX_BONES, Sequence};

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

pub(crate) const SEQ_LOOPING: i32 = 0x0001;
pub(crate) const SEQ_DELTA: i32 = 0x0004;
pub(crate) const SEQ_POST: i32 = 0x0010;
pub(crate) const SEQ_REALTIME: i32 = 0x0100;
pub(crate) const AL_SPLINE: i32 = 0x0040;
pub(crate) const AL_XFADE: i32 = 0x0080;
pub(crate) const AL_NOBLEND: i32 = 0x0200;
pub(crate) const AL_LOCAL: i32 = 0x1000;
pub(crate) const AL_POSE: i32 = 0x4000;
/// How deep autolayers nest; the sequence `accumulate` is first called with is depth 0.
pub(crate) const MAX_LAYER_DEPTH: usize = 4;
/// Sequence visits one pose may spend, so a model listing many self-referencing layers
/// costs a bounded amount instead of layers to the power of the depth.
pub(crate) const MAX_LAYER_VISITS: u16 = 64;

/// What a sequence blend reads: the rig's sequences and clips and the moment being posed.
pub(crate) struct Layers<'a> {
    pub(crate) sequences: &'a [Sequence],
    pub(crate) clips: &'a dyn Clips,
    /// The world value of every merged pose parameter.
    pub(crate) values: &'a [f32],
    /// Seconds of the demo tick, for real-time sequences.
    pub(crate) time: f64,
    /// Visits left for this pose; start it at `MAX_LAYER_VISITS`.
    pub(crate) budget: Cell<u16>,
}

/// Blends sequence `seq` at `cycle` into `pose` with `weight`, then its autolayers.
pub(crate) fn accumulate(
    layers: &Layers<'_>,
    seq: usize,
    cycle: f32,
    weight: f32,
    depth: usize,
    pose: &mut [BonePose],
) {
    if depth > MAX_LAYER_DEPTH || layers.budget.get() == 0 {
        return;
    }
    layers.budget.set(layers.budget.get() - 1);
    let Some(sequence) = layers.sequences.get(seq) else {
        return;
    };
    let Some(first) = sequence.animation(0, 0).and_then(|a| layers.clips.clip(a)) else {
        return;
    };
    // A NaN weight counts as no weight.
    if weight.is_nan() || weight <= 0. {
        return;
    }
    let weight = weight.min(1.);
    let mut cycle = if cycle.is_finite() { cycle } else { 0. };
    if sequence.flags & SEQ_REALTIME != 0 {
        let duration = first.frames.saturating_sub(1) as f64 / f64::from(first.fps);
        cycle = if duration > 0. && duration.is_finite() {
            (layers.time / duration).rem_euclid(1.) as f32
        } else {
            0.
        };
    }
    let frame = cycle * first.frames.saturating_sub(1) as f32;
    // Grid scratch lives in its own frame and is gone before the autolayers recurse.
    apply(
        sequence,
        &grid_pose(layers, sequence, frame, pose.len()),
        weight,
        pose,
    );

    for layer in &sequence.autolayers {
        if layer.flags & AL_LOCAL != 0 {
            continue;
        }
        // A layer with no range plays along with its parent, as Source does.
        if layer.start == layer.end {
            accumulate(layers, layer.sequence, cycle, weight, depth + 1, pose);
            continue;
        }
        let index = if layer.flags & AL_POSE != 0 {
            layer
                .pose
                .and_then(|p| layers.values.get(p).copied())
                .unwrap_or(0.)
        } else {
            cycle
        };
        if !(index >= layer.start && index < layer.end) {
            continue;
        }
        let mut s = if index < layer.peak && layer.start != layer.peak {
            (index - layer.start) / (layer.peak - layer.start)
        } else if index > layer.tail && layer.end != layer.tail {
            (layer.end - index) / (layer.end - layer.tail)
        } else {
            1.
        };
        if layer.flags & AL_SPLINE != 0 {
            s = s * s * (3. - 2. * s);
        }
        let layer_weight = if layer.flags & AL_XFADE != 0 && index > layer.tail {
            s * weight / (1. - weight + s * weight)
        } else if layer.flags & AL_NOBLEND != 0 {
            s
        } else {
            weight * s
        };
        let layer_cycle = if layer.flags & AL_POSE != 0 {
            cycle
        } else {
            (cycle - layer.start) / (layer.end - layer.start)
        };
        accumulate(
            layers,
            layer.sequence,
            layer_cycle,
            layer_weight,
            depth + 1,
            pose,
        );
    }
}

/// The sequence's grid sampled at `frame`: the cell under the pose parameters, blended
/// bilinearly toward its neighbours. Zero fractions skip the neighbour so corners stay exact.
fn grid_pose(
    layers: &Layers<'_>,
    sequence: &Sequence,
    frame: f32,
    bones: usize,
) -> [BonePose; MAX_BONES] {
    let n = bones.min(MAX_BONES);
    let (i0, s0) = axis_cell(sequence, 0, layers.values);
    let (i1, s1) = axis_cell(sequence, 1, layers.values);
    let row = |y: usize, out: &mut [BonePose]| {
        sample_cell(layers, sequence, i0, y, frame, out);
        if s0 > 0. {
            let mut next = [BonePose::IDENTITY; MAX_BONES];
            sample_cell(layers, sequence, i0 + 1, y, frame, &mut next[..n]);
            lerp(out, &next[..n], s0);
        }
    };
    let mut out = [BonePose::IDENTITY; MAX_BONES];
    row(i1, &mut out[..n]);
    if s1 > 0. {
        let mut below = [BonePose::IDENTITY; MAX_BONES];
        row(i1 + 1, &mut below[..n]);
        lerp(&mut out[..n], &below[..n], s1);
    }
    out
}

fn sample_cell(
    layers: &Layers<'_>,
    sequence: &Sequence,
    x: usize,
    y: usize,
    frame: f32,
    out: &mut [BonePose],
) {
    if let Some(anim) = sequence.animation(x, y) {
        layers.clips.sample(anim, frame, out);
    }
}

/// Moves every bone of `a` toward `b` by `t`.
pub(crate) fn lerp(a: &mut [BonePose], b: &[BonePose], t: f32) {
    for (p, q) in a.iter_mut().zip(b) {
        p.pos = std::array::from_fn(|k| p.pos[k] + (q.pos[k] - p.pos[k]) * t);
        p.quat = blend(p.quat, q.quat, t);
    }
}

/// Lays `sampled` over `pose` by `weight` and each bone's weight: added for delta
/// sequences, blended toward otherwise.
fn apply(sequence: &Sequence, sampled: &[BonePose], weight: f32, pose: &mut [BonePose]) {
    let delta = sequence.flags & SEQ_DELTA != 0;
    let post = sequence.flags & SEQ_POST != 0;
    for (b, (p, d)) in pose.iter_mut().zip(sampled).enumerate() {
        let s = weight * sequence.bone_weights.get(b).copied().unwrap_or(0.);
        if s.is_nan() || s <= 0. {
            continue;
        }
        if delta {
            let turn = qscale(d.quat, s);
            p.quat = normalise(if post {
                qmul(p.quat, turn)
            } else {
                qmul(turn, p.quat)
            });
            p.pos = std::array::from_fn(|k| p.pos[k] + d.pos[k] * s);
        } else {
            p.quat = blend(p.quat, d.quat, s);
            p.pos = std::array::from_fn(|k| p.pos[k] + (d.pos[k] - p.pos[k]) * s);
        }
    }
}

fn normalise(q: [f32; 4]) -> [f32; 4] {
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len > 0. { q.map(|v| v / len) } else { q }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::AutoLayer;
    use crate::demo_view::studio::pose::test_model::{
        FakeClip, FakeClips, bind, grid, near, quat_z, seq,
    };

    fn layers<'a>(
        sequences: &'a [Sequence],
        clips: &'a dyn Clips,
        values: &'a [f32],
    ) -> Layers<'a> {
        Layers {
            sequences,
            clips,
            values,
            time: 0.,
            budget: Cell::new(MAX_LAYER_VISITS),
        }
    }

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

    #[test]
    fn a_grid_corner_is_that_animation_and_between_them_it_is_bilinear() {
        let corners = [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [10., 10., 0.]];
        let clips = FakeClips(corners.iter().map(|&c| FakeClip::at(c)).collect());
        let seqs = [grid(
            "run",
            [2, 2],
            [Some(0), Some(1)],
            [0., 0.],
            [1., 1.],
            vec![0, 1, 2, 3],
        )];
        let mut pose = bind();
        accumulate(&layers(&seqs, &clips, &[1., 0.]), 0, 0., 1., 0, &mut pose);
        assert!(near(&pose[0].pos(), &[10., 0., 0.], 1e-5), "{:?}", pose[0]);
        let mut pose = bind();
        accumulate(
            &layers(&seqs, &clips, &[0.25, 0.5]),
            0,
            0.,
            1.,
            0,
            &mut pose,
        );
        assert!(near(&pose[0].pos(), &[2.5, 5., 0.], 1e-5), "{:?}", pose[0]);
    }

    #[test]
    fn a_zero_delta_changes_nothing_and_a_delta_adds_by_weight() {
        let clips = FakeClips(vec![
            FakeClip::at([1., 2., 3.]).turned(0, quat_z(10.)),
            FakeClip::at([0.; 3]).delta(),
            FakeClip::at([4., 0., 0.]).turned(0, quat_z(90.)).delta(),
        ]);
        let (mut zero, mut push) = (seq("zero", 1), seq("push", 2));
        zero.flags |= SEQ_DELTA;
        push.flags |= SEQ_DELTA;
        let seqs = [seq("base", 0), zero, push];
        let l = layers(&seqs, &clips, &[]);
        let mut pose = bind();
        accumulate(&l, 0, 0., 1., 0, &mut pose);
        let before = pose.clone();
        accumulate(&l, 1, 0., 1., 0, &mut pose);
        for (a, b) in pose.iter().zip(&before) {
            assert!(
                near(&a.pos(), &b.pos(), 1e-6) && near(&a.quat(), &b.quat(), 1e-6),
                "{a:?}"
            );
        }
        accumulate(&l, 2, 0., 0.5, 0, &mut pose);
        assert!(near(&pose[0].pos(), &[3., 2., 3.], 1e-5), "{:?}", pose[0]);
        assert!(near(&pose[0].quat(), &quat_z(55.), 1e-5), "{:?}", pose[0]);
    }

    #[test]
    fn bone_weights_keep_a_layer_off_bones_it_does_not_weight() {
        let clips = FakeClips(vec![FakeClip::at([5., 0., 0.]).turned(1, quat_z(90.))]);
        let mut upper = seq("upper", 0);
        upper.bone_weights = vec![0., 1., 1.];
        let seqs = [upper];
        let mut pose = bind();
        accumulate(&layers(&seqs, &clips, &[]), 0, 0., 1., 0, &mut pose);
        assert_eq!(pose[0], bind()[0], "bone 0 has weight 0");
        assert!(near(&pose[1].quat(), &quat_z(90.), 1e-5));
    }

    // A main sequence at x = 0 with one non-delta layer at x = 10 (moving 1 a frame).
    fn layered(
        flags: i32,
        start: f32,
        peak: f32,
        tail: f32,
        end: f32,
    ) -> (Vec<Sequence>, FakeClips) {
        let clips = FakeClips(vec![
            FakeClip::at([0.; 3]),
            FakeClip::at([10., 0., 0.]).moving([1., 0., 0.]),
        ]);
        let mut main = seq("main", 0);
        main.autolayers = vec![AutoLayer {
            sequence: 1,
            pose: Some(0),
            flags,
            start,
            peak,
            tail,
            end,
        }];
        (vec![main, seq("layer", 1)], clips)
    }

    fn root_x(seqs: &[Sequence], clips: &FakeClips, values: &[f32], cycle: f32) -> f32 {
        let mut pose = bind();
        accumulate(&layers(seqs, clips, values), 0, cycle, 1., 0, &mut pose);
        pose[0].pos()[0]
    }

    #[test]
    fn a_pose_driven_layer_ramps_in_holds_and_ramps_out() {
        let (seqs, clips) = layered(AL_POSE, 0., 1., 2., 3.);
        assert!((root_x(&seqs, &clips, &[0.5], 0.) - 5.).abs() < 1e-5);
        assert!((root_x(&seqs, &clips, &[1.5], 0.) - 10.).abs() < 1e-5);
        assert!((root_x(&seqs, &clips, &[2.75], 0.) - 2.5).abs() < 1e-5);
        assert_eq!(
            root_x(&seqs, &clips, &[3.], 0.),
            0.,
            "the end is outside the layer"
        );
        let (seqs, clips) = layered(AL_POSE | AL_SPLINE, 0., 1., 2., 3.);
        let x = root_x(&seqs, &clips, &[0.25], 0.);
        assert!((x - 10. * 0.15625).abs() < 1e-5, "spline ramp {x}");
        let (seqs, clips) = layered(AL_POSE | AL_LOCAL, 0., 1., 2., 3.);
        assert_eq!(
            root_x(&seqs, &clips, &[1.5], 0.),
            0.,
            "local layers are skipped"
        );
    }

    #[test]
    fn a_cycle_ranged_layer_plays_its_own_cycle_inside_the_range() {
        let (seqs, clips) = layered(0, 0.5, 0.5, 1., 1.);
        assert_eq!(root_x(&seqs, &clips, &[], 0.25), 0., "before the range");
        // Cycle 0.75 is halfway through 0.5..1: layer frame 5 of 11, x = 10 + 5.
        assert!((root_x(&seqs, &clips, &[], 0.75) - 15.).abs() < 1e-5);
        // start == end: always on at the parent's weight, playing the parent's cycle (frame 5).
        let (seqs, clips) = layered(0, 0., 0., 0., 0.);
        assert!(
            (root_x(&seqs, &clips, &[], 0.5) - 15.).abs() < 1e-5,
            "start == end keeps the parent cycle"
        );
    }

    #[test]
    fn a_layer_that_lists_itself_stops_at_the_depth_cap() {
        let clips = FakeClips(vec![
            FakeClip::at([0.; 3]),
            FakeClip::at([1., 0., 0.]).delta(),
        ]);
        let again = AutoLayer {
            sequence: 1,
            pose: None,
            flags: 0,
            start: 0.,
            peak: 0.,
            tail: 0.,
            end: 0.,
        };
        let mut layer = seq("again", 1);
        layer.flags |= SEQ_DELTA;
        layer.autolayers = vec![again.clone()];
        let mut main = seq("main", 0);
        main.autolayers = vec![again];
        let seqs = [main, layer];
        assert_eq!(root_x(&seqs, &clips, &[], 0.), MAX_LAYER_DEPTH as f32);
    }

    #[test]
    fn missing_sequences_and_animations_leave_the_pose_alone() {
        let clips = FakeClips(vec![FakeClip::at([7., 0., 0.])]);
        let seqs = [seq("gone", 42)];
        let mut pose = bind();
        accumulate(&layers(&seqs, &clips, &[]), 0, 0., 1., 0, &mut pose);
        accumulate(&layers(&seqs, &clips, &[]), 9, 0., 1., 0, &mut pose);
        accumulate(
            &layers(&seqs, &clips, &[]),
            0,
            f32::NAN,
            f32::NAN,
            0,
            &mut pose,
        );
        assert_eq!(pose, bind());
    }

    #[test]
    fn a_post_delta_turns_after_the_pose_and_a_plain_delta_before_it() {
        let h = 45f32.to_radians();
        let quat_x90 = [h.sin(), 0., 0., h.cos()];
        let clips = FakeClips(vec![
            FakeClip::at([0.; 3]).turned(0, quat_x90),
            FakeClip::at([0.; 3]).turned(0, quat_z(90.)).delta(),
        ]);
        let mut pre = seq("pre", 1);
        pre.flags |= SEQ_DELTA;
        let mut post = pre.clone();
        post.flags |= SEQ_POST;
        let seqs = [seq("base", 0), pre, post];
        let l = layers(&seqs, &clips, &[]);
        let turned = |delta: usize| {
            let mut pose = bind();
            accumulate(&l, 0, 0., 1., 0, &mut pose);
            accumulate(&l, delta, 0., 1., 0, &mut pose);
            pose[0].quat()
        };
        let (before, after) = (qmul(quat_z(90.), quat_x90), qmul(quat_x90, quat_z(90.)));
        assert!(!near(&before, &after, 1e-3), "the axes must not commute");
        assert!(near(&turned(1), &before, 1e-5), "{:?}", turned(1));
        assert!(near(&turned(2), &after, 1e-5), "{:?}", turned(2));
    }

    // Counts samples and panics well past any sane budget, so unbounded fan-out fails fast.
    struct Counting(FakeClips, std::cell::Cell<usize>);

    impl Clips for Counting {
        fn clip(&self, anim: usize) -> Option<Clip> {
            self.0.clip(anim)
        }

        fn sample(&self, anim: usize, frame: f32, out: &mut [BonePose]) {
            self.1.set(self.1.get() + 1);
            assert!(self.1.get() <= 10_000, "autolayer fan-out is unbounded");
            self.0.sample(anim, frame, out);
        }
    }

    #[test]
    fn many_self_listing_layers_spend_one_budget_per_pose() {
        let clips = Counting(
            FakeClips(vec![
                FakeClip::at([0.; 3]),
                FakeClip::at([1., 0., 0.]).delta(),
            ]),
            std::cell::Cell::new(0),
        );
        let again = AutoLayer {
            sequence: 1,
            pose: None,
            flags: 0,
            start: 0.,
            peak: 0.,
            tail: 0.,
            end: 0.,
        };
        let mut layer = seq("again", 1);
        layer.flags |= SEQ_DELTA;
        layer.autolayers = vec![again.clone(); 50];
        let mut main = seq("main", 0);
        main.autolayers = vec![again; 50];
        let seqs = [main, layer];
        let l = layers(&seqs, &clips, &[]);
        let mut pose = bind();
        accumulate(&l, 0, 0., 1., 0, &mut pose);
        assert!(
            clips.1.get() <= usize::from(MAX_LAYER_VISITS),
            "{} samples",
            clips.1.get()
        );
        assert!(
            pose.iter()
                .all(|b| b.pos().iter().chain(&b.quat()).all(|v| v.is_finite()))
        );
    }
}
