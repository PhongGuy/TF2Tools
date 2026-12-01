//! A three-bone rig and frame-linear clips for the pose tests.

use super::blend::{Clip, Clips};
use crate::demo_view::studio::{BonePose, PoseParam, RigBone, Sequence};

/// One fake animation: bone `b` sits at `pos[b] + vel[b] * frame`, turned by `quat[b]`.
#[derive(Debug, Clone)]
pub(crate) struct FakeClip {
    pub(crate) frames: usize,
    pub(crate) fps: f32,
    pub(crate) stride: f32,
    pub(crate) pos: [[f32; 3]; 3],
    pub(crate) vel: [[f32; 3]; 3],
    pub(crate) quat: [[f32; 4]; 3],
}

impl FakeClip {
    /// 11 frames at 10 fps (one second), the root at `root`, bones 1 and 2 at their bind offsets.
    pub(crate) fn at(root: [f32; 3]) -> FakeClip {
        FakeClip {
            frames: 11,
            fps: 10.,
            stride: 0.,
            pos: [root, [0., 0., 10.], [0., 0., 10.]],
            vel: [[0.; 3]; 3],
            quat: [[0., 0., 0., 1.]; 3],
        }
    }

    pub(crate) fn moving(mut self, vel: [f32; 3]) -> FakeClip {
        self.vel[0] = vel;
        self
    }

    pub(crate) fn turned(mut self, bone: usize, quat: [f32; 4]) -> FakeClip {
        self.quat[bone] = quat;
        self
    }

    /// A delta clip: bones 1 and 2 add nothing.
    pub(crate) fn delta(mut self) -> FakeClip {
        self.pos[1] = [0.; 3];
        self.pos[2] = [0.; 3];
        self
    }
}

pub(crate) struct FakeClips(pub(crate) Vec<FakeClip>);

impl Clips for FakeClips {
    fn clip(&self, anim: usize) -> Option<Clip> {
        self.0.get(anim).map(|c| Clip {
            frames: c.frames,
            fps: c.fps,
            stride: c.stride,
        })
    }

    fn sample(&self, anim: usize, frame: f32, out: &mut [BonePose]) {
        let Some(c) = self.0.get(anim) else { return };
        for (b, o) in out.iter_mut().enumerate().take(3) {
            let pos = [0, 1, 2].map(|k| c.pos[b][k] + c.vel[b][k] * frame);
            *o = BonePose::new(pos, c.quat[b]);
        }
    }
}

/// A chain of three bones, each 10 up its parent, identity poseToBone.
pub(crate) fn bones() -> Vec<RigBone> {
    let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
    (0..3usize)
        .map(|b| RigBone {
            name: format!("bone{b}"),
            parent: b.checked_sub(1),
            bind: BonePose::new([0., 0., if b == 0 { 0. } else { 10. }], [0., 0., 0., 1.]),
            pose_to_bone: identity,
        })
        .collect()
}

pub(crate) fn bind() -> Vec<BonePose> {
    bones().iter().map(|b| b.bind).collect()
}

pub(crate) fn param(name: &str, start: f32, end: f32) -> PoseParam {
    PoseParam {
        name: name.to_owned(),
        start,
        end,
        loop_range: 0.,
    }
}

/// A looping 1x1 sequence playing `anim`, fading 0.2 s each way, every bone weighted 1.
pub(crate) fn seq(activity: &str, anim: usize) -> Sequence {
    Sequence {
        label: activity.to_ascii_lowercase(),
        activity: activity.to_owned(),
        flags: 0x1,
        actweight: 0,
        fade_in: 0.2,
        fade_out: 0.2,
        grid: [1, 1],
        params: [None, None],
        param_start: [0.; 2],
        param_end: [0.; 2],
        pose_keys: None,
        animations: vec![anim],
        autolayers: Vec::new(),
        bone_weights: vec![1.; 3],
    }
}

/// A looping grid over `params` from `start` to `end`, cells laid out y * grid[0] + x.
pub(crate) fn grid(
    activity: &str,
    grid: [usize; 2],
    params: [Option<usize>; 2],
    start: [f32; 2],
    end: [f32; 2],
    anims: Vec<usize>,
) -> Sequence {
    Sequence {
        grid,
        params,
        param_start: start,
        param_end: end,
        animations: anims,
        ..seq(activity, 0)
    }
}

pub(crate) fn quat_z(deg: f32) -> [f32; 4] {
    let h = deg.to_radians() / 2.;
    [0., 0., h.sin(), h.cos()]
}

pub(crate) fn near(a: &[f32], b: &[f32], eps: f32) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= eps)
}

use super::view_table::ViewTable;
use super::{BoneMatrix, Model, Poser, pose};

/// The three-bone rig with TF2's four pose parameters, posing through the real evaluator.
pub(crate) struct TestRig {
    pub(crate) bones: Vec<RigBone>,
    pub(crate) params: Vec<PoseParam>,
    pub(crate) seqs: Vec<Sequence>,
    pub(crate) clips: FakeClips,
    pub(crate) poser: Poser,
}

impl TestRig {
    pub(crate) fn new(seqs: Vec<Sequence>, clips: FakeClips) -> TestRig {
        let params = vec![
            param("body_pitch", -45., 90.),
            param("body_yaw", -45., 45.),
            param("move_x", -1., 1.),
            param("move_y", -1., 1.),
        ];
        let poser = Poser::new(&params, &seqs, &clips);
        TestRig {
            bones: bones(),
            params,
            seqs,
            clips,
            poser,
        }
    }

    fn model(&self) -> Model<'_> {
        Model {
            bones: &self.bones,
            params: &self.params,
            sequences: &self.seqs,
            clips: &self.clips,
            poser: &self.poser,
        }
    }

    pub(crate) fn pose_into(&self, input: &super::AnimInput, out: &mut [BoneMatrix]) {
        pose(&self.model(), input, out);
    }

    /// `pose_view` into three matrices pre-filled with 7.0.
    pub(crate) fn pose_view(
        &self,
        table: &ViewTable,
        input: &super::ViewInput,
    ) -> (bool, Vec<BoneMatrix>) {
        let mut out = vec![[[7.; 4]; 3]; 3];
        let drawn = super::view::pose_view(&self.model(), table, input, &mut out);
        (drawn, out)
    }

    pub(crate) fn pose(&self, input: &super::AnimInput) -> Vec<BoneMatrix> {
        let mut out = vec![[[0.; 4]; 3]; 3];
        self.pose_into(input, &mut out);
        out
    }

    pub(crate) fn root(&self, input: &super::AnimInput) -> [f32; 3] {
        let m = self.pose(input)[0];
        [m[0][3], m[1][3], m[2][3]]
    }
}
