//! Where the demo viewer's static props come from: a source per map that reads the props once
//! and then their textures, so tests can stand in for the game files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tf2tools_core::{
    GameMaterials, MapMesh, MapProps, PropLight, TextureLimits, load_map_props_and_materials,
    load_model_textures,
};

use wgpu::util::DeviceExt as _;

use super::prop_pack::{
    PackedModel, PropBatch, PropGroup, PropMesh, PropPack, PropPlace, PropScene,
};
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

/// The game files' prop loader: props and their textures come from one read of the map's BSP,
/// with each asked (model, skin) given the looks of the first instance placed with it.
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
        let placed = props
            .instances()
            .iter()
            .map(|i| ((i.model(), i.skin()), i.looks()));
        skins.looks = looks_for_batch(placed, &looks, batch);
        Ok(skins)
    }
}

// Core answers one look list per entry of its own batch; hand each asked (model, skin) the list
// of the first instance placed with it, empty when none is. One pass indexes the instances.
fn looks_for_batch<L: Clone>(
    placed: impl IntoIterator<Item = ((u32, u8), u32)>,
    looks: &[Vec<L>],
    batch: &[(u32, u8)],
) -> Vec<Vec<L>> {
    let mut first = HashMap::new();
    for (key, look) in placed {
        first.entry(key).or_insert(look);
    }
    batch
        .iter()
        .map(|key| {
            first
                .get(key)
                .and_then(|&look| looks.get(look as usize))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

/// The uploaded props: one vertex, index, instance and light buffer shared by every model,
/// plus the map's ambient, and what the draws need to walk them.
#[expect(dead_code, reason = "held for the prop draws, which do not exist yet")]
pub(crate) struct GpuProps {
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) instances: wgpu::Buffer,
    pub(crate) lights: wgpu::Buffer,
    pub(crate) ambient: wgpu::Buffer,
    pub(crate) models: Vec<Option<PackedModel>>,
    pub(crate) batches: Vec<PropBatch>,
    pub(crate) origins: Vec<[f32; 3]>,
    /// `PropPack::gpu_bytes` of what was uploaded.
    pub(crate) bytes: u64,
}

impl GpuProps {
    /// Uploads `pack`'s buffers; `None` when it has no batches to draw. The light buffer holds
    /// at least one entry, as a storage binding may not be empty.
    pub(crate) fn upload(device: &wgpu::Device, pack: PropPack) -> Option<Self> {
        if pack.batches.is_empty() {
            return None;
        }
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let mut lights: Vec<u8> = pack.lights.iter().flat_map(|l| l.to_ne_bytes()).collect();
        if lights.is_empty() {
            lights.extend_from_slice(&[0; 4]);
        }
        let ambient: Vec<u8> = pack
            .ambient
            .iter()
            .chain(&[0.])
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        Some(Self {
            vertices: buffer(
                "viewer prop vertices",
                &pack.vertex_bytes,
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                "viewer prop indices",
                &pack.index_bytes,
                wgpu::BufferUsages::INDEX,
            ),
            instances: buffer(
                "viewer prop instances",
                &pack.instance_bytes,
                wgpu::BufferUsages::VERTEX,
            ),
            lights: buffer("viewer prop lights", &lights, wgpu::BufferUsages::STORAGE),
            ambient: buffer("viewer prop ambient", &ambient, wgpu::BufferUsages::UNIFORM),
            bytes: pack.gpu_bytes(),
            models: pack.models,
            batches: pack.batches,
            origins: pack.origins,
        })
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
            // Anything but vertex lighting, including variants core adds later, is ambient.
            light: if let PropLight::Vertex { first } = i.light() {
                Some(first)
            } else {
                None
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

#[cfg(test)]
mod tests {
    use super::looks_for_batch;

    #[test]
    fn each_asked_entry_takes_the_first_placed_instances_looks() {
        let looks = vec![vec!['a'], vec!['b'], vec!['c']];
        let placed = [((1, 0), 2), ((0, 0), 0), ((1, 0), 1)];
        let batch = [(0, 0), (1, 0), (2, 0)];
        assert_eq!(
            looks_for_batch(placed, &looks, &batch),
            [vec!['a'], vec!['c'], vec![]]
        );
    }
}
