//! Skinned meshes and the per-player palette blocks the GPU reads, with no GPU.

use std::collections::HashSet;

use tf2tools_app::viewer::skin::{
    self, MAX_BONES, PALETTE_BLOCK, SKIN_VERTEX_BYTES, SkinGroup, SkinMesh, SkinMeshError,
    SkinParts,
};
use tf2tools_app::viewer::skin_draw::{SKIN_ENTRIES, skin_entry};
use tf2tools_core::{BoneMatrix, Team, TfClass};

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_ne_bytes(*b))
        .collect()
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
}

const QUAD: [[f32; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]];
const QUAD_UV: [[f32; 2]; 4] = [[0., 0.], [1., 0.], [0., 1.], [1., 1.]];

fn quad(groups: &[SkinGroup]) -> Result<SkinMesh, SkinMeshError> {
    SkinMesh::new(
        &SkinParts {
            positions: &QUAD,
            normals: &[[0., 0., 1.]; 4],
            bone_indices: &[[0, 0, 0], [1, 0, 0], [0, 0, 0], [1, 0, 0]],
            bone_weights: &[[1., 0., 0.]; 4],
            indices: &[0, 1, 2, 1, 3, 2],
            groups,
            uvs: &QUAD_UV,
        },
        2,
    )
}

fn group(first: usize, count: usize, eyeball: bool) -> SkinGroup {
    SkinGroup {
        first,
        count,
        eyeball,
        material: 0,
    }
}

fn material_group(first: usize, count: usize, material: usize) -> SkinGroup {
    SkinGroup {
        first,
        count,
        eyeball: false,
        material,
    }
}

#[test]
fn a_palette_block_holds_a_colour_and_128_bones_at_aligned_offsets() {
    assert_eq!((MAX_BONES, PALETTE_BLOCK), (128, 6160));
    assert_eq!(skin::palette_stride(256), 6400);
    for alignment in [1u32, 64, 256, 512] {
        let stride = skin::palette_stride(alignment);
        assert!(stride >= PALETTE_BLOCK as u64 && stride.is_multiple_of(u64::from(alignment)));
        for index in 0..40 {
            assert_eq!(skin::palette_offset(index, alignment) % alignment, 0);
        }
    }
    assert_eq!(skin::palette_offset(3, 256), 3 * 6400);
}

#[test]
fn model_to_world_turns_by_the_yaw_and_stands_on_the_feet() {
    let m = skin::model_to_world([10., 20., 30.], 90.);
    assert!(
        near(skin::apply(&m, [1., 0., 0.]), [10., 21., 30.]),
        "+x turns to +y"
    );
    assert!(
        near(skin::apply(&m, [0., 0., 5.]), [10., 20., 35.]),
        "+z stays up"
    );
}

#[test]
fn compose_applies_the_right_matrix_first() {
    let shift: BoneMatrix = [[1., 0., 0., 5.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
    let turn = skin::model_to_world([0., 0., 0.], 90.);
    let m = skin::compose(&turn, &shift);
    assert!(near(skin::apply(&m, [0., 0., 0.]), [0., 5., 0.]), "{m:?}");
}

#[test]
fn a_block_is_the_colour_then_the_world_times_each_bone() {
    let mut block = vec![7u8; PALETTE_BLOCK];
    let bone: BoneMatrix = [[1., 0., 0., 5.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
    let world = skin::model_to_world([100., 0., 0.], 0.);
    skin::write_block(&mut block, [0.5, 0.25, 1.], &world, &[bone]);
    let f = floats(&block);
    assert_eq!(f[..4], [0.5, 0.25, 1., 1.]);
    assert_eq!(f[4..16], [1., 0., 0., 105., 0., 1., 0., 0., 0., 0., 1., 0.]);
    assert!(f[16..].iter().all(|v| *v == 0.), "unused bones are zero");
}

#[test]
fn a_skin_mesh_packs_forty_eight_byte_vertices_and_leaves_out_eyeballs() {
    let mesh = quad(&[group(0, 3, false), group(3, 3, true)]).unwrap();
    assert_eq!(SKIN_VERTEX_BYTES, 48);
    assert_eq!(mesh.vertex_bytes().len(), 4 * 48);
    let second = &mesh.vertex_bytes()[48..96];
    assert_eq!(floats(&second[..24]), [1., 0., 0., 0., 0., 1.]);
    assert_eq!(second[24..28], [1, 0, 0, 0]);
    assert_eq!(floats(&second[28..40]), [1., 0., 0.]);
    assert_eq!(floats(&second[40..]), [1., 0.]);
    assert_eq!(mesh.indices(), [0, 1, 2, 1, 3, 2]);
    assert_eq!(mesh.ranges(), std::slice::from_ref(&(0..3)));
    assert_eq!(mesh.range_materials(), [0]);
    assert_eq!(mesh.gpu_bytes(), 192 + 12);
}

#[test]
fn adjacent_groups_merge_only_when_they_share_a_material() {
    let same = quad(&[group(0, 3, false), group(3, 3, false)]).unwrap();
    assert_eq!(same.ranges(), std::slice::from_ref(&(0..6)));
    assert_eq!(same.range_materials(), [0]);
    let apart = quad(&[material_group(0, 3, 2), material_group(3, 3, 5)]).unwrap();
    assert_eq!(apart.ranges(), [0..3, 3..6]);
    assert_eq!(apart.range_materials(), [2, 5]);
}

#[test]
fn a_vertex_without_weight_follows_its_first_bone() {
    let mesh = SkinMesh::new(
        &SkinParts {
            positions: &QUAD[..3],
            normals: &[[0., 0., 1.]; 3],
            bone_indices: &[[1, 0, 0]; 3],
            bone_weights: &[[0., 0., 0.]; 3],
            indices: &[0, 1, 2],
            groups: &[group(0, 3, false)],
            uvs: &QUAD_UV[..3],
        },
        2,
    )
    .unwrap();
    assert_eq!(floats(&mesh.vertex_bytes()[28..40]), [1., 0., 0.]);
}

#[test]
fn broken_meshes_are_refused() {
    let base = SkinParts {
        positions: &QUAD,
        normals: &[[0., 0., 1.]; 4],
        bone_indices: &[[0, 0, 0]; 4],
        bone_weights: &[[1., 0., 0.]; 4],
        indices: &[0, 1, 2],
        groups: &[group(0, 3, false)],
        uvs: &QUAD_UV,
    };
    let short_uvs = SkinParts {
        uvs: &QUAD_UV[..3],
        ..base
    };
    assert_eq!(
        SkinMesh::new(&short_uvs, 1),
        Err(SkinMeshError::LengthMismatch)
    );
    let short_normals = SkinParts {
        normals: &[[0., 0., 1.]; 3],
        ..base
    };
    assert_eq!(
        SkinMesh::new(&short_normals, 1),
        Err(SkinMeshError::LengthMismatch)
    );
    assert_eq!(
        SkinMesh::new(&base, 129),
        Err(SkinMeshError::TooManyBones(129))
    );
    let past_end = SkinParts {
        indices: &[0, 1, 4],
        ..base
    };
    assert_eq!(
        SkinMesh::new(&past_end, 1),
        Err(SkinMeshError::IndexOutOfRange(4))
    );
    let bad_bone = SkinParts {
        bone_indices: &[[0, 0, 0], [0, 2, 0], [0, 0, 0], [0, 0, 0]],
        ..base
    };
    assert_eq!(
        SkinMesh::new(&bad_bone, 2),
        Err(SkinMeshError::BoneOutOfRange(2))
    );
    let long_group = SkinParts {
        groups: &[group(0, 6, false)],
        ..base
    };
    assert_eq!(
        SkinMesh::new(&long_group, 1),
        Err(SkinMeshError::BadGroup(0))
    );
    let ragged = SkinParts {
        indices: &[0, 1, 2, 3],
        groups: &[group(0, 4, false)],
        ..base
    };
    assert_eq!(SkinMesh::new(&ragged, 1), Err(SkinMeshError::BadGroup(0)));
}

#[test]
fn every_class_and_team_has_its_own_skin_entry() {
    let mut seen = HashSet::new();
    for class in TfClass::ALL {
        for team in [Team::Red, Team::Blue] {
            let entry = skin_entry(class, team).expect("a class in ALL");
            assert!(entry < SKIN_ENTRIES);
            assert!(seen.insert(entry), "{class:?} {team:?} shares an entry");
        }
    }
    assert_eq!(skin_entry(TfClass::Scout, Team::Red), Some(0));
    assert_eq!(skin_entry(TfClass::Scout, Team::Blue), Some(1));
}
