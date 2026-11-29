//! The seam between the render worker and a class's model: its skinned mesh and its posing,
//! with the real rigs read from a TF2 folder and players posed into palette blocks.

use std::path::Path;
use std::sync::Arc;

use tf2tools_core::{AnimInput, BoneMatrix, ClassRig, Team, TfClass};

use super::math::{BLU, RED};
use super::skin::{self, MAX_BONES, SkinGroup, SkinMesh, SkinParts};

/// A class's skinned mesh and its posing, as the render worker uses it.
pub trait Rig: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Bones `pose` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    fn pose(&self, input: &AnimInput, out: &mut [BoneMatrix]);
    fn heap_bytes(&self) -> usize;
}

/// Loads one class's rig from a `tf` folder; blocking; the error is the log line.
pub type RigLoader = Arc<dyn Fn(&Path, TfClass) -> Result<Arc<dyn Rig>, String> + Send + Sync>;

// A core class rig with its mesh repacked once for the GPU.
struct CoreRig {
    rig: ClassRig,
    mesh: SkinMesh,
    bones: usize,
}

impl Rig for CoreRig {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        self.bones
    }
    fn pose(&self, input: &AnimInput, out: &mut [BoneMatrix]) {
        self.rig.pose(input, out);
    }
    fn heap_bytes(&self) -> usize {
        self.rig.heap_bytes() + self.mesh.heap_bytes()
    }
}

/// `ClassRig::load`, its `RigMesh` as a `SkinMesh` (eyeballs out), and `ClassRig::pose`.
pub fn core_rigs() -> RigLoader {
    Arc::new(|tf_dir, class| {
        let rig = ClassRig::load(tf_dir, class).map_err(|e| e.to_string())?;
        let mesh = rig.mesh();
        let groups: Vec<SkinGroup> = mesh
            .groups()
            .iter()
            .map(|g| SkinGroup {
                first: g.first(),
                count: g.count(),
                eyeball: g.eyeball(),
            })
            .collect();
        let bones = rig.skeleton().bones().len();
        let parts = SkinParts {
            positions: mesh.positions(),
            normals: mesh.normals(),
            bone_indices: mesh.bone_indices(),
            bone_weights: mesh.bone_weights(),
            indices: mesh.indices(),
            groups: &groups,
        };
        let mesh = SkinMesh::new(&parts, bones).map_err(|e| e.to_string())?;
        Ok(Arc::new(CoreRig { rig, mesh, bones }) as Arc<dyn Rig>)
    })
}

/// Poses each player and appends one palette block per player at `stride`: its team colour
/// (math::RED or BLU) and model_to_world(feet, feet_yaw) composed with every bone.
pub fn pose_palettes(players: &[(&dyn Rig, AnimInput)], stride: usize, out: &mut Vec<u8>) {
    let mut scratch: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; MAX_BONES];
    for (rig, input) in players {
        let bones = &mut scratch[..rig.bones().min(MAX_BONES)];
        rig.pose(input, bones);
        let colour = match input.team() {
            Team::Red => RED,
            Team::Blue | _ => BLU,
        };
        let world = skin::model_to_world(input.feet(), input.feet_yaw());
        let start = out.len();
        out.resize(start + stride, 0);
        skin::write_block(&mut out[start..], colour, &world, bones);
    }
}
