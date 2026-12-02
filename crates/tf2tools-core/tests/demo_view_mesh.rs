//! The demo viewer's map mesh: which faces are drawn, where brush entities go, the caps and the
//! panic guard, all on the synthetic map.

use crate::common::demo_view::{BspOptions, Split, bsp};
use tf2tools_core::{
    MAX_MAP_BYTES, MAX_MAP_TRIANGLES, MapMesh, MapMeshError, MaterialRange, MoverPose, SkyCamera,
    load_map_file, load_map_file_capped, load_map_mesh, panic_mark,
};

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
}

fn mesh(opts: BspOptions) -> MapMesh {
    load_map_mesh(&bsp(&opts)).unwrap()
}

#[test]
fn only_drawn_faces_become_triangles() {
    let mesh = mesh(BspOptions::default());
    // The world floor and the brush's floor; the TOOLS/ face (z 8) and NODRAW face (z 16) go.
    assert_eq!(mesh.triangle_count(), 4);
    assert_eq!(mesh.positions().len(), 12);
    assert_eq!(mesh.normals().len(), 12);
    assert!(
        mesh.positions().iter().all(|p| p[2].abs() < 1e-3),
        "a dropped face leaked: {:?}",
        mesh.positions()
    );
}

#[test]
fn each_vertex_carries_its_faces_plane_normal() {
    let mesh = mesh(BspOptions::default());
    assert!(
        mesh.normals().iter().all(|n| near(*n, [0., 0., 1.])),
        "{:?}",
        mesh.normals()
    );
}

#[test]
fn a_brush_entity_is_turned_by_its_yaw_then_moved_by_its_origin() {
    // *1's floor spans 0..64 locally; yaw 90 turns it onto x -64..0, origin 100 0 0 moves it.
    let mesh = mesh(BspOptions::default());
    for corner in [
        [36., 0., 0.],
        [100., 0., 0.],
        [100., 64., 0.],
        [36., 64., 0.],
    ] {
        assert!(
            mesh.positions().iter().any(|p| near(*p, corner)),
            "no vertex at {corner:?}: {:?}",
            mesh.positions()
        );
    }
    let (min, max) = mesh.bounds();
    assert!(near(min, [0., 0., 0.]), "{min:?}");
    assert!(near(max, [100., 64., 0.]), "{max:?}");
}

#[test]
fn an_unturned_brush_entity_is_only_moved() {
    let mesh = mesh(BspOptions {
        brush: ("0 200 0", "0 0 0"),
        ..BspOptions::default()
    });
    assert!(mesh.positions().iter().any(|p| near(*p, [64., 264., 0.])));
    assert!(
        near(mesh.bounds().1, [64., 264., 0.]),
        "{:?}",
        mesh.bounds()
    );
}

#[test]
fn start_is_the_first_teamspawn_in_lump_order() {
    let (origin, yaw) = mesh(BspOptions::default()).start().expect("a spawn");
    assert!(near(origin, [10., 20., 30.]), "{origin:?}");
    assert!((yaw - 45.).abs() < 1e-3, "{yaw}");
}

#[test]
fn start_is_none_without_a_teamspawn() {
    let mesh = mesh(BspOptions {
        spawns: vec![],
        ..BspOptions::default()
    });
    assert_eq!(mesh.start(), None);
}

#[test]
fn bounds_are_finite() {
    let (min, max) = mesh(BspOptions::default()).bounds();
    assert!(min.iter().chain(max.iter()).all(|v| v.is_finite()));
}

#[test]
fn a_map_with_nothing_drawn_is_empty() {
    let only_tools = bsp(&BspOptions {
        only_tools: true,
        ..BspOptions::default()
    });
    assert!(matches!(
        load_map_mesh(&only_tools),
        Err(MapMeshError::Empty)
    ));
}

#[test]
fn garbage_is_unreadable() {
    assert!(matches!(
        load_map_mesh(b"not a map at all"),
        Err(MapMeshError::Unreadable(_))
    ));
}

#[test]
fn a_vbsp_panic_is_unreadable_and_leaves_the_thread_unmarked() {
    let bad = bsp(&BspOptions {
        bad_plane: true,
        ..BspOptions::default()
    });
    assert!(matches!(
        load_map_mesh(&bad),
        Err(MapMeshError::Unreadable(_))
    ));
    assert!(!panic_mark::is_marked());
}

#[test]
fn more_triangles_than_the_cap_is_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cp_synthetic.bsp");
    std::fs::write(&path, bsp(&BspOptions::default())).unwrap();
    assert!(matches!(
        load_map_file_capped(&path, MAX_MAP_BYTES, 3),
        Err(MapMeshError::TooLarge)
    ));
    assert_eq!(
        load_map_file_capped(&path, MAX_MAP_BYTES, 4)
            .unwrap()
            .triangle_count(),
        4
    );
}

#[test]
fn a_file_over_the_byte_cap_is_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cp_synthetic.bsp");
    let bytes = bsp(&BspOptions::default());
    std::fs::write(&path, &bytes).unwrap();
    let len = bytes.len() as u64;
    assert!(matches!(
        load_map_file_capped(&path, len - 1, MAX_MAP_TRIANGLES),
        Err(MapMeshError::TooLarge)
    ));
    assert!(load_map_file_capped(&path, len, MAX_MAP_TRIANGLES).is_ok());
    assert_eq!(load_map_file(&path).unwrap().triangle_count(), 4);
}

#[test]
fn a_missing_file_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        load_map_file(&dir.path().join("nope.bsp")),
        Err(MapMeshError::Unreadable(_))
    ));
}

#[test]
fn the_caps_are_the_specs() {
    assert_eq!(MAX_MAP_TRIANGLES, 1_000_000);
    assert_eq!(MAX_MAP_BYTES, 512 * 1024 * 1024);
}

#[test]
fn a_ray_hits_the_drawn_floor() {
    let mesh = mesh(BspOptions::default());
    let hit = mesh
        .ray_hit([32., 32., 50.], [0., 0., -1.], 96.)
        .expect("hit");
    assert!((hit - 50.).abs() < 1e-3, "{hit}");
    assert_eq!(mesh.ray_hit([32., 32., 50.], [0., 0., 1.], 96.), None);
    assert!(mesh.grid_bytes() > 0);
}

#[test]
fn a_bad_ray_never_hits() {
    let mesh = mesh(BspOptions::default());
    assert_eq!(mesh.ray_hit([32., 32., 50.], [0., 0., -2.], 96.), None);
    assert_eq!(mesh.ray_hit([32., 32., 50.], [0., 0., 0.], 96.), None);
    assert_eq!(mesh.ray_hit([f32::NAN, 32., 50.], [0., 0., -1.], 96.), None);
    assert_eq!(mesh.ray_hit([32., 32., 50.], [0., 0., -1.], f32::NAN), None);
    assert_eq!(mesh.ray_hit([32., 32., 50.], [0., 0., -1.], -5.), None);
}

fn drawn_with(class: &'static str, rendermode: Option<&'static str>) -> usize {
    mesh(BspOptions {
        brush_class: class,
        brush_rendermode: rendermode,
        ..BspOptions::default()
    })
    .triangle_count()
}

#[test]
fn a_respawn_room_visualizer_is_not_drawn() {
    // Only the world floor's two triangles remain.
    assert_eq!(drawn_with("func_respawnroomvisualizer", None), 2);
}

#[test]
fn every_trigger_brush_is_not_drawn() {
    assert_eq!(drawn_with("trigger_capture_area", None), 2);
    assert_eq!(drawn_with("TRIGGER_HURT", None), 2);
}

#[test]
fn the_other_listed_brushes_are_not_drawn() {
    for class in [
        "func_respawnroom",
        "func_nobuild",
        "func_regenerate",
        "func_areaportal",
        "func_areaportalwindow",
        "func_occluder",
        "func_capturezone",
        "func_upgradestation",
        "func_clip_vphysics",
        "func_viscluster",
        "func_dustmotes",
        "func_dustcloud",
        "dispenser_touch_trigger",
    ] {
        assert_eq!(drawn_with(class, None), 2, "{class} was drawn");
    }
}

#[test]
fn a_brush_with_rendermode_10_is_not_drawn() {
    assert_eq!(drawn_with("func_brush", Some("10")), 2);
}

#[test]
fn other_brushes_are_still_drawn() {
    assert_eq!(drawn_with("func_brush", None), 4);
    assert_eq!(drawn_with("func_illusionary", Some("0")), 4);
    // A door is still drawn, as a mover rather than in the static mesh.
    let door = mesh(BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    });
    assert_eq!(door.triangle_count(), 2);
    assert_eq!(door.mover(1).map(|p| p.positions().len()), Some(6));
}

fn near2(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

#[test]
fn every_vertex_has_a_uv_from_its_texture_axes() {
    let mesh = mesh(BspOptions::default());
    assert_eq!(mesh.uvs().len(), mesh.positions().len());
    // The world floor spans 0..64 on a 64x64 texture, so its corners map to 0..1.
    for (p, uv) in mesh.positions().iter().zip(mesh.uvs()) {
        if near(*p, [64., 0., 0.]) {
            assert!(near2(*uv, [1., 0.]), "{uv:?}");
        }
        if near(*p, [0., 64., 0.]) {
            assert!(near2(*uv, [0., 1.]), "{uv:?}");
        }
    }
}

#[test]
fn a_placed_brush_keeps_the_uvs_of_its_local_corners() {
    // *1 is turned 90 degrees and moved to x 36..100; its UVs still span 0..1.
    let mesh = mesh(BspOptions::default());
    let at = |corner: [f32; 3]| {
        let i = mesh
            .positions()
            .iter()
            .position(|p| near(*p, corner))
            .unwrap();
        mesh.uvs()[i]
    };
    let (a, b) = (at([100., 0., 0.]), at([36., 64., 0.]));
    for uv in [a, b] {
        assert!(
            (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]),
            "{uv:?}"
        );
    }
    assert!(!near2(a, b));
}

#[test]
fn drawn_materials_are_listed_once_lowercased_in_first_use_order() {
    let one = mesh(BspOptions::default());
    let names: Vec<&str> = one.materials().iter().map(|m| m.name()).collect();
    assert_eq!(names, ["dev/grey"]);
    assert_eq!(one.materials()[0].reflectivity(), [0.5, 0.5, 0.5]);

    let two = mesh(BspOptions {
        brush_blue: true,
        ..BspOptions::default()
    });
    let names: Vec<&str> = two.materials().iter().map(|m| m.name()).collect();
    assert_eq!(names, ["dev/grey", "dev/blue"]);
    assert_eq!(two.materials()[1].reflectivity(), [0.1, 0.2, 0.9]);
}

#[test]
fn a_texdata_name_loses_its_vmt_suffix_and_backslashes() {
    let mesh = mesh(BspOptions {
        grey_name: "WATER\\WELL.vmt",
        ..BspOptions::default()
    });
    assert_eq!(mesh.materials()[0].name(), "water/well");
}

#[test]
fn ranges_cover_every_vertex_in_material_order() {
    let mesh = mesh(BspOptions {
        brush_blue: true,
        ..BspOptions::default()
    });
    let spans: Vec<(u32, u32, u32)> = mesh
        .ranges()
        .iter()
        .map(|r| (r.material(), r.first_vertex(), r.vertex_count()))
        .collect();
    assert_eq!(spans, [(0, 0, 6), (1, 6, 6)]);
    // The blue range holds the placed brush, which sits at x >= 36.
    assert!(mesh.positions()[6..12].iter().all(|p| p[0] >= 36. - 1e-3));
    assert!(mesh.ray_hit([50., 32., 50.], [0., 0., -1.], 96.).is_some());
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME"]
fn real_displacement_triangles_match_vbsps() {
    let tf =
        std::path::PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME"))
            .join("tf");
    // koth_product_final has 557 displacement faces. vbsp's own triangulation of the drawn
    // displacement faces must give exactly the positions core's does, as a multiset.
    let path = tf.join("maps/koth_product_final.bsp");
    let mesh = load_map_file(&path).unwrap();
    assert_eq!(mesh.uvs().len(), mesh.positions().len());
    let bytes = std::fs::read(&path).unwrap();
    let bsp = vbsp::Bsp::read(&bytes).unwrap();
    let key = |p: [f32; 3]| p.map(|v| (v * 8.).round() as i64);
    let mut theirs: Vec<[i64; 3]> = bsp
        .models()
        .next()
        .unwrap()
        .faces()
        .filter(|f| {
            f.is_visible()
                && f.displacement().is_some()
                && !f
                    .texture()
                    .name()
                    .to_ascii_lowercase()
                    .starts_with("tools/")
        })
        .flat_map(|f| {
            f.vertex_positions()
                .map(|v| key([v.x, v.y, v.z]))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut ours: Vec<[i64; 3]> = mesh.positions().iter().map(|p| key(*p)).collect();
    theirs.sort_unstable();
    ours.sort_unstable();
    // Every vbsp displacement vertex appears in core's mesh at least as often.
    let mut at = 0;
    for v in &theirs {
        while at < ours.len() && ours[at] < *v {
            at += 1;
        }
        assert!(
            at < ours.len() && ours[at] == *v,
            "vbsp vertex {v:?} missing from the mesh"
        );
        at += 1;
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME"]
fn real_displacements_sample_their_own_lightmap() {
    let tf =
        std::path::PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME"))
            .join("tf");
    for map in ["koth_product_final", "cp_sunshine"] {
        displacements_sample_their_own_lightmap(&tf.join(format!("maps/{map}.bsp")));
    }
}

// Every vertex of a lit world displacement must sample inside its own tile's luxels; one
// sampling past them draws a neighbour's light, or the atlas border, on the ground.
fn displacements_sample_their_own_lightmap(path: &std::path::Path) {
    let mesh = load_map_file(path).unwrap();
    let layout = mesh.lightmap_layout().unwrap();
    let side = layout.side() as f32;
    let key = |p: [f32; 3]| p.map(|v| (v * 8.).round() as i64);
    let mut uvs: std::collections::HashMap<[i64; 3], Vec<[f32; 2]>> = Default::default();
    for (p, uv) in mesh.positions().iter().zip(mesh.lightmap_uvs()) {
        uvs.entry(key(*p))
            .or_default()
            .push([uv[0] * side, uv[1] * side]);
    }
    let bytes = std::fs::read(path).unwrap();
    let bsp = vbsp::Bsp::read(&bytes).unwrap();
    let (mut checked, mut stray) = (0, Vec::new());
    for (index, face) in bsp.models().next().unwrap().faces().enumerate() {
        let Some(tile) = (face.displacement().is_some())
            .then(|| layout.tiles().iter().find(|t| t.face() as usize == index))
            .flatten()
        else {
            continue;
        };
        let (x0, y0) = (tile.x() as f32 + 0.49, tile.y() as f32 + 0.49);
        let (x1, y1) = (
            x0 + tile.width() as f32 - 0.98,
            y0 + tile.height() as f32 - 0.98,
        );
        let inside = |uv: &[f32; 2]| (x0..=x1).contains(&uv[0]) && (y0..=y1).contains(&uv[1]);
        for v in face.vertex_positions() {
            checked += 1;
            let at = uvs.get(&key([v.x, v.y, v.z])).map(Vec::as_slice);
            if !at.unwrap_or_default().iter().any(inside) {
                stray.push(index);
            }
        }
    }
    stray.dedup();
    assert!(checked > 0, "{}: no lit displacement", path.display());
    assert!(
        stray.is_empty(),
        "{}: {} lit displacements sample outside their tile, first {:?}",
        path.display(),
        stray.len(),
        &stray[..stray.len().min(5)]
    );
}

#[test]
fn an_unlit_map_has_no_layout_and_every_vertex_samples_white() {
    let mesh = mesh(BspOptions::default());
    assert!(mesh.lightmap_layout().is_none());
    assert_eq!(mesh.lightmap_uvs().len(), mesh.positions().len());
    let first = mesh.lightmap_uvs()[0];
    assert!(mesh.lightmap_uvs().iter().all(|uv| *uv == first));
}

#[test]
fn a_lit_face_gets_a_tile_and_uvs_across_it() {
    let mesh = mesh(BspOptions {
        lit: true,
        ..BspOptions::default()
    });
    let layout = mesh.lightmap_layout().expect("a layout");
    assert_eq!(layout.side(), 512);
    assert_eq!(layout.tiles().len(), 1);
    let tile = layout.tiles()[0];
    assert_eq!(
        (tile.width(), tile.height(), tile.offset(), tile.styles()),
        (5, 5, 0, 1)
    );
    assert!(!tile.bumped());
    let side = 512.0;
    // World floor vertex (64, 0, 0): s = 64 / 16 = 4, t = 0.
    let i = mesh
        .positions()
        .iter()
        .position(|p| near(*p, [64., 0., 0.]))
        .unwrap();
    let expect = [
        (tile.x() as f32 + 4.5) / side,
        (tile.y() as f32 + 0.5) / side,
    ];
    assert!(
        near2(mesh.lightmap_uvs()[i], expect),
        "{:?} vs {expect:?}",
        mesh.lightmap_uvs()[i]
    );
}

#[test]
fn an_hdr_only_map_takes_the_floor_tile_from_the_hdr_faces() {
    let mesh = mesh(BspOptions {
        hdr_only: true,
        ..BspOptions::default()
    });
    let layout = mesh.lightmap_layout().expect("a layout from the HDR faces");
    assert_eq!(layout.tiles().len(), 1);
    let tile = layout.tiles()[0];
    assert_eq!(
        (
            tile.face(),
            tile.width(),
            tile.height(),
            tile.offset(),
            tile.styles()
        ),
        (0, 5, 5, 0, 1)
    );
}

#[test]
fn a_short_hdr_faces_lump_leaves_the_map_unlit() {
    let mesh = mesh(BspOptions {
        hdr_only: true,
        short_faces_hdr: true,
        ..BspOptions::default()
    });
    assert!(mesh.lightmap_layout().is_none());
}

#[test]
fn the_unlit_brush_samples_the_white_tile_and_no_tiles_overlap() {
    let mesh = mesh(BspOptions {
        lit: true,
        ..BspOptions::default()
    });
    let layout = mesh.lightmap_layout().unwrap();
    let white = layout.white();
    let centre = [
        (white.x() as f32 + 1.) / 512.,
        (white.y() as f32 + 1.) / 512.,
    ];
    let i = mesh
        .positions()
        .iter()
        .position(|p| near(*p, [100., 0., 0.]))
        .unwrap();
    assert!(near2(mesh.lightmap_uvs()[i], centre));
    let tile = layout.tiles()[0];
    let apart = tile.x() + tile.width() < white.x()
        || white.x() + white.width() < tile.x()
        || tile.y() + tile.height() < white.y()
        || white.y() + white.height() < tile.y();
    assert!(apart, "{tile:?} overlaps {white:?}");
}

#[test]
fn a_face_with_two_vertices_draws_nothing_and_lists_no_material() {
    let mesh = mesh(BspOptions {
        brush_blue: true,
        short_brush: true,
        ..BspOptions::default()
    });
    assert_eq!(mesh.triangle_count(), 2, "only the world floor");
    assert!(mesh.materials().iter().all(|m| m.name() != "dev/blue"));
    assert!(mesh.ranges().iter().all(|r| r.vertex_count() > 0));
}

#[test]
fn a_door_is_a_mover_part_in_local_coordinates_with_its_rest_pose() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    });
    // Only the world floor stays baked; the door's floor (x 36..100) left the static mesh.
    assert_eq!(mesh.triangle_count(), 2);
    assert!(near(mesh.bounds().1, [64., 64., 0.]), "{:?}", mesh.bounds());
    assert_eq!(mesh.ray_hit([90., 32., 50.], [0., 0., -1.], 96.), None);

    assert_eq!(mesh.movers().len(), 1);
    let part = &mesh.movers()[0];
    assert_eq!(part.model(), 1);
    assert_eq!(part.positions().len(), 6);
    assert_eq!(part.normals().len(), 6);
    assert!(part.positions().iter().all(|p| {
        (0. ..=64.).contains(&p[0]) && (0. ..=64.).contains(&p[1]) && p[2].abs() < 1e-3
    }));
    for corner in [[0., 0., 0.], [64., 0., 0.], [64., 64., 0.], [0., 64., 0.]] {
        assert!(
            part.positions().iter().any(|p| near(*p, corner)),
            "{corner:?}"
        );
    }
    assert!(part.normals().iter().all(|n| near(*n, [0., 0., 1.])));
    assert_eq!(
        part.rest(),
        MoverPose::new(1, [100., 0., 0.], [0., 90., 0.])
    );
    assert_eq!(mesh.mover(1), Some(part));
    assert_eq!(mesh.mover(0), None);
    assert_eq!(mesh.mover(2), None);
}

#[test]
fn every_moving_class_is_split_out() {
    for class in [
        "func_door",
        "func_door_rotating",
        "func_movelinear",
        "func_tracktrain",
        "func_train",
        "func_rotating",
        "func_plat",
        "func_platrot",
        "func_water_analog",
        "func_button",
        "func_rot_button",
        "momentary_rot_button",
    ] {
        let mesh = mesh(BspOptions {
            brush_class: class,
            ..BspOptions::default()
        });
        assert_eq!(mesh.movers().len(), 1, "{class}");
        assert_eq!(mesh.triangle_count(), 2, "{class}");
    }
}

#[test]
fn a_moving_class_is_matched_in_any_case() {
    for class in ["Func_Door", "FUNC_DOOR_ROTATING"] {
        let mesh = mesh(BspOptions {
            brush_class: class,
            ..BspOptions::default()
        });
        assert_eq!(mesh.movers().len(), 1, "{class}");
        assert_eq!(mesh.triangle_count(), 2, "{class}");
    }
}

#[test]
fn a_func_brush_stays_baked() {
    let mesh = mesh(BspOptions::default());
    assert!(mesh.movers().is_empty());
    assert_eq!(mesh.mover(1), None);
    assert_eq!(mesh.triangle_count(), 4);
}

#[test]
fn a_door_at_its_rest_pose_lands_where_the_bake_puts_a_brush() {
    let door = mesh(BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    });
    let baked = mesh(BspOptions::default());
    let part = door.mover(1).expect("a door part");
    let m = part.rest().matrix();
    // The bake writes the world floor first, then *1's floor in the same face order.
    let brush = &baked.positions()[door.positions().len()..];
    assert_eq!(brush.len(), part.positions().len());
    for (local, want) in part.positions().iter().zip(brush) {
        let placed = m.map(|r| r[0] * local[0] + r[1] * local[1] + r[2] * local[2] + r[3]);
        assert!(near(placed, *want), "{placed:?} != {want:?}");
    }
}

#[test]
fn mover_triangles_count_toward_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cp_synthetic.bsp");
    let door = BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    };
    std::fs::write(&path, bsp(&door)).unwrap();
    // Two static and two door triangles: a cap of 3 holds the static mesh but not both.
    assert!(matches!(
        load_map_file_capped(&path, MAX_MAP_BYTES, 3),
        Err(MapMeshError::TooLarge)
    ));
    let mesh = load_map_file_capped(&path, MAX_MAP_BYTES, 4).unwrap();
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(mesh.movers().len(), 1);
}

#[test]
fn a_doors_material_is_listed_but_stays_out_of_the_world_ranges() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        brush_blue: true,
        lit: true,
        ..BspOptions::default()
    });
    let blue = mesh
        .materials()
        .iter()
        .position(|m| m.name() == "dev/blue")
        .expect("dev/blue is listed") as u32;
    let part = mesh.mover(1).unwrap();
    assert!(part.ranges().iter().any(|r| r.material() == blue));
    assert!(mesh.ranges().iter().all(|r| r.material() != blue));
    let covered: u32 = mesh.ranges().iter().map(|r| r.vertex_count()).sum();
    assert_eq!(covered as usize, mesh.positions().len());
    assert_eq!(mesh.uvs().len(), mesh.positions().len());
    assert_eq!(mesh.lightmap_uvs().len(), mesh.positions().len());
    let tiles = mesh.lightmap_layout().map_or(0, |l| l.tiles().len());
    assert_eq!(tiles, 1, "only the world floor is lit");
}

#[test]
fn a_doors_material_joins_the_maps_list_but_no_world_range() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        brush_blue: true,
        ..BspOptions::default()
    });
    let names: Vec<&str> = mesh.materials().iter().map(|m| m.name()).collect();
    assert_eq!(names, ["dev/grey", "dev/blue"]);
    let world: Vec<u32> = mesh.ranges().iter().map(|r| r.material()).collect();
    assert_eq!(world, [0]);
    let part = mesh.mover(1).unwrap();
    let spans: Vec<(u32, u32, u32)> = part
        .ranges()
        .iter()
        .map(|r| (r.material(), r.first_vertex(), r.vertex_count()))
        .collect();
    assert_eq!(spans, [(1, 0, 6)]);
}

#[test]
fn a_doors_uvs_come_from_its_local_corners() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    });
    let part = mesh.mover(1).unwrap();
    assert_eq!(part.uvs().len(), part.positions().len());
    for (p, uv) in part.positions().iter().zip(part.uvs()) {
        assert!(near2(*uv, [p[0] / 64., p[1] / 64.]), "{p:?} has {uv:?}");
    }
}

#[test]
fn a_lit_door_gets_its_own_tile_and_an_unlit_one_samples_white() {
    let lit = mesh(BspOptions {
        brush_class: "func_door",
        lit: true,
        lit_brush: true,
        ..BspOptions::default()
    });
    let layout = lit.lightmap_layout().expect("a layout");
    assert_eq!(layout.tiles().len(), 2, "the floor's tile, then the door's");
    let part = lit.mover(1).unwrap();
    assert_eq!(part.lightmap_uvs().len(), part.positions().len());
    let tile = layout.tiles()[1];
    let side = layout.side() as f32;
    let i = part
        .positions()
        .iter()
        .position(|p| near(*p, [64., 0., 0.]))
        .unwrap();
    let expect = [
        (tile.x() as f32 + 4.5) / side,
        (tile.y() as f32 + 0.5) / side,
    ];
    assert!(
        near2(part.lightmap_uvs()[i], expect),
        "{:?} vs {expect:?}",
        part.lightmap_uvs()[i]
    );

    let unlit = mesh(BspOptions {
        brush_class: "func_door",
        lit: true,
        ..BspOptions::default()
    });
    let layout = unlit.lightmap_layout().unwrap();
    let side = layout.side() as f32;
    let centre = [
        (layout.white().x() as f32 + 1.) / side,
        (layout.white().y() as f32 + 1.) / side,
    ];
    let part = unlit.mover(1).unwrap();
    assert!(part.lightmap_uvs().iter().all(|uv| near2(*uv, centre)));
}

#[test]
fn a_door_with_nothing_to_draw_is_no_mover_and_names_no_material() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        brush_blue: true,
        short_brush: true,
        ..BspOptions::default()
    });
    assert!(mesh.movers().is_empty());
    assert!(mesh.materials().iter().all(|m| m.name() != "dev/blue"));
}

#[test]
fn an_unlit_map_gives_a_door_zero_lightmap_uvs() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        ..BspOptions::default()
    });
    let part = mesh.mover(1).unwrap();
    assert!(part.lightmap_uvs().iter().all(|uv| *uv == [0.0; 2]));
}

#[test]
fn a_door_with_rendermode_10_is_not_a_mover() {
    let mesh = mesh(BspOptions {
        brush_class: "func_door",
        brush_rendermode: Some("10"),
        ..BspOptions::default()
    });
    assert!(mesh.movers().is_empty());
    assert_eq!(mesh.triangle_count(), 2);
}

#[test]
fn only_an_hdr_only_map_says_its_lighting_is_hdr() {
    let ldr = mesh(BspOptions {
        lit: true,
        lighting: Some(vec![255; 100]),
        ..BspOptions::default()
    });
    assert!(!ldr.hdr_lighting());
    assert!(
        mesh(BspOptions {
            hdr_only: true,
            ..BspOptions::default()
        })
        .hdr_lighting()
    );
}

const CAMERA_FRONT: &str = "\"classname\" \"sky_camera\"\n\"origin\" \"200 0 0\"\n\"scale\" \"16\"";
const CAMERA_BACK: &str = "\"classname\" \"sky_camera\"\n\"origin\" \"10 10 5\"\n\"scale\" \"16\"";

// Plane x = 90: front (area 1) holds brush *1 (blue, origin 100), back (area 2) the grey floor,
// whose probe is (32, 32, 1).
fn sky_map(camera: Option<&str>, brush_origin: &'static str) -> BspOptions {
    BspOptions {
        split: Some(Split { back_solid: false }),
        split_dist: 90.0,
        brush: (brush_origin, "0 90 0"),
        brush_blue: true,
        entities: camera.map(|c| vec![c.to_owned()]).unwrap_or_default(),
        ..BspOptions::default()
    }
}

fn names(mesh: &MapMesh, ranges: &[MaterialRange]) -> Vec<String> {
    ranges
        .iter()
        .map(|r| mesh.materials()[r.material() as usize].name().to_owned())
        .collect()
}

#[test]
fn faces_in_the_sky_cameras_area_move_to_the_sky_ranges() {
    let m = mesh(sky_map(Some(CAMERA_FRONT), "100 0 0"));
    let sky: SkyCamera = m.sky_camera().unwrap();
    assert_eq!((sky.origin(), sky.scale()), ([200., 0., 0.], 16.));
    assert_eq!(names(&m, m.ranges()), ["dev/grey"]);
    assert_eq!(names(&m, m.sky_ranges()), ["dev/blue"]);
    let world_end: u32 = m.ranges().iter().map(|r| r.vertex_count()).sum();
    let sky_count: u32 = m.sky_ranges().iter().map(|r| r.vertex_count()).sum();
    assert_eq!(m.sky_ranges()[0].first_vertex(), world_end);
    assert_eq!((world_end + sky_count) as usize, m.positions().len());
}

#[test]
fn the_camera_picks_which_area_is_sky() {
    let m = mesh(sky_map(Some(CAMERA_BACK), "100 0 0"));
    assert_eq!(names(&m, m.ranges()), ["dev/blue"]);
    assert_eq!(names(&m, m.sky_ranges()), ["dev/grey"]);
}

#[test]
fn a_brush_without_an_origin_is_placed_by_its_bounds() {
    // Model *1's bounds centre (32, 32, 0) is in the back area, so it stays world.
    let m = mesh(sky_map(Some(CAMERA_FRONT), ""));
    assert!(m.sky_ranges().is_empty());
    assert_eq!(names(&m, m.ranges()), ["dev/grey", "dev/blue"]);
}

#[test]
fn without_a_usable_sky_camera_everything_stays_world() {
    let bad_scale = "\"classname\" \"sky_camera\"\n\"origin\" \"200 0 0\"\n\"scale\" \"0\"";
    let in_solid = BspOptions {
        split: Some(Split { back_solid: true }),
        ..sky_map(Some(CAMERA_BACK), "100 0 0")
    };
    for m in [
        mesh(sky_map(None, "100 0 0")),
        mesh(sky_map(Some(bad_scale), "100 0 0")),
        mesh(in_solid),
    ] {
        assert_eq!(m.sky_camera(), None);
        assert!(m.sky_ranges().is_empty());
        assert_eq!(names(&m, m.ranges()), ["dev/grey", "dev/blue"]);
    }
}

#[test]
fn a_camera_whose_area_holds_every_face_makes_no_sky() {
    // The default map is one leaf in area 0, so its camera's area would take every face.
    let m = mesh(BspOptions {
        entities: vec![CAMERA_FRONT.to_owned()],
        ..BspOptions::default()
    });
    assert_eq!(m.sky_camera(), None);
    assert!(m.sky_ranges().is_empty());
    assert_eq!(m.positions(), mesh(BspOptions::default()).positions());
}

#[test]
fn the_sky_split_reorders_vertices_without_changing_them() {
    let key = |m: &MapMesh| {
        let mut v: Vec<[u32; 3]> = m.positions().iter().map(|p| p.map(f32::to_bits)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(
        key(&mesh(sky_map(Some(CAMERA_FRONT), "100 0 0"))),
        key(&mesh(sky_map(None, "100 0 0")))
    );
}

#[test]
fn rays_and_bounds_see_only_the_world() {
    let down = [0., 0., -1.];
    let hits = |d: Option<f32>| d.is_some_and(|d| (d - 50.).abs() < 1e-3);
    // (80, 30) is over brush *1 (x 36..100) and off the floor (x 0..64).
    let world = mesh(sky_map(None, "100 0 0"));
    assert!(hits(world.ray_hit([80., 30., 50.], down, 100.)));
    let sky = mesh(sky_map(Some(CAMERA_FRONT), "100 0 0"));
    assert_eq!(sky.ray_hit([80., 30., 50.], down, 100.), None);
    assert!(hits(sky.ray_hit([30., 30., 50.], down, 100.)));
    assert!(sky.bounds().1[0] <= 64. + 1e-3, "{:?}", sky.bounds());
}

#[test]
fn the_sky_name_comes_from_worldspawn() {
    let named = |name| {
        mesh(BspOptions {
            sky_name: name,
            ..BspOptions::default()
        })
    };
    assert_eq!(named(Some("Sky_TF2_04")).sky_name(), Some("sky_tf2_04"));
    assert_eq!(named(Some("../../x")).sky_name(), None);
    assert_eq!(named(None).sky_name(), None);
}
