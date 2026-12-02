//! The prop packer and the real prop source: layout, batching, light ranges and what each skips.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use tf2tools_app::viewer::prop_draw::{PropLook, PropPass, core_props, prop_look};
use tf2tools_app::viewer::prop_pack::{
    MAX_PROP_INSTANCES, MAX_PROP_MODELS, NO_LIGHT, PROP_INSTANCE_BYTES, PROP_LIGHT_BUDGET,
    PROP_MESH_BUDGET, PROP_VERTEX_BYTES, PropBatch, PropGroup, PropMesh, PropPack, PropPlace,
    PropScene,
};
use tf2tools_app::viewer::skin_draw::SkinLook;
use tf2tools_core::{Surface, load_map_mesh};

use crate::support::demo_view_fixtures::{BspOptions, bsp};
use crate::support::fake_props::{plate, prop_at};

fn tri(material: usize) -> PropMesh {
    PropMesh {
        path: String::new(),
        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        normals: vec![[0., 0., 1.]; 3],
        uvs: vec![[0., 0.], [1., 0.], [0., 1.]],
        indices: vec![0, 1, 2],
        groups: vec![PropGroup {
            first: 0,
            count: 3,
            material,
        }],
    }
}

fn place(model: u32, skin: u8, origin: [f32; 3]) -> PropPlace {
    PropPlace {
        model,
        origin,
        angles: [0.; 3],
        skin,
        light: None,
        in_sky: false,
    }
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_ne_bytes(*c))
        .collect()
}

// Packed instance `i`'s transform rows and light base; its trailing padding must be zero.
fn instance(pack: &PropPack, i: usize) -> (Vec<f32>, u32) {
    let record = &pack.instance_bytes[i * PROP_INSTANCE_BYTES..(i + 1) * PROP_INSTANCE_BYTES];
    assert_eq!(record[52..], [0; 12], "instance {i}'s padding");
    (
        floats(&record[..48]),
        u32::from_ne_bytes(record[48..52].try_into().unwrap()),
    )
}

#[test]
fn models_pack_back_to_back_with_their_own_index_ranges() {
    let scene = PropScene {
        models: vec![tri(0), tri(1)],
        instances: vec![place(1, 0, [0.; 3]), place(0, 0, [0.; 3])],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert_eq!(PROP_VERTEX_BYTES, 32);
    assert_eq!(pack.vertex_bytes.len(), 6 * 32);
    assert_eq!(
        floats(&pack.vertex_bytes[32..64]),
        [1., 0., 0., 0., 0., 1., 1., 0.]
    );
    let second = pack.models[1].as_ref().unwrap();
    assert_eq!((second.first_vertex, second.first_index), (3, 3));
    assert_eq!(
        second.groups,
        [PropGroup {
            first: 0,
            count: 3,
            material: 1
        }]
    );
    assert_eq!(pack.index_bytes.len() % 4, 0);
    assert_eq!(pack.mesh_bytes(), (6 * 32 + pack.index_bytes.len()) as u64);
    assert_eq!(pack.gpu_bytes(), pack.mesh_bytes() + 2 * 64);
}

#[test]
fn instances_group_into_one_batch_per_model_and_skin() {
    let scene = PropScene {
        models: vec![tri(0), tri(0)],
        instances: vec![
            place(1, 0, [1., 0., 0.]),
            place(0, 2, [2., 0., 0.]),
            place(1, 0, [3., 0., 0.]),
            place(0, 0, [4., 0., 0.]),
        ],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert_eq!(
        pack.batches,
        [
            PropBatch {
                model: 0,
                skin: 0,
                instances: 0..1
            },
            PropBatch {
                model: 0,
                skin: 2,
                instances: 1..2
            },
            PropBatch {
                model: 1,
                skin: 0,
                instances: 2..4
            },
        ]
    );
    assert_eq!(pack.skin_batch(), [(0, 0), (0, 2), (1, 0)]);
    assert_eq!(
        pack.origins,
        [[4., 0., 0.], [2., 0., 0.], [1., 0., 0.], [3., 0., 0.]]
    );
    assert_eq!(pack.draws(), 3);
}

#[test]
fn an_instance_carries_its_source_rotation_origin_and_light_base() {
    let turned = PropPlace {
        angles: [0., 90., 0.],
        light: Some(0),
        ..place(0, 0, [10., 20., 30.])
    };
    let scene = PropScene {
        models: vec![tri(0)],
        instances: vec![turned],
        lights: vec![7; 3],
        ..PropScene::default()
    };
    let (rows, base) = instance(&PropPack::new(&scene), 0);
    // Yaw 90 turns +x onto +y; row r is (m[r][0], m[r][1], m[r][2], origin[r]).
    let expected = [0., -1., 0., 10., 1., 0., 0., 20., 0., 0., 1., 30.];
    for (got, want) in rows.iter().zip(expected) {
        assert!((got - want).abs() < 1e-5, "{rows:?}");
    }
    assert_eq!(base, 0);
}

#[test]
fn a_light_range_past_the_lights_falls_back_to_the_ambient() {
    let lit = |first| PropPlace {
        light: Some(first),
        ..place(0, 0, [0.; 3])
    };
    let scene = PropScene {
        models: vec![tri(0)],
        instances: vec![lit(0), lit(1), lit(u32::MAX - 1), place(0, 0, [0.; 3])],
        lights: vec![1, 2, 3],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    let bases: Vec<u32> = (0..4).map(|i| instance(&pack, i).1).collect();
    assert_eq!(bases, [0, NO_LIGHT, NO_LIGHT, NO_LIGHT]);
    assert_eq!(pack.light_bytes(), 12);
}

#[test]
fn sky_props_stay_out_of_world_batches_and_broken_models_are_left_out_and_counted() {
    let mut short_normals = tri(0);
    short_normals.normals.pop();
    let mut index_past = tri(0);
    index_past.indices[2] = 3;
    let mut group_past = tri(0);
    group_past.groups[0].count = 6;
    let mut ragged = tri(0);
    ragged.indices.push(0);
    let mut huge = tri(0);
    huge.positions = vec![[0.; 3]; 65_537];
    huge.normals = vec![[0., 0., 1.]; 65_537];
    huge.uvs = vec![[0.; 2]; 65_537];
    let sky = PropPlace {
        in_sky: true,
        ..place(0, 0, [0.; 3])
    };
    let scene = PropScene {
        models: vec![tri(0), short_normals, index_past, group_past, huge, ragged],
        instances: vec![
            sky,
            place(0, 0, [0.; 3]),
            place(1, 0, [0.; 3]),
            place(2, 0, [0.; 3]),
            place(3, 0, [0.; 3]),
            place(4, 0, [0.; 3]),
            place(5, 0, [0.; 3]),
            place(9, 0, [0.; 3]),
        ],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert_eq!(
        pack.batches,
        [PropBatch {
            model: 0,
            skin: 0,
            instances: 0..1
        }]
    );
    assert_eq!((pack.sky, pack.skipped), (1, 6));
    assert!(pack.models[1..].iter().all(Option::is_none));
    assert_eq!(pack.vertex_bytes.len(), 3 * 32);
}

#[test]
fn models_and_instances_past_their_caps_are_skipped_and_an_empty_scene_packs_nothing() {
    let scene = PropScene {
        models: vec![tri(0)],
        instances: vec![place(0, 0, [0.; 3]); MAX_PROP_INSTANCES + 1],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert_eq!(pack.batches[0].instances, 0..MAX_PROP_INSTANCES as u32);
    assert_eq!(pack.skipped, 1);
    let many = PropScene {
        models: vec![tri(0); MAX_PROP_MODELS + 1],
        instances: vec![
            place(MAX_PROP_MODELS as u32 - 1, 0, [0.; 3]),
            place(MAX_PROP_MODELS as u32, 0, [0.; 3]),
        ],
        ..PropScene::default()
    };
    let capped = PropPack::new(&many);
    assert!(
        capped.models[MAX_PROP_MODELS - 1].is_some() && capped.models[MAX_PROP_MODELS].is_none()
    );
    assert_eq!((capped.batches.len(), capped.skipped), (1, 1));
    let empty = PropPack::new(&PropScene::default());
    assert!(empty.batches.is_empty());
    assert_eq!((empty.draws(), empty.gpu_bytes()), (0, 0));
}

#[test]
fn a_folder_without_the_map_gives_no_props() {
    let dir = tempfile::tempdir().unwrap();
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    let mut source = core_props()(dir.path(), &dir.path().join("maps/none.bsp"));
    assert!(source.props(&mesh, &AtomicBool::new(false)).is_err());
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME; run with --release"]
fn cp_sunshine_props_pack_whole_within_budget() {
    let tf =
        PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf");
    let map = tf.join("maps/cp_sunshine.bsp");
    let mesh = tf2tools_core::load_map_file(&map).expect("the map");
    let mut source = core_props()(&tf, &map);
    let started = Instant::now();
    let scene = source
        .props(&mesh, &AtomicBool::new(false))
        .expect("the props");
    let took = started.elapsed();
    let pack = PropPack::new(&scene);
    let in_sky = scene.instances.iter().filter(|p| p.in_sky).count();
    println!(
        "cp_sunshine props in {took:?}: {} models, {} instances, {} in the sky, {} skipped, mesh {} B, light {} B, {} draws",
        scene.models.len(),
        scene.instances.len(),
        pack.sky,
        pack.skipped,
        pack.mesh_bytes(),
        pack.light_bytes(),
        pack.draws()
    );
    // Core's output already keeps within the caps, so the app's conversion and pack drop nothing.
    assert_eq!(pack.skipped, 0);
    assert_eq!(pack.sky, in_sky);
    assert!(pack.sky > 0);
    assert!(pack.mesh_bytes() <= PROP_MESH_BUDGET && pack.light_bytes() <= PROP_LIGHT_BUDGET);
}

#[test]
fn each_look_picks_its_kind_and_pipeline() {
    let look = |texture, surface, two_sided| SkinLook {
        texture,
        surface,
        two_sided,
    };
    let picked = |kind, pass| PropLook { kind, pass };
    assert_eq!(prop_look(None, &[true]), picked(5, PropPass::CullNone));
    assert_eq!(
        prop_look(Some(&look(None, Surface::Opaque, false)), &[true]),
        picked(5, PropPass::CullNone)
    );
    assert_eq!(
        prop_look(Some(&look(Some(1), Surface::Opaque, false)), &[true]),
        picked(5, PropPass::CullNone)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::Opaque, false)), &[false]),
        picked(5, PropPass::CullNone)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::Opaque, false)), &[true]),
        picked(0, PropPass::CullBack)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::Opaque, true)), &[true]),
        picked(0, PropPass::CullNone)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::AlphaTest, false)), &[true]),
        picked(1, PropPass::CullBack)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::Translucent, false)), &[true]),
        picked(2, PropPass::Blended)
    );
    assert_eq!(
        prop_look(Some(&look(Some(0), Surface::Unlit, false)), &[true]),
        picked(0, PropPass::CullBack)
    );
}

#[test]
fn sky_instances_pack_after_the_world_in_their_own_batches() {
    let mut sky = prop_at(0, [1., 2., 3.], None);
    sky.in_sky = true;
    let scene = PropScene {
        models: vec![plate(true)],
        instances: vec![sky, prop_at(0, [4., 5., 6.], None)],
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert_eq!(
        pack.batches,
        [PropBatch {
            model: 0,
            skin: 0,
            instances: 0..1
        }]
    );
    assert_eq!(
        pack.sky_batches,
        [PropBatch {
            model: 0,
            skin: 0,
            instances: 1..2
        }]
    );
    assert_eq!(pack.origins, [[4., 5., 6.], [1., 2., 3.]]);
    assert_eq!(pack.sky, 1);
    assert_eq!(pack.skin_batch(), [(0, 0), (0, 0)]);
}

#[test]
fn sky_instances_share_the_instance_cap_in_scene_order() {
    let mut sky = place(0, 0, [0.; 3]);
    sky.in_sky = true;
    let mut instances = vec![place(0, 0, [0.; 3]); MAX_PROP_INSTANCES];
    instances.push(sky);
    let scene = PropScene {
        models: vec![tri(0)],
        instances,
        ..PropScene::default()
    };
    let pack = PropPack::new(&scene);
    assert!(pack.sky_batches.is_empty(), "{:?}", pack.sky_batches);
    assert_eq!((pack.sky, pack.skipped), (1, 1));
    assert_eq!(pack.origins.len(), MAX_PROP_INSTANCES);
}
