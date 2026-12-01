//! The seam between the render worker and a class's model: its skinned mesh and its posing,
//! with the real rigs read from a TF2 folder and players posed into palette blocks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tf2tools_core::{AnimInput, BoneMatrix, ClassRig, Skeleton, Team, TfClass};

use super::held::{Held, Merge};
use super::math::{BLU, RED, WEAPON_GREY};
use super::skin::{self, MAX_BONES, SkinGroup, SkinMesh, SkinParts};

/// A class's skinned mesh and its posing, as the render worker uses it.
pub trait Rig: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Bones `pose` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    fn pose(&self, input: &AnimInput, out: &mut [BoneMatrix]);
    fn heap_bytes(&self) -> usize;
    /// The skeleton a held weapon merges onto, when the rig has one.
    fn skeleton(&self) -> Option<&Skeleton> {
        None
    }
}

/// Loads one class's rig from a `tf` folder; blocking; the error is the log line.
pub type RigLoader = Arc<dyn Fn(&Path, TfClass) -> Result<Arc<dyn Rig>, String> + Send + Sync>;

/// What the loader thread reads from one `tf` folder, opened on that thread and kept for the
/// folder's session.
pub trait ModelSource {
    fn rig(&mut self, class: TfClass) -> Result<Arc<dyn Rig>, String>;
    fn weapon(&mut self, path: &str) -> Result<Arc<dyn Held>, String>;
}

/// Opens a folder's source; blocking; the error is the log line.
pub type ModelLoader = Arc<dyn Fn(&Path) -> Result<Box<dyn ModelSource>, String> + Send + Sync>;

// A folder read through a per-class rig loader alone, with no weapons.
struct RigsOnly {
    rigs: RigLoader,
    tf_dir: PathBuf,
}

impl ModelSource for RigsOnly {
    fn rig(&mut self, class: TfClass) -> Result<Arc<dyn Rig>, String> {
        (self.rigs)(&self.tf_dir, class)
    }
    fn weapon(&mut self, _: &str) -> Result<Arc<dyn Held>, String> {
        Err("this folder's source loads no weapons".to_owned())
    }
}

/// A source per folder that loads rigs through `rigs` and fails every weapon.
pub fn rigs_only(rigs: RigLoader) -> ModelLoader {
    Arc::new(move |tf_dir| {
        let source = RigsOnly {
            rigs: Arc::clone(&rigs),
            tf_dir: tf_dir.to_owned(),
        };
        Ok(Box::new(source) as Box<dyn ModelSource>)
    })
}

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
    fn skeleton(&self) -> Option<&Skeleton> {
        Some(self.rig.skeleton())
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

/// One modelled player to pose: its rig, input, and the merge of the weapon it holds.
pub struct Posing<'a> {
    pub rig: &'a dyn Rig,
    pub input: AnimInput,
    pub held: Option<&'a dyn Merge>,
}

/// Poses each player and appends one palette block per player at `stride`: its team colour
/// (math::RED or BLU) and model_to_world(feet, feet_yaw) composed with every bone. Then appends
/// one WEAPON_GREY block per held weapon in player order, its bones merged onto that player's
/// posed bones under the same world; returns each player's weapon block index.
pub fn pose_palettes(
    players: &[Posing<'_>],
    stride: usize,
    out: &mut Vec<u8>,
) -> Vec<Option<usize>> {
    let mut body: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; MAX_BONES];
    let mut merged: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; MAX_BONES];
    // Weapon blocks are written beside the bodies while each body's bones are still in scratch,
    // then appended once every body block is in, so they follow the bodies in player order.
    let mut weapons = Vec::new();
    let first_weapon = out.len() / stride.max(1) + players.len();
    let mut indices = Vec::with_capacity(players.len());
    for player in players {
        let input = &player.input;
        let bones = &mut body[..player.rig.bones().min(MAX_BONES)];
        player.rig.pose(input, bones);
        let colour = match input.team() {
            Team::Red => RED,
            Team::Blue | _ => BLU,
        };
        let world = skin::model_to_world(input.feet(), input.feet_yaw());
        let start = out.len();
        out.resize(start + stride, 0);
        skin::write_block(&mut out[start..], colour, &world, bones);

        let Some(merge) = player.held else {
            indices.push(None);
            continue;
        };
        let weapon = &mut merged[..merge.bones().min(MAX_BONES)];
        merge.apply(bones, weapon);
        indices.push(Some(first_weapon + weapons.len() / stride));
        let start = weapons.len();
        weapons.resize(start + stride, 0);
        skin::write_block(&mut weapons[start..], WEAPON_GREY, &world, weapon);
    }
    out.extend_from_slice(&weapons);
    indices
}
