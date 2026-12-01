//! A class's first-person arms: a studio rig like a class body, read from its viewmodel file.

use super::files::StudioPak;
use super::pose::view_table::ViewTable;
use super::{
    Animation, BoneMatrix, PoseParam, ReadFile, RigMesh, RigParts, Sequence, Skeleton,
    StudioMaterials, ViewInput, load_rig, pose, stem,
};
use crate::error::RigLoadError;
use crate::weapons::TfClass;

/// `models/weapons/c_models/c_<stem>_arms.mdl`; Demoman's stem is `demo`.
pub(crate) fn arms_path(class: TfClass) -> String {
    format!("models/weapons/c_models/c_{}_arms.mdl", stem(class))
}

/// One class's first-person arms: skeleton, mesh, and the sequences and animations of its include.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ArmsRig {
    class: TfClass,
    parts: RigParts,
    view: ViewTable,
}

impl ArmsRig {
    /// Reads the class's arms model, `.vvd`, `.dx90.vtx` and the includes it lists from the pak.
    /// Blocking; a parser panic is Malformed.
    pub fn load(pak: &StudioPak, class: TfClass) -> Result<ArmsRig, RigLoadError> {
        load_arms_with(class, &mut |name| pak.read(name))
    }

    /// The class these arms belong to.
    pub fn class(&self) -> TfClass {
        self.class
    }

    /// The arms model's bones.
    pub fn skeleton(&self) -> &Skeleton {
        &self.parts.skeleton
    }

    /// The LOD 0 mesh of the default body group.
    pub fn mesh(&self) -> &RigMesh {
        &self.parts.mesh
    }

    /// The arms model's material names, folders and skin families.
    pub fn materials(&self) -> &StudioMaterials {
        &self.parts.materials
    }

    /// The pose parameters merged across the include chain.
    pub fn pose_params(&self) -> &[PoseParam] {
        &self.parts.pose_params
    }

    /// The index of the pose parameter `name`, matched ASCII case-insensitively.
    pub fn pose_param(&self, name: &str) -> Option<usize> {
        self.parts
            .pose_params
            .iter()
            .position(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// The sequences merged across the include chain.
    pub fn sequences(&self) -> &[Sequence] {
        &self.parts.sequences
    }

    /// The decoded animations the sequences index.
    pub fn animations(&self) -> &[Animation] {
        &self.parts.animations
    }

    /// Bytes these arms hold on the heap: mesh, animation channels and sequence tables.
    pub fn heap_bytes(&self) -> usize {
        self.parts.heap_bytes() + self.view.heap_bytes()
    }

    /// Writes the viewmodel pose for `input`, one skinning matrix per bone as far as `out`
    /// reaches. False, leaving `out` untouched, when the slot is unknown or has no IDLE: draw
    /// nothing. Ignores `input.hidden()`.
    pub fn pose(&self, input: &ViewInput, out: &mut [BoneMatrix]) -> bool {
        self.parts
            .with_model(|model| pose::pose_view(model, &self.view, input, out))
    }

    /// Bytes the mesh takes once uploaded; see [`RigMesh::gpu_bytes`].
    pub fn gpu_bytes(&self) -> usize {
        self.parts.mesh.gpu_bytes()
    }
}

/// The arms loader over any file source: `read(name)` returns the entry or None.
pub(crate) fn load_arms_with(
    class: TfClass,
    read: &mut ReadFile<'_>,
) -> Result<ArmsRig, RigLoadError> {
    let parts = load_rig(&arms_path(class), read)?;
    let view = ViewTable::new(&parts.sequences);
    Ok(ArmsRig { class, parts, view })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::demo_view::studio::fixture::{
        AnimSpec, BoneSpec, GroupSpec, MdlSpec, MeshSpec, SeqSpec, VertSpec, vtx_bytes, vvd_bytes,
    };
    use crate::demo_view::studio::stem;

    const ARMS: &str = "models/weapons/c_models/c_demo_arms";
    const ANIMS: &str = "models/weapons/c_models/c_demo_animations.mdl";

    fn arms_files() -> HashMap<String, Vec<u8>> {
        let base = MdlSpec {
            bones: vec![BoneSpec::new("weapon_bone", -1, [0.; 3])],
            includes: vec![ANIMS],
            textures: vec!["c_demo_arms"],
            parts: vec![vec![(
                0,
                vec![MeshSpec {
                    material: 0,
                    vertex_offset: 0,
                    vertex_count: 3,
                    material_type: 0,
                }],
            )]],
            ..MdlSpec::new()
        };
        let anims = MdlSpec {
            bones: vec![BoneSpec::new("weapon_bone", -1, [0.; 3])],
            poses: vec![("move_x", -1., 1., 0.)],
            anims: vec![AnimSpec::plain("a_idle", 4, Vec::new())],
            seqs: vec![SeqSpec::new("idle", "ACT_PRIMARY_VM_IDLE", Some(0))],
            ..MdlSpec::new()
        };
        let verts: Vec<VertSpec> = (0..3).map(|i| VertSpec::at(i as f32)).collect();
        let vtx = vtx_bytes(
            7,
            &[Some(vec![vec![GroupSpec::list(
                vec![0, 1, 2],
                vec![0, 1, 2],
            )]])],
        );
        HashMap::from([
            (format!("{ARMS}.mdl"), base.bytes()),
            (format!("{ARMS}.vvd"), vvd_bytes(7, 3, &verts, &[])),
            (format!("{ARMS}.dx90.vtx"), vtx),
            (ANIMS.to_owned(), anims.bytes()),
        ])
    }

    #[test]
    fn arms_read_their_animations_include() {
        let files = arms_files();
        let mut asked = Vec::new();
        let arms = load_arms_with(TfClass::Demoman, &mut |name: &str| {
            asked.push(name.to_owned());
            Ok(files.get(name).cloned())
        })
        .unwrap();
        assert_eq!(
            asked,
            [
                format!("{ARMS}.mdl"),
                format!("{ARMS}.vvd"),
                format!("{ARMS}.dx90.vtx"),
                ANIMS.to_owned()
            ]
        );
        assert_eq!(
            (arms.class(), arms.skeleton().bones().len()),
            (TfClass::Demoman, 1)
        );
        assert_eq!(arms.sequences()[0].activity(), "ACT_PRIMARY_VM_IDLE");
        assert_eq!(
            (arms.animations().len(), arms.mesh().triangle_count()),
            (1, 1)
        );
        assert!(arms.heap_bytes() >= 3 * 12, "{}", arms.heap_bytes());
        assert_eq!(arms.gpu_bytes(), arms.mesh().gpu_bytes());
        assert_eq!(
            (arms.pose_param("MOVE_X"), arms.pose_param("body_yaw")),
            (Some(0), None)
        );
    }

    #[test]
    fn arms_paths_use_the_class_stems() {
        assert_eq!(
            arms_path(TfClass::Demoman),
            "models/weapons/c_models/c_demo_arms.mdl"
        );
        for class in TfClass::ALL {
            assert_eq!(
                arms_path(class),
                format!("models/weapons/c_models/c_{}_arms.mdl", stem(class))
            );
        }
    }

    #[test]
    fn missing_or_hostile_arms_fail() {
        let missing = load_arms_with(TfClass::Scout, &mut |_: &str| Ok(None));
        assert!(
            matches!(missing, Err(RigLoadError::Missing { path }) if path == "models/weapons/c_models/c_scout_arms.mdl")
        );
        let panicked = load_arms_with(TfClass::Scout, &mut |_: &str| -> Result<
            Option<Vec<u8>>,
            RigLoadError,
        > { panic!("hostile bytes") });
        assert!(matches!(panicked, Err(RigLoadError::Malformed { .. })));
    }
}
