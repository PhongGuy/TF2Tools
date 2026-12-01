//! A count-only walk of a VTX: every strip group in the order vrad bakes `.vhv` records.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the map props loader, Plan 2")
)]

use super::bytes::Bytes;
use super::mdl::MdlFile;
use super::{MAX_TABLE, MAX_VERTICES};
use crate::error::RigLoadError;

// VTX layout, mirroring the sizes `mesh.rs` reads.
const VTX_VERSION: i32 = 7;
const VTX_HEADER_BYTES: usize = 36;
const VTX_PART_BYTES: usize = 8;
const VTX_MODEL_BYTES: usize = 8;
const VTX_LOD_BYTES: usize = 12;
const VTX_MESH_BYTES: usize = 9;
const VTX_GROUP_BYTES: usize = 25;
const VTX_VERTEX_BYTES: usize = 9;
/// Most hardware vertices one model's LOD 0 groups may hold in all.
const MAX_HARDWARE_VERTICES: usize = 8 * MAX_VERTICES;

/// One strip group's place in the VTX tree and its vertex count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StripGroupCount {
    pub(crate) part: u32,
    pub(crate) model: u32,
    pub(crate) lod: u32,
    pub(crate) mesh: u32,
    pub(crate) verts: u32,
}

/// Every strip group of a version-7 VTX in body part, model, LOD, mesh, strip group order,
/// with its vertex count. At most MAX_TABLE groups in all; past that, TooLarge.
pub(crate) fn vtx_strip_groups(vtx: &[u8]) -> Result<Vec<StripGroupCount>, RigLoadError> {
    let b = Bytes::new("vtx", vtx);
    if b.len() < VTX_HEADER_BYTES {
        return Err(b.malformed("not a strip file header"));
    }
    let version = b.i32(0)?;
    if version != VTX_VERSION {
        return Err(b.malformed(format!("version {version} is not {VTX_VERSION}")));
    }

    // Each level is a bounded table of headers whose (count, offset) pair leads to the next.
    // Tables may alias, so nesting alone could multiply the work. A mesh's group table is
    // capped at what is left of MAX_TABLE before it is read, and the model, LOD and mesh
    // headers walked share a second MAX_TABLE budget, so empty meshes cannot loop for ever.
    let mut out = Vec::new();
    let mut headers = 0usize;
    let mut step = || {
        headers += 1;
        if headers > MAX_TABLE {
            Err(b.too_large())
        } else {
            Ok(())
        }
    };
    let parts = b.table(0, b.i32(32)?, b.i32(28)?, VTX_PART_BYTES, MAX_TABLE)?;
    for p in 0..parts.count {
        let at = parts.at(p);
        let models = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_MODEL_BYTES, MAX_TABLE)?;
        for m in 0..models.count {
            step()?;
            let at = models.at(m);
            let lods = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_LOD_BYTES, MAX_TABLE)?;
            for l in 0..lods.count {
                step()?;
                let at = lods.at(l);
                let meshes = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_MESH_BYTES, MAX_TABLE)?;
                for k in 0..meshes.count {
                    step()?;
                    let at = meshes.at(k);
                    let left = MAX_TABLE - out.len();
                    let groups = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_GROUP_BYTES, left)?;
                    for g in 0..groups.count {
                        let verts = b.i32(groups.at(g))?;
                        let verts = u32::try_from(verts).map_err(|_| {
                            b.malformed(format!("a strip group has {verts} vertices"))
                        })?;
                        out.push(StripGroupCount {
                            part: p as u32,
                            model: m as u32,
                            lod: l as u32,
                            mesh: k as u32,
                            verts,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// For each strip group of model 0, LOD 0 of every body part, in vrad's order, the LOD0
/// vertex (`model_vertex + vertex_offset + origMeshVertID`) each of its hardware vertices
/// names. A VTX mesh count unlike the MDL's, an origMeshVertID past its mesh or a vertex at or
/// past `vertex_count` is Malformed; more than MAX_TABLE groups or MAX_VERTICES * 8 hardware
/// vertices in all is TooLarge. The caller has already read the model from these VTX bytes,
/// which checks their checksum against the MDL's.
pub(crate) fn lod0_group_vertices(
    mdl: &MdlFile,
    vtx: &[u8],
    vertex_count: usize,
) -> Result<Vec<Vec<u32>>, RigLoadError> {
    let b = Bytes::new("vtx", vtx);
    if b.len() < VTX_HEADER_BYTES {
        return Err(b.malformed("not a strip file header"));
    }
    let version = b.i32(0)?;
    if version != VTX_VERSION {
        return Err(b.malformed(format!("version {version} is not {VTX_VERSION}")));
    }

    // Only the parts the MDL has a default model for are walked, down VTX model 0 and LOD 0;
    // a VTX part with neither has nothing vrad lit. Group and vertex tables are capped by
    // what is left of their running totals before they are read, so aliasing cannot multiply.
    let parts = b.table(0, b.i32(32)?, b.i32(28)?, VTX_PART_BYTES, MAX_TABLE)?;
    let mut out: Vec<Vec<u32>> = Vec::new();
    let mut hardware = 0usize;
    for (p, part) in mdl.parts.iter().enumerate() {
        let Some(part) = part else { continue };
        if p >= parts.count {
            return Err(b.malformed(format!("body part {p} is missing")));
        }
        let at = parts.at(p);
        let models = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_MODEL_BYTES, MAX_TABLE)?;
        if models.count == 0 {
            continue;
        }
        let at = models.at(0);
        let lods = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_LOD_BYTES, MAX_TABLE)?;
        if lods.count == 0 {
            continue;
        }
        let at = lods.at(0);
        let meshes = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_MESH_BYTES, MAX_TABLE)?;
        if meshes.count != part.meshes.len() {
            return Err(b.malformed(format!(
                "body part {p} has {} meshes where the model has {}",
                meshes.count,
                part.meshes.len()
            )));
        }
        for (k, desc) in part.meshes.iter().enumerate() {
            let at = meshes.at(k);
            let left = MAX_TABLE - out.len();
            let groups = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_GROUP_BYTES, left)?;
            let first = part.model_vertex.saturating_add(desc.vertex_offset);
            for g in 0..groups.count {
                let at = groups.at(g);
                let left = MAX_HARDWARE_VERTICES - hardware;
                let verts = b.table(at, b.i32(at + 4)?, b.i32(at)?, VTX_VERTEX_BYTES, left)?;
                hardware += verts.count;
                let list = (0..verts.count)
                    .map(|i| {
                        let orig = usize::from(b.u16(verts.at(i) + 4)?);
                        if orig >= desc.vertex_count {
                            return Err(b.malformed(format!(
                                "body part {p} mesh {k} names vertex {orig} of {}",
                                desc.vertex_count
                            )));
                        }
                        first
                            .checked_add(orig)
                            .filter(|&v| v < vertex_count)
                            .and_then(|v| u32::try_from(v).ok())
                            .ok_or_else(|| {
                                b.malformed(format!("body part {p} mesh {k} runs past LOD 0"))
                            })
                    })
                    .collect::<Result<_, _>>()?;
                out.push(list);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::fixture::{
        Blob, BoneSpec, GroupSpec, MdlSpec, MeshSpec, vtx_tree,
    };
    use crate::demo_view::studio::mdl::MdlFile;

    /// A version-7 VTX holding only counts: parts -> models -> LODs -> meshes -> strip group
    /// vertex counts. Group vertex and index tables are left empty (offset 0).
    pub(crate) fn vtx_counts(parts: &[Vec<Vec<Vec<Vec<u32>>>>]) -> Vec<u8> {
        let mut b = Blob::new();
        b.zeros(36);
        b.set_i32(0, 7);
        b.set_i32(20, 1);
        let part0 = b.zeros(8 * parts.len());
        b.set_i32(28, parts.len() as i32);
        b.set_i32(32, part0 as i32);
        for (p, models) in parts.iter().enumerate() {
            let ph = part0 + 8 * p;
            let model0 = b.zeros(8 * models.len());
            b.set_i32(ph, models.len() as i32);
            b.set_rel(ph + 4, ph, model0);
            for (m, lods) in models.iter().enumerate() {
                let mh = model0 + 8 * m;
                let lod0 = b.zeros(12 * lods.len());
                b.set_i32(mh, lods.len() as i32);
                b.set_rel(mh + 4, mh, lod0);
                for (l, meshes) in lods.iter().enumerate() {
                    let lh = lod0 + 12 * l;
                    let mesh0 = b.zeros(9 * meshes.len());
                    b.set_i32(lh, meshes.len() as i32);
                    b.set_rel(lh + 4, lh, mesh0);
                    for (k, groups) in meshes.iter().enumerate() {
                        let kh = mesh0 + 9 * k;
                        let g0 = b.zeros(25 * groups.len());
                        b.set_i32(kh, groups.len() as i32);
                        b.set_rel(kh + 4, kh, g0);
                        for (g, verts) in groups.iter().enumerate() {
                            b.set_i32(g0 + 25 * g, *verts as i32);
                        }
                    }
                }
            }
        }
        b.0
    }

    fn g(part: u32, model: u32, lod: u32, mesh: u32, verts: u32) -> StripGroupCount {
        StripGroupCount {
            part,
            model,
            lod,
            mesh,
            verts,
        }
    }

    #[test]
    fn groups_come_in_part_model_lod_mesh_group_order() {
        // Part 0: model 0 with LOD 0 (mesh 0: groups of 3 and 4; mesh 1: 5) and LOD 1 (mesh 0: 2);
        // model 1 with one LOD (mesh 0: 6). Part 1: one model, one LOD, one mesh of 1.
        let vtx = vtx_counts(&[
            vec![
                vec![vec![vec![3, 4], vec![5]], vec![vec![2]]],
                vec![vec![vec![6]]],
            ],
            vec![vec![vec![vec![1]]]],
        ]);
        assert_eq!(
            vtx_strip_groups(&vtx).unwrap(),
            [
                g(0, 0, 0, 0, 3),
                g(0, 0, 0, 0, 4),
                g(0, 0, 0, 1, 5),
                g(0, 0, 1, 0, 2),
                g(0, 1, 0, 0, 6),
                g(1, 0, 0, 0, 1)
            ]
        );
    }

    #[test]
    fn a_bad_vtx_is_an_error() {
        let mut wrong_version = vtx_counts(&[vec![vec![vec![vec![3]]]]]);
        wrong_version[0] = 6;
        assert!(vtx_strip_groups(&wrong_version).is_err());
        let cut = vtx_counts(&[vec![vec![vec![vec![3]]]]]);
        assert!(vtx_strip_groups(&cut[..cut.len() - 30]).is_err());
    }

    #[test]
    fn too_many_groups_is_too_large() {
        // Three LODs of one 4096-group mesh each: 12,288 groups, past MAX_TABLE (8,192) in all.
        let lods: Vec<Vec<Vec<u32>>> = (0..3).map(|_| vec![vec![1; MAX_TABLE / 2]]).collect();
        let vtx = vtx_counts(&[vec![lods]]);
        assert!(matches!(
            vtx_strip_groups(&vtx),
            Err(RigLoadError::TooLarge { .. })
        ));
    }

    #[test]
    fn too_many_empty_meshes_is_too_large() {
        // Two LODs of 4,097 group-less meshes: no groups, but past MAX_TABLE headers walked.
        let lods: Vec<Vec<Vec<u32>>> = (0..2).map(|_| vec![vec![]; MAX_TABLE / 2 + 1]).collect();
        let vtx = vtx_counts(&[vec![lods]]);
        assert!(matches!(
            vtx_strip_groups(&vtx),
            Err(RigLoadError::TooLarge { .. })
        ));
    }

    fn mesh(vertex_offset: i32, vertex_count: i32) -> MeshSpec {
        MeshSpec {
            material: 0,
            vertex_offset,
            vertex_count,
            material_type: 0,
        }
    }

    fn group(verts: Vec<u16>) -> GroupSpec {
        GroupSpec::list(verts, Vec::new())
    }

    /// Part 0: model 0 at vertex 0 with meshes of 3 (offset 0) and 3 (offset 3), model 1 at
    /// vertex 6 with one mesh of 3. Part 1: model 0 at vertex 9 with one mesh of 3. 12 vertices.
    fn tree_mdl() -> MdlFile {
        let spec = MdlSpec {
            bones: vec![BoneSpec::new("root", -1, [0.; 3])],
            textures: vec!["a"],
            skin0: vec![0],
            parts: vec![
                vec![
                    (0, vec![mesh(0, 3), mesh(3, 3)]),
                    (6 * 48, vec![mesh(0, 3)]),
                ],
                vec![(9 * 48, vec![mesh(0, 3)])],
            ],
            ..MdlSpec::new()
        };
        MdlFile::parse("models/props/tree.mdl", spec.bytes()).unwrap()
    }

    /// `tree_mdl`'s VTX: part 0 model 0 has LOD 0 (mesh 0: one group; mesh 1: two groups that
    /// both name mesh vertex 1) and LOD 1; part 0 model 1 one LOD; part 1 one group, `part1`.
    fn tree_vtx(part1: Vec<u16>) -> Vec<u8> {
        vtx_tree(
            7,
            &[
                vec![
                    vec![
                        vec![
                            vec![group(vec![2, 0, 1])],
                            vec![group(vec![0, 1]), group(vec![1, 2])],
                        ],
                        vec![vec![group(vec![0, 1, 2])], vec![group(vec![0, 1, 2])]],
                    ],
                    vec![vec![vec![group(vec![0, 1, 2])]]],
                ],
                vec![vec![vec![vec![group(part1)]]]],
            ],
        )
    }

    #[test]
    fn lod0_groups_name_the_model_vertex_each_hardware_vertex_comes_from() {
        let got = lod0_group_vertices(&tree_mdl(), &tree_vtx(vec![1, 0, 2]), 12).unwrap();
        assert_eq!(
            got,
            [vec![2, 0, 1], vec![3, 4], vec![4, 5], vec![10, 9, 11]]
        );
        let counts: Vec<(u32, u32, u32)> = vtx_strip_groups(&tree_vtx(vec![1, 0, 2]))
            .unwrap()
            .iter()
            .map(|g| (g.model, g.lod, g.verts))
            .collect();
        assert_eq!(
            counts,
            [
                (0, 0, 3),
                (0, 0, 2),
                (0, 0, 2),
                (0, 1, 3),
                (0, 1, 3),
                (1, 0, 3),
                (0, 0, 3)
            ]
        );
    }

    #[test]
    fn a_hardware_vertex_past_its_mesh_or_lod0_is_malformed() {
        assert!(
            lod0_group_vertices(&tree_mdl(), &tree_vtx(vec![1, 0, 3]), 12)
                .is_err_and(|e| matches!(e, RigLoadError::Malformed { .. })),
            "past its mesh"
        );
        assert!(
            lod0_group_vertices(&tree_mdl(), &tree_vtx(vec![1, 0, 2]), 11)
                .is_err_and(|e| matches!(e, RigLoadError::Malformed { .. })),
            "past LOD 0"
        );
        let one_mesh = vtx_tree(
            7,
            &[
                vec![vec![vec![vec![group(vec![0])]]]],
                vec![vec![vec![vec![group(vec![0])]]]],
            ],
        );
        assert!(
            lod0_group_vertices(&tree_mdl(), &one_mesh, 12)
                .is_err_and(|e| matches!(e, RigLoadError::Malformed { .. })),
            "mesh count unlike the model's"
        );
    }
}
