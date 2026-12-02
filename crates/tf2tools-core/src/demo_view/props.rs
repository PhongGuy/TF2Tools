//! A map's static props: each model loaded once as a rigid mesh, each placement an instance.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::map_textures::{TextureLimits, read_map};
use super::materials::{MaterialFs, map_fs};
use super::model_textures::GameMaterials;
use super::placement::{MapPlacement, PlacementError, StaticPlacement, read_placement};
use super::studio::{
    MAX_FILE_BYTES, MeshGroup, StudioMaterials, StudioProp, VhvLayout, load_prop_with,
};
use super::vhv::{Vhv, map_colours};
use crate::error::{MapPropsError, MapTexturesError};

#[path = "props_dynamic.rs"]
mod dynamic;
pub use dynamic::load_prop_models;

/// One model's LOD0 default-body mesh, rigid, and its materials.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PropModel {
    path: String,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u16>,
    groups: Vec<MeshGroup>,
    materials: StudioMaterials,
}

impl PropModel {
    fn from_studio(prop: StudioProp) -> PropModel {
        let mesh = prop.mesh;
        PropModel {
            path: prop.path,
            positions: mesh.positions,
            normals: mesh.normals,
            uvs: mesh.uvs,
            indices: mesh.indices,
            groups: mesh.groups,
            materials: prop.materials,
        }
    }

    /// The cleaned model path, `models/...mdl`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Vertex positions in model space.
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }

    /// Unit vertex normals, one per position.
    pub fn normals(&self) -> &[[f32; 3]] {
        &self.normals
    }

    /// Texture coordinates, one per position.
    pub fn uvs(&self) -> &[[f32; 2]] {
        &self.uvs
    }

    /// Triangle list indices into the vertices.
    pub fn indices(&self) -> &[u16] {
        &self.indices
    }

    /// Triangle runs keyed by skin reference slot.
    pub fn groups(&self) -> &[MeshGroup] {
        &self.groups
    }

    /// The model's skin families and texture names.
    pub fn materials(&self) -> &StudioMaterials {
        &self.materials
    }

    /// How many vertices the mesh holds.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Bytes the mesh takes on the GPU: 32 per vertex plus 2 per index.
    pub fn gpu_bytes(&self) -> u64 {
        self.positions.len() as u64 * 32 + self.indices.len() as u64 * 2
    }
}

/// How a placement is lit: from `MapProps::lights()[first..first + vertex_count]`, or by the
/// ambient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PropLight {
    /// Per-vertex light starting at `first` in `MapProps::lights`.
    Vertex {
        /// Index of the first vertex's colour.
        first: u32,
    },
    /// The map's ambient light.
    Ambient,
}

/// One drawn placement of a loaded model.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PropInstance {
    model: u32,
    origin: [f32; 3],
    angles: [f32; 3],
    skin: u8,
    looks: u32,
    light: PropLight,
    in_sky: bool,
}

impl PropInstance {
    /// Index into `MapProps::models`.
    pub fn model(&self) -> u32 {
        self.model
    }

    /// Where the prop stands, in world units.
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// Pitch, yaw and roll in degrees, as placed.
    pub fn angles(&self) -> [f32; 3] {
        self.angles
    }

    /// The skin index as placed; `looks()` carries the family actually drawn.
    pub fn skin(&self) -> u8 {
        self.skin
    }

    /// Its entry in `MapProps::texture_batch()`, and so in `ModelTextures::looks()`.
    pub fn looks(&self) -> u32 {
        self.looks
    }

    /// How it is lit.
    pub fn light(&self) -> PropLight {
        self.light
    }

    /// True when it stands in the 3D skybox.
    pub fn in_sky(&self) -> bool {
        self.in_sky
    }
}

/// A map's static props: the models, their placements and the light they carry.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapProps {
    models: Vec<PropModel>,
    instances: Vec<PropInstance>,
    batch: Vec<(u32, u8)>,
    lights: Vec<u32>,
    ambient: [f32; 3],
    missing_models: usize,
    vhv_rejected: usize,
    light_over_budget: usize,
}

impl MapProps {
    /// Most placed first, ties by first use.
    pub fn models(&self) -> &[PropModel] {
        &self.models
    }

    /// In sprp order.
    pub fn instances(&self) -> &[PropInstance] {
        &self.instances
    }

    /// Raw `.vhv` colours, B G R A bytes as a little-endian u32.
    pub fn lights(&self) -> &[u32] {
        &self.lights
    }

    /// The map's ambient as linear rgb.
    pub fn ambient(&self) -> [f32; 3] {
        self.ambient
    }

    /// Drawable placements left without an instance.
    pub fn missing_models(&self) -> usize {
        self.missing_models
    }

    /// `.vhv` files that exist but could not be used.
    pub fn vhv_rejected(&self) -> usize {
        self.vhv_rejected
    }

    /// Vertex-lit placements left on the ambient because a light budget ran out.
    pub fn light_over_budget(&self) -> usize {
        self.light_over_budget
    }

    /// One (materials, skin) per distinct model and skin, the skin clamped to the model's last
    /// family, in first-use order; pass it to `load_model_textures`.
    pub fn texture_batch(&self) -> Vec<(&StudioMaterials, u8)> {
        self.batch
            .iter()
            .map(|&(model, skin)| (self.models[model as usize].materials(), skin))
            .collect()
    }

    /// The prop texture budget: 48 MiB, starting at 1024 px compressed or 512 raw.
    pub fn texture_limits(compressed: bool) -> TextureLimits {
        TextureLimits::new(compressed)
            .with_budget(48 << 20)
            .with_max_side(if compressed { 1024 } else { 512 })
    }
}

/// The most placements a map's props count, and the most looks a demo's props may ask for.
pub const MAX_PROP_INSTANCES: usize = 16_384;

/// The load's caps and budgets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PropLimits {
    /// Ranked models past this many are missing.
    pub(crate) max_models: usize,
    /// Placements past this many in sprp order are missing and do not rank.
    pub(crate) max_instances: usize,
    /// GPU bytes plus light layout bytes the loaded models may hold.
    pub(crate) mesh_bytes: u64,
    /// Bytes of per-vertex light the placements may hold, 4 per vertex.
    pub(crate) light_bytes: u64,
    /// `.vhv` bytes read across the map, rejected files included.
    pub(crate) vhv_read_bytes: u64,
}

impl PropLimits {
    pub(crate) const DEFAULT: PropLimits = PropLimits {
        max_models: 512,
        max_instances: MAX_PROP_INSTANCES,
        mesh_bytes: 48 << 20,
        light_bytes: 16 << 20,
        vhv_read_bytes: 64 << 20,
    };
}

/// What a loaded model's `.vhv` files are checked and mapped against.
struct LightSource {
    checksum: u32,
    layout: Option<VhvLayout>,
}

/// Every static prop of `map` (BSP bytes, pakfile, `.vhv` files) with models read from its
/// pakfile, content folder and the game VPKs under `tf_dir`. Blocking. A model or `.vhv` that
/// fails is counted, never an error; `MapUnreadable` when the map cannot be read, `Cancelled`
/// when `cancel` is set before the load, between models, or while placements are being lit.
pub fn load_map_props(
    tf_dir: &Path,
    map: &Path,
    hdr: bool,
    cancel: &AtomicBool,
) -> Result<MapProps, MapPropsError> {
    load_map_props_and_materials(tf_dir, map, hdr, cancel).map(|(props, _)| props)
}

/// `load_map_props`, also handing back the search path its models were read through (the
/// map's pakfile, its content folder, the game VPKs), so the props' textures load without
/// reading the map again. Same errors as `load_map_props`. Unlike `GameMaterials::open_map`, an
/// empty search path (no pakfile, no VPKs) is not `NoInstall`: its texture loads miss every slot.
pub fn load_map_props_and_materials(
    tf_dir: &Path,
    map: &Path,
    hdr: bool,
    cancel: &AtomicBool,
) -> Result<(MapProps, GameMaterials), MapPropsError> {
    load_map_props_with(tf_dir, map, hdr, cancel, PropLimits::DEFAULT)
        .map(|(props, fs)| (props, GameMaterials::from_fs(fs)))
}

pub(crate) fn load_map_props_with(
    tf_dir: &Path,
    map: &Path,
    hdr: bool,
    cancel: &AtomicBool,
    limits: PropLimits,
) -> Result<(MapProps, MaterialFs), MapPropsError> {
    let (placement, mut fs) = open_map(tf_dir, map, cancel)?;

    // Only the first `max_instances` placements count. Rank their distinct models by how often
    // they are placed, ties to the one placed first, so the caps drop the least-used models.
    let counted = &placement.statics[..placement.statics.len().min(limits.max_instances)];
    let mut ranked: Vec<(&str, usize, usize)> = Vec::new();
    let mut slot: HashMap<&str, usize> = HashMap::new();
    for (i, prop) in counted.iter().enumerate() {
        let at = *slot.entry(prop.model.as_str()).or_insert_with(|| {
            ranked.push((prop.model.as_str(), 0, i));
            ranked.len() - 1
        });
        ranked[at].1 += 1;
    }
    ranked.sort_by_key(|&(_, count, first)| (std::cmp::Reverse(count), first));
    ranked.truncate(limits.max_models);

    let ranked: Vec<&str> = ranked.into_iter().map(|(path, _, _)| path).collect();
    let Loaded {
        models,
        sources,
        slots,
    } = load_models(&ranked, &mut fs, limits, cancel)?;

    let mut batch = LookBatch::default();
    let (placed, mut instances): (Vec<&StaticPlacement>, Vec<PropInstance>) = counted
        .iter()
        .filter_map(|prop| {
            let model = *slots.get(prop.model.as_str())?;
            let looks = batch.look(&models, model, prop.skin);
            let instance = PropInstance {
                model,
                origin: prop.origin,
                angles: prop.angles,
                skin: prop.skin,
                looks,
                light: PropLight::Ambient,
                in_sky: prop.in_sky,
            };
            Some((prop, instance))
        })
        .unzip();
    let read = &mut |name: &str| fs.read_capped(name, MAX_FILE_BYTES);
    let lit = light_instances(
        &placed,
        &mut instances,
        &models,
        &sources,
        hdr,
        limits,
        cancel,
        read,
    )?;
    let props = MapProps {
        models,
        missing_models: placement.statics.len() - instances.len(),
        instances,
        batch: batch.entries,
        lights: lit.lights,
        ambient: placement.ambient(hdr),
        vhv_rejected: lit.vhv_rejected,
        light_over_budget: lit.light_over_budget,
    };
    Ok((props, fs))
}

/// Reads `map` and its prop placements and opens the search path its models are read through.
/// `cancel` is checked once the map is read, before the search path opens.
fn open_map(
    tf_dir: &Path,
    map: &Path,
    cancel: &AtomicBool,
) -> Result<(MapPlacement, MaterialFs), MapPropsError> {
    let bsp = read_map(map).map_err(|e| match e {
        MapTexturesError::MapUnreadable(s) => MapPropsError::MapUnreadable(s),
        MapTexturesError::Cancelled => MapPropsError::Cancelled,
    })?;
    let placement = read_placement(&bsp).map_err(|e| match e {
        PlacementError::Unreadable(s) => MapPropsError::MapUnreadable(s),
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(MapPropsError::Cancelled);
    }
    Ok((placement, map_fs(tf_dir, map, &bsp)))
}

/// The models a load kept, each one's light source, and each one's slot by path.
struct Loaded<'a> {
    models: Vec<PropModel>,
    sources: Vec<LightSource>,
    slots: HashMap<&'a str, u32>,
}

/// Loads `ranked` in order through `fs`, checking `cancel` before each model. A model that fails
/// is skipped; the mesh budget keeps the longest prefix that fits, so the first model past it
/// ends the load.
fn load_models<'a>(
    ranked: &[&'a str],
    fs: &mut MaterialFs,
    limits: PropLimits,
    cancel: &AtomicBool,
) -> Result<Loaded<'a>, MapPropsError> {
    let mut charged = 0u64;
    let mut kept = Loaded {
        models: Vec::new(),
        sources: Vec::new(),
        slots: HashMap::new(),
    };
    for &path in ranked {
        if cancel.load(Ordering::Relaxed) {
            return Err(MapPropsError::Cancelled);
        }
        let read = &mut |name: &str| Ok(fs.read_capped(name, MAX_FILE_BYTES));
        let Ok(mut prop) = load_prop_with(path, read) else {
            continue;
        };
        let source = LightSource {
            checksum: prop.checksum,
            layout: prop.layout.take(),
        };
        let model = PropModel::from_studio(prop);
        charged += model.gpu_bytes() + source.layout.as_ref().map_or(0, VhvLayout::bytes);
        if charged > limits.mesh_bytes {
            break;
        }
        kept.slots.insert(path, kept.models.len() as u32);
        kept.sources.push(source);
        kept.models.push(model);
    }
    Ok(kept)
}

/// The texture batch: each distinct (model, drawable skin) one entry, numbered by first use.
#[derive(Default)]
struct LookBatch {
    entries: Vec<(u32, u8)>,
    numbered: HashMap<(u32, u8), u32>,
}

impl LookBatch {
    /// The entry `model` drawn with `skin` names; a skin past the model's families draws its
    /// last one, as the engine does.
    fn look(&mut self, models: &[PropModel], model: u32, skin: u8) -> u32 {
        let families = models[model as usize].materials().family_count();
        let skin = usize::from(skin).min(families.saturating_sub(1)) as u8;
        *self.numbered.entry((model, skin)).or_insert_with(|| {
            self.entries.push((model, skin));
            self.entries.len() as u32 - 1
        })
    }
}

/// The per-vertex light of every instance and what could not be lit.
struct Lit {
    lights: Vec<u32>,
    vhv_rejected: usize,
    light_over_budget: usize,
}

/// Lights each instance (paired with its placement) from its placement's `.vhv` for the mode,
/// read through `read`. Once the light budget or the read cap is spent, every later vertex-lit
/// placement stays on the ambient unread and is counted; `cancel` is checked per instance.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site; the inputs are the load's own locals"
)]
fn light_instances(
    placed: &[&StaticPlacement],
    instances: &mut [PropInstance],
    models: &[PropModel],
    sources: &[LightSource],
    hdr: bool,
    limits: PropLimits,
    cancel: &AtomicBool,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Lit, MapPropsError> {
    let mut lit = Lit {
        lights: Vec::new(),
        vhv_rejected: 0,
        light_over_budget: 0,
    };
    let mut read_bytes = 0u64;
    let mut spent = false;
    for (prop, instance) in placed.iter().zip(instances) {
        if cancel.load(Ordering::Relaxed) {
            return Err(MapPropsError::Cancelled);
        }
        if !prop.vertex_lit {
            continue;
        }
        if spent || read_bytes >= limits.vhv_read_bytes {
            lit.light_over_budget += 1;
            continue;
        }
        let name = if hdr {
            format!("sp_hdr_{}.vhv", prop.index)
        } else {
            format!("sp_{}.vhv", prop.index)
        };
        let Some(bytes) = read(&name) else {
            continue;
        };
        read_bytes += bytes.len() as u64;

        // The file must match the model's build and pair with its strip groups before its
        // colours can be placed on the LOD0 vertices.
        let at = instance.model as usize;
        let (Some(model), Some(source)) = (models.get(at), sources.get(at)) else {
            continue;
        };
        let vertex_count = model.vertex_count();
        let colours = source.layout.as_ref().and_then(|layout| {
            let vhv = Vhv::parse(&bytes, source.checksum).ok()?;
            map_colours(&vhv, &layout.groups, &layout.lod0, vertex_count)
        });
        let Some(colours) = colours else {
            lit.vhv_rejected += 1;
            continue;
        };
        if 4 * (lit.lights.len() + vertex_count) as u64 > limits.light_bytes {
            spent = true;
            lit.light_over_budget += 1;
            continue;
        }
        instance.light = PropLight::Vertex {
            first: lit.lights.len() as u32,
        };
        lit.lights.extend(colours);
    }
    Ok(lit)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::demo_view::model_textures::{GameMaterials, load_model_textures};
    use crate::demo_view::placement::DEFAULT_AMBIENT;
    use crate::demo_view::studio::fixture::{
        BoneSpec, GroupSpec, MdlSpec, MeshSpec, VertSpec, vtx_bytes, vvd_bytes,
    };
    use crate::demo_view::test_support::{BspOptions, PropSpec, RED_565, bsp, dxt1_vtf, vhv_bytes};
    use crate::error::ModelTexturesError;

    const A: [u8; 4] = [10, 20, 30, 255];
    const B: [u8; 4] = [40, 50, 60, 255];
    const C: [u8; 4] = [70, 80, 90, 255];

    fn raw(c: [u8; 4]) -> u32 {
        u32::from_le_bytes(c)
    }

    fn vhv(checksum: u32, records: &[(u32, Vec<[u8; 4]>)]) -> Vec<u8> {
        vhv_bytes(2, checksum, 4, records)
    }

    fn lights(props: &MapProps) -> Vec<PropLight> {
        props.instances().iter().map(|i| i.light()).collect()
    }

    fn seq(n: u16) -> Vec<u16> {
        (0..n).collect()
    }

    /// A one-bone model at `stem` (no extension) whose one mesh has `order.len()` vertices on
    /// texture "crate" in `models/props/`, with two skin families; its one strip group's hardware
    /// vertex k names mesh vertex `order[k]`, drawn as triangles 0 1 2, 3 4 5, ...
    fn model_files(stem: &str, checksum: i32, order: &[u16]) -> Vec<(String, Vec<u8>)> {
        let n = order.len();
        let mdl = MdlSpec {
            checksum,
            bones: vec![BoneSpec::new("root", -1, [0.; 3])],
            textures: vec!["crate"],
            skin0: vec![0],
            more_skins: vec![vec![0]],
            cd_dirs: vec!["models/props/"],
            parts: vec![vec![(
                0,
                vec![MeshSpec {
                    material: 0,
                    vertex_offset: 0,
                    vertex_count: n as i32,
                    material_type: 0,
                }],
            )]],
            ..MdlSpec::new()
        };
        let verts: Vec<VertSpec> = (0..n).map(|i| VertSpec::at(i as f32)).collect();
        let vtx = vtx_bytes(
            checksum,
            &[Some(vec![vec![GroupSpec::list(
                order.to_vec(),
                seq(n as u16),
            )]])],
        );
        vec![
            (format!("{stem}.mdl"), mdl.bytes()),
            (
                format!("{stem}.vvd"),
                vvd_bytes(checksum, n as i32, &verts, &[]),
            ),
            (format!("{stem}.dx90.vtx"), vtx),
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

    /// Writes `<tmp>/tf/maps/props.bsp` holding `props` and `pak` as its pakfile; returns
    /// (tf_dir, map).
    fn write_map(
        tmp: &Path,
        props: Vec<PropSpec>,
        pak: &[(String, Vec<u8>)],
    ) -> (PathBuf, PathBuf) {
        let tf = tmp.join("tf");
        let map = tf.join("maps/props.bsp");
        std::fs::create_dir_all(map.parent().unwrap()).unwrap();
        let bytes = bsp(&BspOptions {
            props,
            pakfile: Some(zip_of(pak)),
            ..BspOptions::default()
        });
        std::fs::write(&map, bytes).unwrap();
        (tf, map)
    }

    fn load(tf: &Path, map: &Path, hdr: bool, limits: PropLimits) -> MapProps {
        load_map_props_with(tf, map, hdr, &AtomicBool::new(false), limits)
            .unwrap()
            .0
    }

    fn paths(props: &MapProps) -> Vec<&str> {
        props.models().iter().map(PropModel::path).collect()
    }

    fn used(props: &MapProps) -> Vec<&str> {
        props
            .instances()
            .iter()
            .map(|i| props.models()[i.model() as usize].path())
            .collect()
    }

    #[test]
    fn caps_and_the_mesh_budget_drop_the_least_placed_models_first() {
        let tmp = tempfile::tempdir().unwrap();
        // Charged bytes (GPU plus layout, 4 per LOD0 hardware vertex and 20 per strip group):
        // a: 3 placements, 6 vertices, 204 + 44 = 248; b: 2, 9, 306 + 56 = 362; c: 1, 3, 102 + 32 = 134.
        let mut pak = model_files("models/a", 1, &seq(6));
        pak.extend(model_files("models/b", 2, &seq(9)));
        pak.extend(model_files("models/c", 3, &seq(3)));
        let order = [
            "models/c.mdl",
            "models/b.mdl",
            "models/a.mdl",
            "models/b.mdl",
            "models/a.mdl",
            "models/a.mdl",
        ];
        let props = order.iter().map(|&m| PropSpec::at(m, [0.; 3])).collect();
        let (tf, map) = write_map(tmp.path(), props, &pak);

        let all = load(&tf, &map, false, PropLimits::DEFAULT);
        assert_eq!(
            paths(&all),
            ["models/a.mdl", "models/b.mdl", "models/c.mdl"]
        );
        assert_eq!((all.instances().len(), all.missing_models()), (6, 0));

        let two = load(
            &tf,
            &map,
            false,
            PropLimits {
                max_models: 2,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(paths(&two), ["models/a.mdl", "models/b.mdl"]);
        assert_eq!((two.instances().len(), two.missing_models()), (5, 1));

        // b would pass 400 bytes, so b and every model after it (c, though it fits) are dropped.
        let budget = load(
            &tf,
            &map,
            false,
            PropLimits {
                mesh_bytes: 400,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(paths(&budget), ["models/a.mdl"]);
        assert_eq!((budget.instances().len(), budget.missing_models()), (3, 3));

        // a's mesh alone (204) fits 247 but its layout does not, so nothing loads.
        let layout = load(
            &tf,
            &map,
            false,
            PropLimits {
                mesh_bytes: 247,
                ..PropLimits::DEFAULT
            },
        );
        assert!(paths(&layout).is_empty());
        assert_eq!((layout.instances().len(), layout.missing_models()), (0, 6));
        // Exactly a's charge fits.
        let exact = load(
            &tf,
            &map,
            false,
            PropLimits {
                mesh_bytes: 248,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(paths(&exact), ["models/a.mdl"]);

        // Only the first four placements count (c, b, a, b), so b ranks first, then c before a.
        let four = load(
            &tf,
            &map,
            false,
            PropLimits {
                max_instances: 4,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(
            paths(&four),
            ["models/b.mdl", "models/c.mdl", "models/a.mdl"]
        );
        assert_eq!((four.instances().len(), four.missing_models()), (4, 2));
    }

    #[test]
    fn each_model_loads_once_and_each_placement_becomes_an_instance() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/props/a", 7, &seq(3));
        pak.extend(model_files("models/props/b", 8, &seq(6)));
        let mut hidden = PropSpec::at("models/props/b.mdl", [0.; 3]);
        hidden.flags = 0x4;
        let mut b = PropSpec::at("models/props/b.mdl", [4., 5., 6.]);
        b.angles = [0., 90., 0.];
        b.skin = 1;
        let props = vec![
            PropSpec::at("models/props/a.mdl", [1., 2., 3.]),
            hidden,
            b,
            PropSpec::at("models/props/gone.mdl", [0.; 3]),
            PropSpec::at("models/props/a.mdl", [7., 8., 9.]),
        ];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let got = load_map_props(&tf, &map, false, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            paths(&got),
            ["models/props/a.mdl", "models/props/b.mdl"],
            "most placed first"
        );
        assert_eq!(
            used(&got),
            [
                "models/props/a.mdl",
                "models/props/b.mdl",
                "models/props/a.mdl"
            ]
        );
        let placed = got.instances()[1];
        assert_eq!(
            (
                placed.origin(),
                placed.angles(),
                placed.skin(),
                placed.in_sky()
            ),
            ([4., 5., 6.], [0., 90., 0.], 1, false)
        );
        assert_eq!(got.instances()[2].origin(), [7., 8., 9.]);
        assert!(
            got.instances()
                .iter()
                .all(|i| i.light() == PropLight::Ambient)
        );
        assert_eq!(
            (
                got.missing_models(),
                got.vhv_rejected(),
                got.light_over_budget()
            ),
            (1, 0, 0)
        );
        assert_eq!(got.ambient(), DEFAULT_AMBIENT);
        assert!(got.lights().is_empty());
        let a = &got.models()[0];
        assert_eq!(a.vertex_count(), 3);
        assert_eq!(a.indices(), [0, 1, 2]);
        assert_eq!(
            (a.positions()[2], a.uvs()[1], a.normals()[0]),
            ([2., 0., 0.], [1., 0.], [0., 0., 1.])
        );
        let groups: Vec<(usize, usize, usize)> = a
            .groups()
            .iter()
            .map(|g| (g.material(), g.first(), g.count()))
            .collect();
        assert_eq!(groups, [(0, 0, 3)]);
        assert_eq!(a.materials().names(), ["crate".to_owned()]);
        assert_eq!(a.materials().cd_dirs(), ["models/props/".to_owned()]);
        assert!(a.materials().used(0));
        assert_eq!(a.gpu_bytes(), 3 * 32 + 3 * 2);
        assert_eq!(got.models()[1].gpu_bytes(), 6 * 32 + 6 * 2);
    }

    #[test]
    fn a_broken_model_is_missing_and_a_bad_map_or_a_cancel_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/a", 1, &seq(3));
        let mut broken = model_files("models/bad", 2, &seq(3));
        broken[2].1.truncate(20);
        pak.extend(broken);
        let props = vec![
            PropSpec::at("models/a.mdl", [0.; 3]),
            PropSpec::at("models/bad.mdl", [0.; 3]),
        ];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let got = load_map_props(&tf, &map, false, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            (paths(&got), got.missing_models()),
            (vec!["models/a.mdl"], 1)
        );
        assert!(matches!(
            load_map_props(&tf, &map, false, &AtomicBool::new(true)),
            Err(MapPropsError::Cancelled)
        ));
        let junk = tf.join("maps/junk.bsp");
        std::fs::write(&junk, b"not a map").unwrap();
        assert!(matches!(
            load_map_props(&tf, &junk, false, &AtomicBool::new(false)),
            Err(MapPropsError::MapUnreadable(_))
        ));
        assert!(matches!(
            load_map_props(
                &tf,
                &tf.join("maps/none.bsp"),
                false,
                &AtomicBool::new(false)
            ),
            Err(MapPropsError::MapUnreadable(_))
        ));
    }

    #[test]
    fn vertex_light_follows_the_strip_group_vertex_order() {
        let tmp = tempfile::tempdir().unwrap();
        // Hardware vertex k names mesh vertex [2, 0, 1][k], so colour k lands there.
        let mut pak = model_files("models/a", 7, &[2, 0, 1]);
        pak.push(("sp_0.vhv".into(), vhv(7, &[(0, vec![A, B, C])])));
        pak.push(("sp_2.vhv".into(), vhv(9, &[(0, vec![A, B, C])])));
        pak.push((
            "sp_3.vhv".into(),
            vhv(7, &[(0, vec![A, B, C]), (0, vec![A])]),
        ));
        pak.push(("sp_4.vhv".into(), vhv(7, &[(0, vec![A, B, C])])));
        let mut unlit = PropSpec::at("models/a.mdl", [0.; 3]);
        unlit.flags = 0x40;
        let mut props: Vec<PropSpec> = (0..4)
            .map(|_| PropSpec::at("models/a.mdl", [0.; 3]))
            .collect();
        props.push(unlit);
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let got = load(&tf, &map, false, PropLimits::DEFAULT);
        assert_eq!(
            lights(&got),
            [
                PropLight::Vertex { first: 0 },
                PropLight::Ambient,
                PropLight::Ambient,
                PropLight::Ambient,
                PropLight::Ambient
            ],
            "lit, no file, wrong checksum, a record too many, unlit by flag"
        );
        assert_eq!(got.lights(), [raw(B), raw(C), raw(A)]);
        assert_eq!((got.vhv_rejected(), got.light_over_budget()), (2, 0));
    }

    #[test]
    fn a_light_file_is_named_by_its_sprp_index_not_its_instance_position() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/a", 7, &seq(3));
        pak.push(("sp_0.vhv".into(), vhv(7, &[(0, vec![A, A, A])])));
        pak.push(("sp_1.vhv".into(), vhv(7, &[(0, vec![B, B, B])])));
        // Placement 0's model is missing, so instance 0 is placement 1 and must read sp_1.
        let props = vec![
            PropSpec::at("models/missing.mdl", [0.; 3]),
            PropSpec::at("models/a.mdl", [0.; 3]),
        ];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let got = load(&tf, &map, false, PropLimits::DEFAULT);
        assert_eq!(lights(&got), [PropLight::Vertex { first: 0 }]);
        assert_eq!(got.lights(), [raw(B), raw(B), raw(B)]);
        assert_eq!(got.missing_models(), 1);
    }

    #[test]
    fn hdr_reads_only_the_hdr_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/a", 7, &seq(3));
        pak.push(("sp_0.vhv".into(), vhv(7, &[(0, vec![A, A, A])])));
        pak.push(("sp_hdr_0.vhv".into(), vhv(7, &[(0, vec![B, B, B])])));
        pak.push(("sp_1.vhv".into(), vhv(7, &[(0, vec![C, C, C])])));
        let props = vec![
            PropSpec::at("models/a.mdl", [0.; 3]),
            PropSpec::at("models/a.mdl", [0.; 3]),
        ];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let ldr = load(&tf, &map, false, PropLimits::DEFAULT);
        assert_eq!(
            lights(&ldr),
            [
                PropLight::Vertex { first: 0 },
                PropLight::Vertex { first: 3 }
            ]
        );
        assert_eq!(
            ldr.lights(),
            [raw(A), raw(A), raw(A), raw(C), raw(C), raw(C)]
        );
        let hdr = load(&tf, &map, true, PropLimits::DEFAULT);
        assert_eq!(
            lights(&hdr),
            [PropLight::Vertex { first: 0 }, PropLight::Ambient]
        );
        assert_eq!(hdr.lights(), [raw(B), raw(B), raw(B)]);
        assert_eq!(hdr.vhv_rejected(), 0);
    }

    #[test]
    fn past_the_light_budget_the_rest_are_ambient_and_counted() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/a", 7, &seq(3));
        pak.push(("sp_0.vhv".into(), vhv(7, &[(0, vec![A, A, A])])));
        pak.push(("sp_1.vhv".into(), vhv(7, &[(0, vec![B, B, B])])));
        let mut unlit = PropSpec::at("models/a.mdl", [0.; 3]);
        unlit.flags = 0x40;
        let mut props: Vec<PropSpec> = (0..3)
            .map(|_| PropSpec::at("models/a.mdl", [0.; 3]))
            .collect();
        props.push(unlit);
        let (tf, map) = write_map(tmp.path(), props, &pak);
        // 12 bytes hold one instance's three colours.
        let got = load(
            &tf,
            &map,
            false,
            PropLimits {
                light_bytes: 12,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(
            lights(&got),
            [
                PropLight::Vertex { first: 0 },
                PropLight::Ambient,
                PropLight::Ambient,
                PropLight::Ambient
            ]
        );
        assert_eq!(got.lights(), [raw(A), raw(A), raw(A)]);
        // Placements 1 and 2 are counted (2 has no file but is never read); 3 is unlit by flag.
        assert_eq!((got.light_over_budget(), got.vhv_rejected()), (2, 0));
    }

    #[test]
    fn rejected_files_count_toward_the_read_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/a", 7, &seq(3));
        let wrong = vhv(9, &[(0, vec![A, A, A])]);
        let cap = wrong.len() as u64;
        pak.push(("sp_0.vhv".into(), wrong));
        pak.push(("sp_1.vhv".into(), vhv(7, &[(0, vec![B, B, B])])));
        let props = vec![
            PropSpec::at("models/a.mdl", [0.; 3]),
            PropSpec::at("models/a.mdl", [0.; 3]),
        ];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        // The rejected file spends the whole read cap, so placement 1 is never read.
        let got = load(
            &tf,
            &map,
            false,
            PropLimits {
                vhv_read_bytes: cap,
                ..PropLimits::DEFAULT
            },
        );
        assert_eq!(lights(&got), [PropLight::Ambient, PropLight::Ambient]);
        assert_eq!((got.vhv_rejected(), got.light_over_budget()), (1, 1));
        let free = load(&tf, &map, false, PropLimits::DEFAULT);
        assert_eq!(
            lights(&free),
            [PropLight::Ambient, PropLight::Vertex { first: 0 }]
        );
    }

    #[test]
    fn a_cancel_while_lighting_stops_before_the_next_instance() {
        let placed: Vec<StaticPlacement> = (0..2)
            .map(|index| StaticPlacement {
                index,
                model: "models/a.mdl".into(),
                origin: [0.; 3],
                angles: [0.; 3],
                skin: 0,
                in_sky: false,
                vertex_lit: true,
            })
            .collect();
        let placed: Vec<&StaticPlacement> = placed.iter().collect();
        let mut instances = vec![
            PropInstance {
                model: 0,
                origin: [0.; 3],
                angles: [0.; 3],
                skin: 0,
                looks: 0,
                light: PropLight::Ambient,
                in_sky: false,
            };
            2
        ];
        let model = PropModel {
            path: "models/a.mdl".into(),
            positions: vec![[0.; 3]; 3],
            normals: vec![[0.; 3]; 3],
            uvs: vec![[0.; 2]; 3],
            indices: vec![0, 1, 2],
            groups: Vec::new(),
            materials: StudioMaterials::new(Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        };
        let sources = [LightSource {
            checksum: 7,
            layout: None,
        }];
        // The first read sets the flag, as a cancel arriving mid-lighting would.
        let cancel = AtomicBool::new(false);
        let mut reads = Vec::new();
        let read = &mut |name: &str| {
            reads.push(name.to_owned());
            cancel.store(true, Ordering::Relaxed);
            Some(vhv(7, &[(0, vec![A, A, A])]))
        };
        let got = light_instances(
            &placed,
            &mut instances,
            &[model],
            &sources,
            false,
            PropLimits::DEFAULT,
            &cancel,
            read,
        );
        assert!(matches!(got, Err(MapPropsError::Cancelled)));
        assert_eq!(reads, ["sp_0.vhv"]);
    }

    #[test]
    fn prop_textures_load_through_the_maps_pakfile() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/props/a", 7, &seq(3));
        pak.push((
            "materials/models/props/crate.vmt".into(),
            b"VertexLitGeneric { $basetexture models/props/crate }".to_vec(),
        ));
        pak.push((
            "materials/models/props/crate.vtf".into(),
            dxt1_vtf(4, 4, &[RED_565]),
        ));
        let props: Vec<PropSpec> = [0, 1, 0, 8]
            .into_iter()
            .map(|skin| {
                let mut p = PropSpec::at("models/props/a.mdl", [0.; 3]);
                p.skin = skin;
                p
            })
            .collect();
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let got = load_map_props(&tf, &map, false, &AtomicBool::new(false)).unwrap();
        let looks: Vec<u32> = got.instances().iter().map(PropInstance::looks).collect();
        assert_eq!(looks, [0, 1, 0, 1], "skin 8 takes the last of two families");
        assert_eq!(got.instances()[3].skin(), 8);
        let batch = got.texture_batch();
        assert_eq!(
            batch.iter().map(|(_, skin)| *skin).collect::<Vec<_>>(),
            [0, 1]
        );
        let mut src = GameMaterials::open_map(&tf, &map).unwrap();
        let textures = load_model_textures(
            &mut src,
            &batch,
            MapProps::texture_limits(true),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((textures.textures().len(), textures.misses()), (1, 0));
        assert_eq!(textures.looks().len(), 2);
        for entry in textures.looks() {
            assert_eq!(entry[0].texture(), Some(0));
        }
    }

    #[test]
    fn texture_limits_start_at_1024_compressed_and_512_raw_within_48_mib() {
        let bc = MapProps::texture_limits(true);
        let raw = MapProps::texture_limits(false);
        assert_eq!(
            (bc.max_side(), bc.budget_bytes(), bc.compressed()),
            (1024, 48 << 20, true)
        );
        assert_eq!(
            (raw.max_side(), raw.budget_bytes(), raw.compressed()),
            (512, 48 << 20, false)
        );
    }

    #[test]
    fn a_map_source_with_nothing_to_read_is_no_install() {
        let tmp = tempfile::tempdir().unwrap();
        let tf = tmp.path().join("tf");
        std::fs::create_dir_all(tf.join("maps")).unwrap();
        assert!(matches!(
            GameMaterials::open_map(&tf, &tf.join("maps/none.bsp")),
            Err(ModelTexturesError::NoInstall)
        ));
    }

    #[test]
    fn the_props_materials_load_their_textures_without_reading_the_map_again() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pak = model_files("models/props/a", 7, &seq(3));
        pak.push((
            "materials/models/props/crate.vmt".into(),
            b"VertexLitGeneric { $basetexture models/props/crate }".to_vec(),
        ));
        pak.push((
            "materials/models/props/crate.vtf".into(),
            dxt1_vtf(4, 4, &[RED_565]),
        ));
        let props = vec![PropSpec::at("models/props/a.mdl", [0.; 3])];
        let (tf, map) = write_map(tmp.path(), props, &pak);
        let (got, mut src) =
            load_map_props_and_materials(&tf, &map, false, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            got,
            load_map_props(&tf, &map, false, &AtomicBool::new(false)).unwrap()
        );
        // With the map gone, only the pakfile the props load already read can answer.
        std::fs::remove_file(&map).unwrap();
        let textures = load_model_textures(
            &mut src,
            &got.texture_batch(),
            MapProps::texture_limits(true),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((textures.textures().len(), textures.misses()), (1, 0));
        assert_eq!(textures.looks()[0][0].texture(), Some(0));
    }

    #[test]
    fn a_map_with_no_pakfile_and_no_game_files_still_hands_back_its_materials() {
        let tmp = tempfile::tempdir().unwrap();
        let (tf, map) = write_map(tmp.path(), Vec::new(), &[]);
        let (got, _src) =
            load_map_props_and_materials(&tf, &map, false, &AtomicBool::new(false)).unwrap();
        assert!(got.models().is_empty());
    }
}
