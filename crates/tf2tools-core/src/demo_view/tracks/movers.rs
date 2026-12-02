//! Moving brush models (doors, gates, lifts) keyed by their map model number.

use std::collections::BTreeMap;

use crate::demo_view::mesh::angle_matrix;
use crate::demo_view::snapshot::MoverRow;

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

// An angle difference folded into -180..180.
pub(crate) fn wrap(delta: f32) -> f32 {
    (delta + 180.).rem_euclid(360.) - 180.
}

/// The pose a fraction `t` of the way from `a` to `b`, angles turning the short way round.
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

/// One brush model's pose at one tick, angles folded into half a turn either way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MoverSample {
    pub tick: u32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
}

/// Every kept pose of one brush model, in tick order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MoverTrack {
    pub model: u32,
    pub samples: Vec<MoverSample>,
}

impl MoverSample {
    fn pose(&self, model: u32) -> MoverPose {
        MoverPose::new(model, self.origin, self.angles)
    }
}

/// The model of `track` at `tick`: None before its first sample, blended between samples,
/// and its last sample held after it.
pub(crate) fn pose_at(track: &MoverTrack, tick: f64) -> Option<MoverPose> {
    let s = &track.samples;
    if tick.is_nan() || s.first().is_none_or(|f| tick < f64::from(f.tick)) {
        return None;
    }
    let i = s.partition_point(|x| f64::from(x.tick) <= tick) - 1;
    let mut pose = match s.get(i + 1) {
        None => s[i].pose(track.model),
        Some(b) => {
            let a = &s[i];
            let t = ((tick - f64::from(a.tick)) / f64::from(b.tick - a.tick)) as f32;
            lerp_pose(&a.pose(track.model), &b.pose(track.model), t)
        }
    };
    pose.angles = pose.angles.map(wrap);
    Some(pose)
}

/// Turns change-only mover rows into per-model tracks.
#[derive(Debug, Default)]
pub(crate) struct MoverBuilder {
    tracks: BTreeMap<u32, Vec<MoverSample>>,
    samples: usize,
    // Rows waiting for the next kept frame, newest per model.
    pending: BTreeMap<u32, MoverRow>,
}

impl MoverBuilder {
    /// One kept frame's rows at `tick`, `prev` being the kept frame before it. A model that
    /// held still since before `prev` gets its pose again at `prev`, so motion starts there.
    pub fn push(&mut self, tick: u32, prev: Option<u32>, rows: &[MoverRow]) {
        for row in self.merged(rows).into_values() {
            self.add(tick, prev, &row);
        }
        self.pending.clear();
    }

    /// The most samples `push` could add for these rows, waiting rows included.
    pub fn added_by(&self, prev: Option<u32>, rows: &[MoverRow]) -> usize {
        let held = |model: &u32| {
            let stale = self.tracks.get(model).and_then(|s| s.last());
            usize::from(stale.zip(prev).is_some_and(|(s, p)| s.tick < p))
        };
        self.merged(rows).keys().map(|m| 1 + held(m)).sum()
    }

    // One row per model: waiting rows first, then the frame's, the last for a model winning.
    fn merged(&self, rows: &[MoverRow]) -> BTreeMap<u32, MoverRow> {
        let mut by_model = self.pending.clone();
        by_model.extend(rows.iter().map(|r| (r.model, *r)));
        by_model
    }

    /// Keeps `rows` for the next kept frame, as rows of a frame that was not kept.
    pub fn defer(&mut self, rows: &[MoverRow]) {
        for row in rows {
            self.pending.insert(row.model, *row);
        }
    }

    /// The last pose of every model, waiting rows winning, to seed a restarted builder.
    pub fn carry(&self) -> Vec<MoverRow> {
        let mut last: BTreeMap<u32, MoverRow> = self
            .tracks
            .iter()
            .filter_map(|(&model, s)| {
                let s = s.last()?;
                let (origin, angles) = (s.origin, s.angles);
                Some((
                    model,
                    MoverRow {
                        model,
                        origin,
                        angles,
                    },
                ))
            })
            .collect();
        last.extend(self.pending.iter().map(|(k, v)| (*k, *v)));
        last.into_values().collect()
    }

    /// How many samples the builder holds.
    pub fn sample_count(&self) -> usize {
        self.samples
    }

    /// The tracks by model, each shrunk to fit.
    pub fn finish(self) -> Vec<MoverTrack> {
        self.tracks
            .into_iter()
            .map(|(model, mut samples)| {
                samples.shrink_to_fit();
                MoverTrack { model, samples }
            })
            .collect()
    }

    // Appends one row as a sample, angles folded into half a turn since blends take the short
    // way: a hold first when it went still before `prev`, and the previous sample dropped
    // when it sits on the line to the new one.
    fn add(&mut self, tick: u32, prev: Option<u32>, row: &MoverRow) {
        let s = self.tracks.entry(row.model).or_default();
        let next = MoverSample {
            tick,
            origin: row.origin,
            angles: row.angles.map(wrap),
        };
        if let Some(&last) = s.last()
            && let Some(p) = prev
            && last.tick < p
            && p < tick
        {
            self.samples += push_pruned(s, row.model, MoverSample { tick: p, ..last });
        }
        self.samples += push_pruned(s, row.model, next);
    }
}

// Pushes `next`, or puts it in place of the last sample when that one lies on the line from
// the one before; returns how many samples were added.
fn push_pruned(s: &mut Vec<MoverSample>, model: u32, next: MoverSample) -> usize {
    if let [.., a, b] = s.as_mut_slice()
        && collinear(
            (a.tick, &a.pose(model)),
            (b.tick, &b.pose(model)),
            (next.tick, &next.pose(model)),
        )
    {
        *b = next;
        return 0;
    }
    s.push(next);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::demo_view::snapshot::{MoverRow, Step, TickFrame};
    use crate::demo_view::test_support::{SPT, row};
    use crate::demo_view::tracks::build::{Caps, TrackBuilder};
    use crate::demo_view::tracks::{DemoTracks, TrackCut};

    fn door(model: u32, z: f32, yaw: f32) -> MoverRow {
        MoverRow {
            model,
            origin: [100., 0., z],
            angles: [0., yaw, 0.],
        }
    }

    // One drawable player keeps every frame worth keeping.
    fn frame(tick: u32, movers: Vec<MoverRow>) -> TickFrame {
        TickFrame {
            tick,
            round_state: 4,
            rows: vec![row(1, [10., 10., 10.], 0.)],
            movers,
            ..Default::default()
        }
    }

    // Frames on every tick of `ticks`, with `rows(t)` as each one's mover rows.
    fn run(ticks: std::ops::Range<u32>, rows: impl Fn(u32) -> Vec<MoverRow>) -> Vec<TickFrame> {
        ticks.map(|t| frame(t, rows(t))).collect()
    }

    fn build_with(caps: Caps, frames: &[TickFrame]) -> DemoTracks {
        let mut builder = TrackBuilder::with_caps(caps);
        for f in frames {
            builder.push(f, SPT);
        }
        builder.finish(SPT, 0, false).expect("tracks")
    }

    fn build(frames: &[TickFrame]) -> DemoTracks {
        build_with(Caps::default(), frames)
    }

    fn z_at(t: &DemoTracks, tick: f64) -> Option<f32> {
        t.movers_at(tick).first().map(|p| p.origin()[2])
    }

    #[test]
    fn a_door_holds_until_it_moves_then_blends_and_holds_its_end() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![door(3, 0., 0.)],
            10 => vec![door(3, 10., 0.)],
            11 => vec![door(3, 20., 0.)],
            _ => vec![],
        }));
        assert_eq!(
            z_at(&tracks, -1.),
            None,
            "before its first sample the rest pose shows"
        );
        assert_eq!(z_at(&tracks, 5.), Some(0.));
        assert_eq!(
            z_at(&tracks, 9.),
            Some(0.),
            "held up to the frame before motion"
        );
        assert_eq!(z_at(&tracks, 9.5), Some(5.));
        assert_eq!(z_at(&tracks, 10.5), Some(15.));
        assert_eq!(z_at(&tracks, 50.), Some(20.));
        assert_eq!(tracks.movers_at(5.)[0].model(), 3);
        assert_eq!(
            tracks.mover_sample_count(),
            3,
            "the mid-ramp sample is pruned"
        );
        assert!(tracks.movers_at(f64::NAN).is_empty());
    }

    #[test]
    fn a_turning_door_takes_the_short_way_past_zero() {
        let tracks = build(&run(0..3, |t| match t {
            0 => vec![door(3, 0., 359.)],
            1 => vec![door(3, 0., 1.)],
            _ => vec![],
        }));
        let yaw = tracks.movers_at(0.5)[0].angles()[1].rem_euclid(360.);
        assert!(yaw < 1e-3 || yaw > 360. - 1e-3, "{yaw}");
        let end = tracks.movers_at(2.)[0].angles()[1].rem_euclid(360.);
        assert!((end - 1.).abs() < 1e-3, "{end}");
    }

    #[test]
    fn each_brush_model_has_its_own_track() {
        let tracks = build(&run(0..4, |t| match t {
            0 => vec![door(3, 0., 0.), door(7, 50., 0.)],
            2 => vec![door(7, 60., 0.)],
            _ => vec![],
        }));
        let poses = tracks.movers_at(3.);
        let got: Vec<(u32, f32)> = poses.iter().map(|p| (p.model(), p.origin()[2])).collect();
        assert_eq!(got, [(3, 0.), (7, 60.)]);
    }

    #[test]
    fn a_lone_opening_frame_hands_its_poses_to_the_restarted_recording() {
        let mut frames = vec![frame(5000, vec![door(3, 0., 0.)])];
        frames.extend(run(0..10, |t| match t {
            6 => vec![door(3, 30., 0.)],
            _ => vec![],
        }));
        let tracks = build(&frames);
        assert_eq!(tracks.first_tick(), 0);
        assert_eq!(
            z_at(&tracks, 0.),
            Some(0.),
            "carried to the first kept frame"
        );
        assert_eq!(z_at(&tracks, 5.), Some(0.));
        assert_eq!(z_at(&tracks, 9.), Some(30.));
    }

    #[test]
    fn rows_on_a_frame_that_steps_back_land_on_the_next_frame() {
        let mut frames = run(0..3, |t| match t {
            0 => vec![door(3, 0., 0.)],
            _ => vec![],
        });
        frames.push(frame(2, vec![door(3, 8., 0.)]));
        frames.extend(run(3..6, |_| vec![]));
        let tracks = build(&frames);
        assert_eq!(z_at(&tracks, 2.), Some(0.));
        assert_eq!(z_at(&tracks, 3.), Some(8.));
    }

    #[test]
    fn a_held_row_and_a_frame_row_for_one_model_keep_the_pruned_corner() {
        let mut frames = run(0..3, |t| vec![door(3, t as f32, 0.)]);
        frames.push(frame(2, vec![door(3, 3., 0.)]));
        frames.push(frame(3, vec![door(3, 30., 0.)]));
        let tracks = build(&frames);
        assert_eq!(z_at(&tracks, 2.), Some(2.));
        assert_eq!(z_at(&tracks, 3.), Some(30.));
        assert_eq!(tracks.mover_sample_count(), 3);
    }

    #[test]
    fn a_spinning_model_keeps_its_angles_within_half_a_turn() {
        let tracks = build(&run(0..400, |t| vec![door(3, 0., (t * 90 % 360) as f32)]));
        let samples = &tracks.movers[0].samples;
        assert!(samples.iter().all(|s| s.angles[1].abs() <= 180.));
        let yaw = tracks.movers_at(1.5)[0].angles()[1];
        assert!((yaw - 135.).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn the_mover_cap_refuses_the_whole_frame() {
        let caps = Caps {
            mover_samples: 3,
            ..Caps::default()
        };
        let mut builder = TrackBuilder::with_caps(caps);
        let steps: Vec<Step> = (10..13)
            .map(|t| {
                let f = frame(
                    t,
                    vec![door(3, (t * t) as f32, 0.), door(4, 0., t as f32 * 7.)],
                );
                builder.push(&f, SPT)
            })
            .collect();
        assert_eq!(steps, [Step::Continue, Step::Done, Step::Done]);
        let tracks = builder.finish(SPT, 0, false).expect("tracks");
        assert_eq!(tracks.cut(), Some(TrackCut::SampleCap { at_tick: 10 }));
        assert_eq!(tracks.mover_sample_count(), 2);
    }

    #[test]
    fn heap_bytes_counts_the_mover_samples() {
        let still = build(&run(0..10, |_| vec![]));
        let moving = build(&run(0..10, |t| vec![door(3, (t * t) as f32, 0.)]));
        assert_eq!(moving.mover_sample_count(), 10);
        assert!(moving.heap_bytes() >= still.heap_bytes() + 10 * size_of::<MoverSample>());
    }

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
