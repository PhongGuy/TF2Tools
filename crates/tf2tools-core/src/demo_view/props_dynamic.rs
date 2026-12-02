//! The props a demo shows: each model it names loaded once, each (model, skin) look an instance.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    Loaded, LookBatch, MapProps, PropInstance, PropLight, PropLimits, load_models, open_map,
};
use crate::demo_view::materials::clean;
use crate::error::MapPropsError;

/// Loads each distinct model of `looks` (model path, skin) as `load_map_props` loads a static
/// prop's, through the map's search path. The result holds those models in first-listed order
/// (the missing skipped), one `Ambient` instance per look whose model loaded (origin and angles
/// zero, not in the sky; it only names the look for `texture_batch`), no lights, and the map's
/// ambient for `hdr`. `missing_models` counts looks whose model did not load. Blocking; same
/// errors as `load_map_props`.
pub fn load_prop_models(
    tf_dir: &Path,
    map: &Path,
    hdr: bool,
    looks: &[(String, u8)],
    cancel: &AtomicBool,
) -> Result<MapProps, MapPropsError> {
    let limits = PropLimits::DEFAULT;
    if cancel.load(Ordering::Relaxed) {
        return Err(MapPropsError::Cancelled);
    }
    let (placement, mut fs) = open_map(tf_dir, map, cancel)?;

    // The demo's names are untrusted, so each is cleaned as a placement's is, and the caps cut
    // the list before any model file is opened: past them a look is missing, never read.
    let counted: Vec<(Option<String>, u8)> = looks
        .iter()
        .take(limits.max_instances)
        .map(|(model, skin)| {
            let model = clean(model).filter(|m| m.starts_with("models/") && m.ends_with(".mdl"));
            (model, *skin)
        })
        .collect();
    let mut ranked: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for model in counted.iter().filter_map(|(model, _)| model.as_deref()) {
        if seen.insert(model) {
            ranked.push(model);
        }
    }
    ranked.truncate(limits.max_models);
    let Loaded { models, slots, .. } = load_models(&ranked, &mut fs, limits, cancel)?;

    let mut batch = LookBatch::default();
    let instances: Vec<PropInstance> = counted
        .iter()
        .filter_map(|(model, skin)| {
            let model = *slots.get(model.as_deref()?)?;
            Some(PropInstance {
                model,
                origin: [0.; 3],
                angles: [0.; 3],
                skin: *skin,
                looks: batch.look(&models, model, *skin),
                light: PropLight::Ambient,
                in_sky: false,
            })
        })
        .collect();
    Ok(MapProps {
        models,
        missing_models: looks.len() - instances.len(),
        instances,
        batch: batch.entries,
        lights: Vec::new(),
        ambient: placement.ambient(hdr),
        vhv_rejected: 0,
        light_over_budget: 0,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::demo_view::studio::fixture::{
        BoneSpec, GroupSpec, MdlSpec, MeshSpec, VertSpec, vtx_bytes, vvd_bytes,
    };
    use crate::demo_view::test_support::{BspOptions, bsp};

    const DOOR: &str = "models/props/door";

    // A one-triangle rigid model on material `door`: its MDL, VVD and VTX.
    fn door_files() -> Vec<(String, Vec<u8>)> {
        let mdl = MdlSpec {
            bones: vec![BoneSpec::new("root", -1, [0.; 3])],
            textures: vec!["door"],
            skin0: vec![0],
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
        vec![
            (format!("{DOOR}.mdl"), mdl.bytes()),
            (format!("{DOOR}.vvd"), vvd_bytes(7, 3, &verts, &[])),
            (format!("{DOOR}.dx90.vtx"), vtx),
        ]
    }

    fn zip_of(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            zip.start_file(name.as_str(), opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    // A tf folder whose maps/cp_props.bsp carries the door model in its pakfile.
    fn map_with_door() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let tf = dir.path().join("tf");
        std::fs::create_dir_all(tf.join("maps")).unwrap();
        let map = tf.join("maps/cp_props.bsp");
        let opts = BspOptions {
            pakfile: Some(zip_of(&door_files())),
            ..BspOptions::default()
        };
        std::fs::write(&map, bsp(&opts)).unwrap();
        (dir, tf, map)
    }

    fn looks(list: &[(&str, u8)]) -> Vec<(String, u8)> {
        list.iter().map(|(m, s)| ((*m).to_owned(), *s)).collect()
    }

    #[test]
    fn each_model_loads_once_and_each_look_names_one_instance() {
        let (_dir, tf, map) = map_with_door();
        let wanted = looks(&[
            ("models/props/door.mdl", 0),
            ("models/props/missing.mdl", 0),
            ("models/props/door.mdl", 3),
            ("models/../escape.mdl", 0),
        ]);
        let props = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(false)).unwrap();
        let paths: Vec<&str> = props.models().iter().map(|m| m.path()).collect();
        assert_eq!(paths, ["models/props/door.mdl"]);
        assert_eq!(props.missing_models(), 2);
        let named: Vec<(u32, u8, [f32; 3], bool)> = props
            .instances()
            .iter()
            .map(|i| (i.model(), i.skin(), i.origin(), i.in_sky()))
            .collect();
        assert_eq!(named, [(0, 0, [0.; 3], false), (0, 3, [0.; 3], false)]);
        assert!(
            props
                .instances()
                .iter()
                .all(|i| i.light() == PropLight::Ambient)
        );
        assert!(props.lights().is_empty());
        assert_eq!(
            props.texture_batch().len(),
            1,
            "skin 3 clamps to the model's only family"
        );
        assert_eq!(
            props.ambient(),
            [0.5; 3],
            "the synthetic map has no light_environment"
        );
    }

    #[test]
    fn a_model_outside_models_is_refused_though_the_pakfile_holds_it() {
        // The door's files again under materials/, so only the models/ filter keeps it out.
        let mut files = door_files();
        let outside: Vec<(String, Vec<u8>)> = (files.iter())
            .map(|(name, data)| (name.replacen(DOOR, "materials/x", 1), data.clone()))
            .collect();
        files.extend(outside);
        let dir = tempfile::tempdir().unwrap();
        let tf = dir.path().join("tf");
        std::fs::create_dir_all(tf.join("maps")).unwrap();
        let map = tf.join("maps/cp_props.bsp");
        let opts = BspOptions {
            pakfile: Some(zip_of(&files)),
            ..BspOptions::default()
        };
        std::fs::write(&map, bsp(&opts)).unwrap();
        let wanted = looks(&[("materials/x.mdl", 0), ("models/props/door.mdl", 0)]);
        let props = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(false)).unwrap();
        let paths: Vec<&str> = props.models().iter().map(|m| m.path()).collect();
        assert_eq!(paths, ["models/props/door.mdl"]);
        assert_eq!(props.missing_models(), 1);
    }

    #[test]
    fn a_set_cancel_flag_stops_the_load() {
        let (_dir, tf, map) = map_with_door();
        let wanted = looks(&[("models/props/door.mdl", 0)]);
        let got = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(true));
        assert!(matches!(got, Err(MapPropsError::Cancelled)), "{got:?}");
    }

    #[test]
    fn a_missing_map_is_unreadable_and_no_looks_load_nothing() {
        let (_dir, tf, map) = map_with_door();
        let none = tf.join("maps/none.bsp");
        let got = load_prop_models(&tf, &none, false, &[], &AtomicBool::new(false));
        assert!(
            matches!(got, Err(MapPropsError::MapUnreadable(_))),
            "{got:?}"
        );
        let empty = load_prop_models(&tf, &map, false, &[], &AtomicBool::new(false)).unwrap();
        assert!(empty.models().is_empty() && empty.instances().is_empty());
        assert_eq!(empty.missing_models(), 0);
    }

    #[test]
    fn looks_past_the_model_cap_count_missing_and_are_never_read() {
        let (_dir, tf, map) = map_with_door();
        // 512 names that load nothing fill the cap, so the door, the 513th model, must not be read.
        let mut wanted: Vec<(String, u8)> = (0..512)
            .map(|i| (format!("models/props/missing{i}.mdl"), 0))
            .collect();
        wanted.push(("models/props/door.mdl".to_owned(), 0));
        let props = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(false)).unwrap();
        assert!(
            props.models().is_empty(),
            "past the cap the door is never read"
        );
        assert!(props.instances().is_empty());
        assert_eq!(props.missing_models(), 513);
        // The same door first in the list loads, so the cap, not the door, refused it above.
        wanted.rotate_right(1);
        let props = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(false)).unwrap();
        assert_eq!(props.models().len(), 1);
        assert_eq!(props.missing_models(), 512);
    }

    #[test]
    #[ignore = "needs TF2TOOLS_TF2_GAME and TF2TOOLS_DEMO set to a cp_sunshine demo"]
    fn every_prop_model_a_real_demo_shows_loads() {
        let game = PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME"));
        let dem = PathBuf::from(std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO"));
        let tf = game.join("tf");
        let tracks = crate::read_demo_tracks(&dem, &AtomicBool::new(false)).unwrap();
        let wanted: Vec<(String, u8)> = tracks
            .prop_looks()
            .into_iter()
            .map(|(m, skin)| (tracks.prop_models()[m as usize].clone(), skin))
            .collect();
        let started = std::time::Instant::now();
        let map = tf.join("maps/cp_sunshine.bsp");
        let props = load_prop_models(&tf, &map, false, &wanted, &AtomicBool::new(false)).unwrap();
        let took = started.elapsed().as_secs_f64();
        println!(
            "{} models, {} looks in {took:.3} s",
            props.models().len(),
            wanted.len()
        );
        assert_eq!(props.missing_models(), 0);
        assert_eq!(props.models().len(), tracks.prop_models().len());
    }
}
