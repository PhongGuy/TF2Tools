//! Where the demo viewer's static props come from: a source per map that reads the props once
//! and then their textures, so tests can stand in for the game files.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tf2tools_core::{
    GameMaterials, MapMesh, MapProps, PropLight, TextureLimits, load_map_props_and_materials,
    load_model_textures,
};

use super::prop_pack::{PropGroup, PropMesh, PropPlace, PropScene};
use super::skin_draw::ModelSkins;

/// One map's props and their textures; `textures` follows a successful `props`.
pub trait PropSource: Send {
    fn props(&mut self, mesh: &MapMesh, cancel: &AtomicBool) -> Result<PropScene, String>;
    /// One look list per `batch` entry, in order.
    fn textures(
        &mut self,
        batch: &[(u32, u8)],
        limits: TextureLimits,
        cancel: &AtomicBool,
    ) -> Result<ModelSkins, String>;
}

/// Opens a source for (tf folder, map file); the real one is `core_props`.
pub type PropLoader = Arc<dyn Fn(&Path, &Path) -> Box<dyn PropSource> + Send + Sync>;

/// `load_map_props_and_materials` with `hdr = mesh.hdr_lighting()`, converted to a `PropScene`;
/// its textures through the returned `GameMaterials` and `load_model_textures` over
/// `texture_batch()`, converted with `ModelSkins::from_core` and reordered to the asked batch
/// through `PropInstance::looks`. The map's BSP is read once.
pub fn core_props() -> PropLoader {
    Arc::new(|tf_dir: &Path, map: &Path| {
        Box::new(CoreProps {
            tf_dir: tf_dir.to_path_buf(),
            map: map.to_path_buf(),
            loaded: None,
        }) as Box<dyn PropSource>
    })
}

/// The game files' source. It keeps the props and the search path they were read through, as
/// the textures need each model's materials and the map's own pakfile.
struct CoreProps {
    tf_dir: PathBuf,
    map: PathBuf,
    loaded: Option<(MapProps, GameMaterials)>,
}

impl PropSource for CoreProps {
    fn props(&mut self, mesh: &MapMesh, cancel: &AtomicBool) -> Result<PropScene, String> {
        let (props, materials) =
            load_map_props_and_materials(&self.tf_dir, &self.map, mesh.hdr_lighting(), cancel)
                .map_err(|e| e.to_string())?;
        let scene = scene_of(&props);
        self.loaded = Some((props, materials));
        Ok(scene)
    }

    fn textures(
        &mut self,
        batch: &[(u32, u8)],
        limits: TextureLimits,
        cancel: &AtomicBool,
    ) -> Result<ModelSkins, String> {
        let (props, materials) = self
            .loaded
            .as_mut()
            .ok_or_else(|| "no props were loaded".to_string())?;
        let textures = load_model_textures(materials, &props.texture_batch(), limits, cancel)
            .map_err(|e| e.to_string())?;
        let mut skins = ModelSkins::from_core(textures);
        let looks = std::mem::take(&mut skins.looks);

        // Core answers one look list per entry of its own batch; hand each asked (model, skin)
        // the list of the first instance placed with it, empty when none is.
        skins.looks = batch
            .iter()
            .map(|&(model, skin)| {
                props
                    .instances()
                    .iter()
                    .find(|i| i.model() == model && i.skin() == skin)
                    .and_then(|i| looks.get(i.looks() as usize))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        Ok(skins)
    }
}

// Core's props moved into the app's own scene. A group index past u32 saturates, which the
// packer then rejects as running past the model's indices.
fn scene_of(props: &MapProps) -> PropScene {
    let index = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let models = props
        .models()
        .iter()
        .map(|m| PropMesh {
            path: m.path().to_string(),
            positions: m.positions().to_vec(),
            normals: m.normals().to_vec(),
            uvs: m.uvs().to_vec(),
            indices: m.indices().to_vec(),
            groups: m
                .groups()
                .iter()
                .map(|g| PropGroup {
                    first: index(g.first()),
                    count: index(g.count()),
                    material: g.material(),
                })
                .collect(),
        })
        .collect();
    let instances = props
        .instances()
        .iter()
        .map(|i| PropPlace {
            model: i.model(),
            origin: i.origin(),
            angles: i.angles(),
            skin: i.skin(),
            light: match i.light() {
                PropLight::Vertex { first } => Some(first),
                PropLight::Ambient | _ => None,
            },
            in_sky: i.in_sky(),
        })
        .collect();
    PropScene {
        models,
        instances,
        lights: props.lights().to_vec(),
        ambient: props.ambient(),
        missing: props.missing_models(),
        vhv_rejected: props.vhv_rejected(),
        light_over_budget: props.light_over_budget(),
    }
}
