//! A static prop: a rigid studio model with the layout its `.vhv` vertex light maps onto.

use super::mesh::{RigidMesh, read_mesh};
use super::skins::StudioMaterials;
use super::{ReadFile, StripGroupCount, lod0_group_vertices, read_base, vtx_strip_groups};
use crate::error::RigLoadError;
use crate::panic_mark::catching;

/// What lights a prop's vertices: every VTX strip group in vrad's order, and the LOD0 vertex
/// of each hardware vertex of the model 0, LOD 0 groups.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VhvLayout {
    pub(crate) groups: Vec<StripGroupCount>,
    pub(crate) lod0: Vec<Vec<u32>>,
}

impl VhvLayout {
    /// Bytes the layout holds as the budget counts them: 4 per LOD0 hardware vertex, 20 per
    /// strip group.
    pub(crate) fn bytes(&self) -> u64 {
        let vertices: usize = self.lod0.iter().map(Vec::len).sum();
        4 * vertices as u64 + 20 * self.groups.len() as u64
    }
}

/// A static prop's LOD 0 default-body mesh, its materials and the layout its light maps onto.
#[derive(Debug, Clone)]
pub(crate) struct StudioProp {
    pub(crate) path: String,
    pub(crate) mesh: RigidMesh,
    /// `used` is set from the mesh.
    pub(crate) materials: StudioMaterials,
    /// The MDL's checksum, as the `.vhv` stores it.
    pub(crate) checksum: u32,
    /// None when either VTX walk fails; the mesh still loads.
    pub(crate) layout: Option<VhvLayout>,
}

/// A rigid prop over any file source: the base model's three files, no includes, under
/// `catching`; a refused path is Malformed unread and a panic is Malformed { file: path }.
pub(crate) fn load_prop_with(
    path: &str,
    read: &mut ReadFile<'_>,
) -> Result<StudioProp, RigLoadError> {
    // The weapon loader's shape, keeping the MDL and VTX it drops: the light layout walks
    // them, and a layout that fails costs the prop its baked light, never its mesh.
    let mut load = || {
        let (file, vvd, vtx) = read_base(path, read)?;
        let mesh = read_mesh(&file, &vvd, &vtx)?;
        let groups = vtx_strip_groups(&vtx).ok();
        let lod0 = lod0_group_vertices(&file, &vtx, mesh.vertex_count()).ok();
        Ok(StudioProp {
            path: path.to_owned(),
            materials: file.materials.clone().with_used(&mesh),
            checksum: file.checksum as u32,
            layout: groups
                .zip(lod0)
                .map(|(groups, lod0)| VhvLayout { groups, lod0 }),
            mesh: mesh.into_rigid(),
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
        BoneSpec, GroupSpec, MdlSpec, MeshSpec, VertSpec, vtx_tree, vvd_bytes,
    };
    use crate::demo_view::studio::vtx_strip_groups;

    const STEM: &str = "models/props/crate";

    /// A six-vertex prop on slot 0 of two: LOD 0 has one strip group whose hardware vertices are
    /// `lod0`, its first six drawn as two triangles; LOD 1 one group of three.
    fn files(lod0: Vec<u16>) -> HashMap<String, Vec<u8>> {
        files_at(48, lod0)
    }

    /// `files` with the MDL written at `version`.
    fn files_at(version: i32, lod0: Vec<u16>) -> HashMap<String, Vec<u8>> {
        let mdl = MdlSpec {
            version,
            checksum: 11,
            bones: vec![BoneSpec::new("root", -1, [0.; 3])],
            textures: vec!["crate", "unused"],
            skin0: vec![0, 1],
            cd_dirs: vec!["models/props/"],
            parts: vec![vec![(
                0,
                vec![MeshSpec {
                    material: 0,
                    vertex_offset: 0,
                    vertex_count: 6,
                    material_type: 0,
                }],
            )]],
            ..MdlSpec::new()
        };
        let verts: Vec<VertSpec> = (0..6).map(|i| VertSpec::at(i as f32)).collect();
        let vtx = vtx_tree(
            11,
            &[vec![vec![
                vec![vec![GroupSpec::list(lod0, vec![0, 1, 2, 3, 4, 5])]],
                vec![vec![GroupSpec::list(vec![0, 1, 2], vec![0, 1, 2])]],
            ]]],
        );
        HashMap::from([
            (format!("{STEM}.mdl"), mdl.bytes()),
            (format!("{STEM}.vvd"), vvd_bytes(11, 6, &verts, &[])),
            (format!("{STEM}.dx90.vtx"), vtx),
        ])
    }

    fn load(files: &HashMap<String, Vec<u8>>) -> Result<StudioProp, RigLoadError> {
        load_prop_with(&format!("{STEM}.mdl"), &mut |name: &str| {
            Ok(files.get(name).cloned())
        })
    }

    #[test]
    fn a_prop_keeps_a_rigid_mesh_its_materials_and_its_light_layout() {
        let f = files(vec![5, 4, 3, 2, 1, 0]);
        let prop = load(&f).unwrap();
        assert_eq!(prop.path, format!("{STEM}.mdl"));
        assert_eq!(prop.checksum, 11);
        assert_eq!(prop.mesh.positions.len(), 6);
        assert_eq!(prop.mesh.indices, [5, 4, 3, 2, 1, 0]);
        assert_eq!(prop.mesh.uvs[5], [5., 0.]);
        assert_eq!(prop.mesh.normals[0], [0., 0., 1.]);
        assert_eq!(prop.mesh.groups.len(), 1);
        assert_eq!(prop.mesh.groups[0].material(), 0);
        assert_eq!(
            (prop.materials.used(0), prop.materials.used(1)),
            (true, false)
        );
        let layout = prop.layout.unwrap();
        assert_eq!(layout.lod0, [vec![5, 4, 3, 2, 1, 0]]);
        assert_eq!(layout.bytes(), 4 * 6 + 20 * 2);
        assert_eq!(
            layout.groups,
            vtx_strip_groups(&f[&format!("{STEM}.dx90.vtx")]).unwrap()
        );
        let counts: Vec<(u32, u32)> = layout.groups.iter().map(|g| (g.lod, g.verts)).collect();
        assert_eq!(counts, [(0, 6), (1, 3)]);
    }

    #[test]
    fn older_studio_versions_load_the_same_prop_as_v48() {
        let v48 = load(&files(vec![5, 4, 3, 2, 1, 0])).unwrap();
        for version in [44, 45, 47] {
            let old = load(&files_at(version, vec![5, 4, 3, 2, 1, 0]))
                .unwrap_or_else(|e| panic!("v{version}: {e:?}"));
            assert_eq!(old.mesh, v48.mesh, "v{version} mesh");
            assert_eq!(old.materials, v48.materials, "v{version} materials");
            assert_eq!(old.layout, v48.layout, "v{version} layout");
        }
    }

    #[test]
    fn a_v44_prop_gathers_its_lod0_vertices_through_vvd_fixups() {
        // The VVD holds eight vertices; the fixup table picks the last six as LOD 0.
        let mut f = files_at(44, vec![0, 1, 2, 3, 4, 5]);
        let verts: Vec<VertSpec> = (0..8).map(|i| VertSpec::at(i as f32)).collect();
        f.insert(
            format!("{STEM}.vvd"),
            vvd_bytes(11, 6, &verts, &[(0, 2, 6)]),
        );
        let prop = load(&f).unwrap();
        let xs: Vec<f32> = prop.mesh.positions.iter().map(|p| p[0]).collect();
        assert_eq!(xs, [2., 3., 4., 5., 6., 7.]);
    }

    #[test]
    fn an_unmappable_light_layout_still_loads_the_mesh() {
        // A seventh hardware vertex names mesh vertex 9, past the mesh, but no triangle uses it.
        let prop = load(&files(vec![0, 1, 2, 3, 4, 5, 9])).unwrap();
        assert_eq!(prop.mesh.indices, [0, 1, 2, 3, 4, 5]);
        assert!(prop.layout.is_none());
    }

    #[test]
    fn a_missing_file_a_bad_path_or_a_panic_is_an_error() {
        let mut f = files(vec![0, 1, 2, 3, 4, 5]);
        f.remove(&format!("{STEM}.vvd"));
        assert!(matches!(load(&f), Err(RigLoadError::Missing { .. })));
        let panicked = load_prop_with(&format!("{STEM}.mdl"), &mut |_: &str| -> Result<
            Option<Vec<u8>>,
            RigLoadError,
        > {
            panic!("hostile bytes")
        });
        assert!(
            matches!(
                &panicked,
                Err(RigLoadError::Malformed { file, .. }) if *file == format!("{STEM}.mdl")
            ),
            "{panicked:?}"
        );
        let mut asked = 0;
        let bad = load_prop_with("models/../x.mdl", &mut |_: &str| {
            asked += 1;
            Ok(None)
        });
        assert!(matches!(bad, Err(RigLoadError::Malformed { .. })) && asked == 0);
    }
}
