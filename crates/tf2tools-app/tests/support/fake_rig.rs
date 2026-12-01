//! A one-bone box rig and real pose inputs for the viewer's model tests.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tf2tools_app::viewer::held::{Held, Merge};
use tf2tools_app::viewer::rig::{Rig, RigLoader};
use tf2tools_app::viewer::skin::{SkinGroup, SkinMesh, SkinParts};
use tf2tools_core::{
    AnimInput, AnimSlots, BoneMatrix, DemoTracks, Skeleton, SnapshotPlayer, Team, TfClass,
};

/// A 48 x 48 x 82 box on its feet, every vertex on bone 0, which poses `offset` from the feet.
pub struct FakeRig {
    mesh: SkinMesh,
    offset: [f32; 3],
}

impl FakeRig {
    pub fn cube(offset: [f32; 3]) -> Self {
        Self {
            mesh: box_mesh(24., 82.),
            offset,
        }
    }

    pub fn bone(offset: [f32; 3]) -> BoneMatrix {
        [
            [1., 0., 0., offset[0]],
            [0., 1., 0., offset[1]],
            [0., 0., 1., offset[2]],
        ]
    }
}

impl Rig for FakeRig {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        1
    }
    fn pose(&self, _: &AnimInput, out: &mut [BoneMatrix]) {
        if let Some(first) = out.first_mut() {
            *first = Self::bone(self.offset);
        }
    }
    fn heap_bytes(&self) -> usize {
        self.mesh.heap_bytes()
    }
}

/// A loader handing out `FakeRig::cube(offset)`, or failing for `None`, and counting its calls.
pub fn fake_loader(offset: Option<[f32; 3]>) -> (RigLoader, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader: RigLoader = Arc::new(move |_: &Path, _: TfClass| {
        counted.fetch_add(1, Ordering::SeqCst);
        match offset {
            Some(offset) => Ok(Arc::new(FakeRig::cube(offset)) as Arc<dyn Rig>),
            None => Err("no rig in this folder".to_owned()),
        }
    });
    (loader, calls)
}

/// The real pose input of one player standing at `feet` facing +x, read from tracks.
pub fn pose_input(team: Team, class: TfClass, feet: [f32; 3]) -> AnimInput {
    let frames: Vec<(u32, Vec<(u32, SnapshotPlayer)>)> = (1000..=1010u32)
        .map(|t| {
            (
                t,
                vec![(
                    1,
                    SnapshotPlayer::new(team, class, feet, 0., 0., 65., false),
                )],
            )
        })
        .collect();
    let tracks = DemoTracks::from_entity_frames(1. / 66., &frames, &[(1, "Fake")]).expect("tracks");
    let id = tracks.players()[0].id();
    tracks
        .anim_input(id, 1005., &AnimSlots::default())
        .expect("a living player")
}

/// A box `2 * half` wide and `height` tall on its feet, every vertex on bone 0.
pub fn box_mesh(half: f32, height: f32) -> SkinMesh {
    let positions: Vec<[f32; 3]> = (0..8)
        .map(|i| {
            let x = if i & 1 == 0 { -half } else { half };
            let y = if i & 2 == 0 { -half } else { half };
            let z = if i & 4 == 0 { 0. } else { height };
            [x, y, z]
        })
        .collect();
    let normals: Vec<[f32; 3]> = positions
        .iter()
        .map(|p| {
            let v = [p[0], p[1], p[2] - height / 2.];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|c| c / len)
        })
        .collect();
    const FACES: [[u16; 4]; 6] = [
        [1, 3, 7, 5],
        [0, 4, 6, 2],
        [2, 6, 7, 3],
        [0, 1, 5, 4],
        [4, 5, 7, 6],
        [0, 2, 3, 1],
    ];
    let indices: Vec<u16> = FACES
        .iter()
        .flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]])
        .collect();
    let parts = SkinParts {
        positions: &positions,
        normals: &normals,
        bone_indices: &[[0; 3]; 8],
        bone_weights: &[[1., 0., 0.]; 8],
        indices: &indices,
        groups: &[SkinGroup {
            first: 0,
            count: 36,
            eyeball: false,
        }],
    };
    SkinMesh::new(&parts, 1).expect("a valid box")
}

/// Puts its one bone `lift` above the parent's bone 0.
pub struct Lift(pub f32);

impl Merge for Lift {
    fn bones(&self) -> usize {
        1
    }
    fn apply(&self, parent: &[BoneMatrix], out: &mut [BoneMatrix]) {
        out[0] = tf2tools_app::viewer::skin::compose(&parent[0], &FakeRig::bone([0., 0., self.0]));
    }
}

/// A 16 x 16 x 6 plate on bone 0 that merges 85 units above its parent's bone 0, just over a
/// FakeRig cube's 82-unit top. It merges onto any parent, skeleton or not.
pub struct FakeHeld {
    mesh: SkinMesh,
}

impl FakeHeld {
    pub fn plate() -> Self {
        Self {
            mesh: box_mesh(8., 6.),
        }
    }
}

impl Held for FakeHeld {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn merge_onto(&self, _: Option<&Skeleton>) -> Option<Arc<dyn Merge>> {
        Some(Arc::new(Lift(85.)))
    }
    fn heap_bytes(&self) -> usize {
        self.mesh.heap_bytes()
    }
    fn gpu_bytes(&self) -> usize {
        self.mesh.gpu_bytes()
    }
}
