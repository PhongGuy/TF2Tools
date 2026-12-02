//! A weapon model: only its skeleton and mesh, which a bonemerge hangs on a body or arms rig.

use super::files::StudioPak;
use super::merge::skeleton_of;
use super::mesh::{RigMesh, read_mesh};
use super::skins::StudioMaterials;
use super::types::{RigBone, Skeleton};
use super::{ReadFile, read_base};
use crate::error::RigLoadError;
use crate::panic_mark::catching;

/// A weapon model's skeleton and LOD 0 default-body mesh, without animations.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct WeaponModel {
    path: String,
    skeleton: Skeleton,
    mesh: RigMesh,
    materials: StudioMaterials,
}

impl WeaponModel {
    /// Reads `path` (`.mdl`), its `.vvd` and `.dx90.vtx` from the pak; includes are never read.
    /// A refused path is Malformed unread; a panic is Malformed { file: path }.
    pub fn load(pak: &StudioPak, path: &str) -> Result<WeaponModel, RigLoadError> {
        load_weapon_with(path, &mut |name| pak.read(name))
    }

    /// The model's pak path, as given to the loader.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The model's own bones, parent-first.
    pub fn skeleton(&self) -> &Skeleton {
        &self.skeleton
    }

    /// LOD 0 of the default body group.
    pub fn mesh(&self) -> &RigMesh {
        &self.mesh
    }

    /// The model's material names, folders and skin families.
    pub fn materials(&self) -> &StudioMaterials {
        &self.materials
    }

    /// Heap bytes held: the mesh, its materials, and the bone table and its names.
    pub fn heap_bytes(&self) -> usize {
        let bones = &self.skeleton.bones;
        self.mesh.heap_bytes()
            + self.materials.heap_bytes()
            + bones.capacity() * size_of::<RigBone>()
            + bones.iter().map(|b| b.name.capacity()).sum::<usize>()
            + self.path.capacity()
    }

    /// Bytes the mesh takes once uploaded; see [`RigMesh::gpu_bytes`].
    pub fn gpu_bytes(&self) -> usize {
        self.mesh.gpu_bytes()
    }
}

/// The weapon loader over any file source: `read(name)` returns the entry or None.
pub(crate) fn load_weapon_with(
    path: &str,
    read: &mut ReadFile<'_>,
) -> Result<WeaponModel, RigLoadError> {
    // Only the base model's three files are read: a weapon's includes carry animations,
    // and a held weapon takes its pose from the body it is merged onto.
    let mut load = || {
        let (file, vvd, vtx) = read_base(path, read)?;
        file.require_animated()?;
        let mesh = read_mesh(&file, &vvd, &vtx)?;
        Ok(WeaponModel {
            path: path.to_owned(),
            skeleton: skeleton_of(&file),
            materials: file.materials.clone().with_used(&mesh),
            mesh,
        })
    };
    catching(&mut load).unwrap_or_else(|_| {
        Err(RigLoadError::Malformed {
            file: path.to_owned(),
            what: "the model reader panicked".to_owned(),
        })
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::demo_view::studio::fixture::{
        BoneSpec, GroupSpec, MdlSpec, MeshSpec, VertSpec, vtx_bytes, vvd_bytes,
    };
    use crate::demo_view::studio::{BoneMerge, BonePose, RigBone, Skeleton};

    const BAT: &str = "models/weapons/c_models/c_bat";
    const ID: [[f32; 4]; 3] = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];

    fn two_bones() -> Vec<BoneSpec> {
        vec![
            BoneSpec::new("weapon_bone", -1, [0.; 3]),
            BoneSpec::new("tip", 0, [0., 0., 30.]),
        ]
    }

    /// A weapon with `bones`, one triangle on material `c_bat`, listing an include the pak lacks.
    fn bat(bones: Vec<BoneSpec>) -> HashMap<String, Vec<u8>> {
        let mdl = MdlSpec {
            bones,
            includes: vec!["models/weapons/c_models/c_bat_animations.mdl"],
            textures: vec!["c_bat"],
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
        let verts: Vec<VertSpec> = (0..3).map(|i| VertSpec::at(i as f32)).collect();
        let vtx = vtx_bytes(
            7,
            &[Some(vec![vec![GroupSpec::list(
                vec![0, 1, 2],
                vec![0, 1, 2],
            )]])],
        );
        HashMap::from([
            (format!("{BAT}.mdl"), mdl.bytes()),
            (format!("{BAT}.vvd"), vvd_bytes(7, 3, &verts, &[])),
            (format!("{BAT}.dx90.vtx"), vtx),
        ])
    }

    fn load(
        files: &HashMap<String, Vec<u8>>,
        asked: &mut Vec<String>,
    ) -> Result<WeaponModel, RigLoadError> {
        load_weapon_with(&format!("{BAT}.mdl"), &mut |name: &str| {
            asked.push(name.to_owned());
            Ok(files.get(name).cloned())
        })
    }

    #[test]
    fn a_weapon_reads_its_skeleton_and_mesh_and_no_include() {
        let mut asked = Vec::new();
        let weapon = load(&bat(two_bones()), &mut asked).unwrap();
        assert_eq!(
            asked,
            [
                format!("{BAT}.mdl"),
                format!("{BAT}.vvd"),
                format!("{BAT}.dx90.vtx")
            ]
        );
        assert_eq!(weapon.path(), format!("{BAT}.mdl"));
        let names: Vec<_> = weapon
            .skeleton()
            .bones()
            .iter()
            .map(RigBone::name)
            .collect();
        assert_eq!(names, ["weapon_bone", "tip"]);
        assert_eq!(weapon.skeleton().bones()[1].parent(), Some(0));
        assert_eq!(
            (weapon.mesh().triangle_count(), weapon.materials().names()),
            (1, &["c_bat".to_owned()][..])
        );
        assert_eq!(weapon.mesh().uvs()[1], [1., 0.]);
        assert!(weapon.heap_bytes() >= 3 * 12, "{}", weapon.heap_bytes());
        // Per vertex: position 12, normal 12, uv 8, bone ids 3, weights 12; three u16 indices.
        assert_eq!(weapon.gpu_bytes(), 3 * (12 + 12 + 8 + 3 + 12) + 3 * 2);
        assert_eq!(weapon.gpu_bytes(), weapon.mesh().gpu_bytes());
    }

    #[test]
    fn a_parent_above_its_child_is_malformed() {
        let bones = vec![
            BoneSpec::new("a", 1, [0.; 3]),
            BoneSpec::new("b", -1, [0.; 3]),
        ];
        assert!(matches!(
            load(&bat(bones), &mut Vec::new()),
            Err(RigLoadError::Malformed { .. })
        ));
    }

    #[test]
    fn a_weapon_older_than_v48_is_refused() {
        let mut files = bat(two_bones());
        let mdl = files.get_mut(&format!("{BAT}.mdl")).unwrap();
        mdl[4..8].copy_from_slice(&44i32.to_le_bytes());
        let result = load(&files, &mut Vec::new());
        assert!(
            matches!(&result, Err(RigLoadError::Malformed { what, .. }) if what.contains("v48 only")),
            "{:?}",
            result.err()
        );
    }

    #[test]
    fn a_missing_strip_file_is_missing() {
        let mut files = bat(two_bones());
        files.remove(&format!("{BAT}.dx90.vtx"));
        assert!(matches!(load(&files, &mut Vec::new()),
            Err(RigLoadError::Missing { path }) if path == format!("{BAT}.dx90.vtx")));
    }

    #[test]
    fn a_panic_or_a_bad_path_is_malformed() {
        let panicked = load_weapon_with(&format!("{BAT}.mdl"), &mut |_: &str| -> Result<
            Option<Vec<u8>>,
            RigLoadError,
        > {
            panic!("hostile bytes")
        });
        assert!(matches!(panicked, Err(RigLoadError::Malformed { .. })));
        let mut asked = 0;
        let bad = load_weapon_with("models/../x.mdl", &mut |_: &str| {
            asked += 1;
            Ok(None)
        });
        assert!(matches!(bad, Err(RigLoadError::Malformed { .. })) && asked == 0);
    }

    #[test]
    fn a_weapon_merges_onto_a_body_by_bone_name() {
        let weapon = load(&bat(two_bones()), &mut Vec::new()).unwrap();
        let bone = |name: &str, parent| RigBone {
            name: name.into(),
            parent,
            bind: BonePose::IDENTITY,
            pose_to_bone: ID,
        };
        let body = Skeleton {
            bones: vec![bone("root", None), bone("Weapon_Bone", Some(0))],
        };
        let merge = BoneMerge::new(&body, &weapon);
        assert_eq!((merge.follows(0), merge.follows(1)), (Some(1), None));
    }
}
