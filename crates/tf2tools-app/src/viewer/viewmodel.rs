//! The first-person viewmodel: the seam to a class's arms as the render worker uses them, the
//! core arms behind it, and the arms' palette block in eye space (x forward, y left, z up).

use std::sync::Arc;

use tf2tools_core::{ArmsRig, BoneMatrix, Skeleton, Team, ViewInput};

use super::math::{BLU, RED};
use super::renderer::upload_mesh;
use super::rig;
use super::skin::{self, MAX_BONES, SkinMesh};

/// The light in eye space, a unit vector; tuned against the game in QA.
pub const VIEWMODEL_LIGHT: [f32; 3] = [-0.3042, 0.4056, 0.8619];

/// A class's first-person arms as the render worker uses them.
pub trait ViewRig: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Bones `pose` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    /// False when the slot has no idle clip: draw no viewmodel, never the bind pose.
    fn pose(&self, input: &ViewInput, out: &mut [BoneMatrix]) -> bool;
    /// The skeleton a held weapon bonemerges onto; fakes have none.
    fn skeleton(&self) -> Option<&Skeleton>;
    fn heap_bytes(&self) -> usize;
}

/// `ArmsRig` with its mesh as a `SkinMesh` (eyeballs out); `pose` is `ArmsRig::pose`.
pub(crate) struct CoreArms {
    arms: ArmsRig,
    mesh: SkinMesh,
    bones: usize,
}

impl CoreArms {
    /// Packs the arms' mesh for the GPU; more than MAX_BONES bones is an error.
    pub(crate) fn new(arms: ArmsRig) -> Result<CoreArms, String> {
        let bones = arms.skeleton().bones().len();
        let mesh = rig::pack(arms.mesh(), bones)?;
        Ok(CoreArms { arms, mesh, bones })
    }
}

impl ViewRig for CoreArms {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        self.bones
    }
    fn pose(&self, input: &ViewInput, out: &mut [BoneMatrix]) -> bool {
        self.arms.pose(input, out)
    }
    fn skeleton(&self) -> Option<&Skeleton> {
        Some(self.arms.skeleton())
    }
    fn heap_bytes(&self) -> usize {
        self.arms.heap_bytes() + self.mesh.heap_bytes()
    }
}

/// Poses `arms` into `bones` (at least MAX_BONES long) and appends one `stride` block: the team
/// colour and the bones in eye space (identity world). False, appending nothing, when `pose` is.
pub fn push_arms(
    arms: &dyn ViewRig,
    input: &ViewInput,
    bones: &mut [BoneMatrix],
    stride: usize,
    out: &mut Vec<u8>,
) -> bool {
    let bones = &mut bones[..arms.bones().min(MAX_BONES)];
    if !arms.pose(input, bones) {
        return false;
    }
    let colour = match input.team() {
        Team::Red => RED,
        Team::Blue | _ => BLU,
    };
    let start = out.len();
    out.resize(start + stride, 0);
    skin::write_block(
        &mut out[start..],
        colour,
        &skin::model_to_world([0.; 3], 0.),
        bones,
    );
    true
}

// A class's loaded arms with their skinned mesh uploaded once.
#[expect(dead_code, reason = "the viewmodel pass draws them")]
pub(crate) struct GpuArms {
    pub(crate) arms: Arc<dyn ViewRig>,
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
}

impl GpuArms {
    pub(crate) fn upload(device: &wgpu::Device, arms: Arc<dyn ViewRig>) -> Self {
        let (vertices, indices) = upload_mesh(device, arms.mesh());
        Self {
            arms,
            vertices,
            indices,
        }
    }
}
