//! Where the demo viewer's props come from: a source per map that reads the map's props, or the
//! demo's own, and then their textures, so tests can stand in for the game files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{
    GameMaterials, MAX_PROP_INSTANCES, MapMesh, MapProps, PropLight, TextureLimits,
    load_map_props_and_materials, load_model_textures, load_prop_models,
};

use wgpu::util::DeviceExt as _;

use super::gpu_texture;
use super::map_draw::{WORLD_SHADE, distance2, panicked};
use super::math::dynamic_slots;
use super::prop_pack::{
    NO_LIGHT, PROP_INSTANCE_BYTES, PROP_VERTEX_BYTES, PackedModel, PropBatch, PropGroup, PropMesh,
    PropPack, PropPlace, PropScene,
};
use super::renderer::{COLOR_FORMAT, Command, DEPTH_FORMAT};
use super::skin_draw::{
    KIND_ALPHA_TEST, KIND_FLAT, KIND_TRANSLUCENT, ModelSkins, SkinLook, surface_kind,
};

/// One map's props and their textures; `textures` follows a successful `props`.
pub trait PropSource: Send {
    fn props(&mut self, mesh: &MapMesh, cancel: &AtomicBool) -> Result<PropScene, String>;
    /// The demo's own props: one instance per asked (model path, skin), for `textures` to follow.
    fn dynamic(
        &mut self,
        _mesh: &MapMesh,
        _looks: &[(String, u8)],
        _cancel: &AtomicBool,
    ) -> Result<PropScene, String> {
        Err("no dynamic props".into())
    }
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

    // The models come without a search path, so the map is opened again for their materials.
    // Without one the scene still draws, flat, as `textures` then has nothing loaded.
    fn dynamic(
        &mut self,
        mesh: &MapMesh,
        looks: &[(String, u8)],
        cancel: &AtomicBool,
    ) -> Result<PropScene, String> {
        let props = load_prop_models(&self.tf_dir, &self.map, mesh.hdr_lighting(), looks, cancel)
            .map_err(|e| e.to_string())?;
        let scene = scene_of(&props);
        match GameMaterials::open_map(&self.tf_dir, &self.map) {
            Ok(materials) => self.loaded = Some((props, materials)),
            Err(error) => tracing::warn!(%error, "the demo's props draw without textures"),
        }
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

/// A finished dynamic load: the pack, each tracks model's pack slot, and the textures' answer.
pub(crate) type DynamicResult =
    Result<(PropPack, Vec<Option<u32>>, Result<ModelSkins, String>), String>;

// The demo's prop models and the (model, skin) looks it shows.
type DemoLooks = (Arc<[String]>, Arc<[(u32, u8)]>);

// The files a scene's dynamic props read from, and how far their textures may go.
struct DynamicFiles {
    tf_dir: PathBuf,
    map: PathBuf,
    mesh: Arc<MapMesh>,
    limits: TextureLimits,
}

/// The demo's own props, loaded once both the scene's map files and the demo's looks are in.
/// Each load runs on its own thread and loops back one `DynamicPropsDone` tagged with its
/// generation, so an answer a newer scene or load has overtaken is dropped.
pub(crate) struct DynamicLoads {
    props: PropLoader,
    loopback: mpsc::Sender<Command>,
    looks: Option<DemoLooks>,
    files: Option<DynamicFiles>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    started: u32,
}

impl DynamicLoads {
    pub(crate) fn new(props: PropLoader, loopback: mpsc::Sender<Command>) -> Self {
        Self {
            props,
            loopback,
            looks: None,
            files: None,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            started: 0,
        }
    }

    /// Makes the load in flight stale and tells its source to stop early.
    pub(crate) fn forget(&mut self) {
        self.generation += 1;
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// A new scene: the load in flight, the looks and the map files all belonged to the old one.
    pub(crate) fn clear(&mut self) {
        self.forget();
        self.looks = None;
        self.files = None;
    }

    /// New map files are coming: the load in flight and the old files go, the looks stay.
    pub(crate) fn forget_files(&mut self) {
        self.forget();
        self.files = None;
    }

    /// Holds the demo's looks, starting a load when the map files are already in.
    pub(crate) fn set_looks(&mut self, models: Arc<[String]>, looks: Arc<[(u32, u8)]>) {
        self.looks = Some((models, looks));
        self.start();
    }

    /// Holds the scene's map files, starting a load when the looks are already in.
    pub(crate) fn set_files(
        &mut self,
        (tf_dir, map): (PathBuf, PathBuf),
        mesh: Arc<MapMesh>,
        limits: TextureLimits,
    ) {
        self.files = Some(DynamicFiles {
            tf_dir,
            map,
            mesh,
            limits,
        });
        self.start();
    }

    /// Whether an answer from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    /// How many loads this has started.
    pub(crate) fn started(&self) -> u32 {
        self.started
    }

    // Loads the held looks from the held files on a `viewer-dynamic-props` thread, forgetting
    // any older load. A cancelled load sends nothing; a missing thread fails at once.
    fn start(&mut self) {
        let (Some((models, looks)), Some(files)) = (&self.looks, &self.files) else {
            return;
        };
        let (models, looks) = (Arc::clone(models), Arc::clone(looks));
        let (tf_dir, map) = (files.tf_dir.clone(), files.map.clone());
        let (mesh, limits) = (Arc::clone(&files.mesh), files.limits);
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        self.started += 1;
        let generation = self.generation;
        let props = Arc::clone(&self.props);
        let loopback = self.loopback.clone();
        let spawned = std::thread::Builder::new()
            .name("viewer-dynamic-props".into())
            .spawn(move || {
                let read = DynamicRead {
                    files: (&tf_dir, &map),
                    mesh: &mesh,
                    limits,
                    cancel: &cancel,
                };
                let result =
                    crate::crash::catching(|| load_dynamic(&props, &read, &models, &looks))
                        .unwrap_or_else(panicked);
                if !cancel.load(Ordering::Relaxed) {
                    let _ = loopback.send(Command::DynamicPropsDone { generation, result });
                }
            });
        if let Err(error) = spawned {
            let result = Err(format!("no dynamic props thread: {error}"));
            let _ = self
                .loopback
                .send(Command::DynamicPropsDone { generation, result });
        }
    }
}

// Where one dynamic load reads from and how far it may go.
struct DynamicRead<'a> {
    files: (&'a Path, &'a Path),
    mesh: &'a MapMesh,
    limits: TextureLimits,
    cancel: &'a AtomicBool,
}

// Reads and packs the asked looks, maps each tracks model to its loaded model by path, then
// textures the pack. A textures panic fails only the textures, so the props still draw flat.
// Core loads no look past its bound, so the list is cut there before any path is copied.
fn load_dynamic(
    props: &PropLoader,
    from: &DynamicRead<'_>,
    models: &[String],
    looks: &[(u32, u8)],
) -> DynamicResult {
    let looks = &looks[..looks.len().min(MAX_PROP_INSTANCES)];
    let asked: Vec<(String, u8)> = (looks.iter())
        .filter_map(|&(model, skin)| Some((models.get(model as usize)?.clone(), skin)))
        .collect();
    let mut source = props(from.files.0, from.files.1);
    let scene = source.dynamic(from.mesh, &asked, from.cancel)?;
    let loaded: Vec<&str> = scene.models.iter().map(|m| m.path.as_str()).collect();
    let slots = dynamic_slots(models, &loaded);
    let pack = PropPack::new(&scene);
    let batch = pack.skin_batch();
    let skins = if batch.is_empty() || from.cancel.load(Ordering::Relaxed) {
        Ok(ModelSkins::default())
    } else {
        crate::crash::catching(|| source.textures(&batch, from.limits, from.cancel))
            .unwrap_or_else(panicked)
    };
    Ok((pack, slots, skins))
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

/// Which prop pipeline a group draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropPass {
    CullBack,
    CullNone,
    Blended,
}

/// A group's material kind and pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropLook {
    pub kind: u32,
    pub pass: PropPass,
}

/// The kind and pipeline of a group drawn with `look`, where `uploaded[i]` says texture `i` is
/// on the GPU: no look, no texture, a texture past `uploaded` or one the device refused is flat
/// (cull none); otherwise the kind is `surface_kind`, Translucent blends, and the rest cull
/// back unless two-sided.
pub fn prop_look(look: Option<&SkinLook>, uploaded: &[bool]) -> PropLook {
    let flat = PropLook {
        kind: KIND_FLAT,
        pass: PropPass::CullNone,
    };
    let Some(look) = look else {
        return flat;
    };
    let on_gpu = look
        .texture
        .and_then(|i| uploaded.get(i as usize))
        .copied()
        .unwrap_or(false);
    if !on_gpu {
        return flat;
    }
    let kind = surface_kind(look.surface);
    let pass = if kind == KIND_TRANSLUCENT {
        PropPass::Blended
    } else if look.two_sided {
        PropPass::CullNone
    } else {
        PropPass::CullBack
    };
    PropLook { kind, pass }
}

/// The linear grey an untextured prop draws in.
const FLAT_GREY: f32 = 0.5;

// The prop shader with the Rust constants it shares declared as WGSL, so the two never drift.
fn prop_shader() -> String {
    format!(
        "const NO_LIGHT: u32 = {NO_LIGHT}u;\nconst KIND_ALPHA_TEST: u32 = {KIND_ALPHA_TEST}u;\n\
         const KIND_TRANSLUCENT: u32 = {KIND_TRANSLUCENT}u;\nconst KIND_FLAT: u32 = {KIND_FLAT}u;\n\
         const FLAT_GREY: f32 = {FLAT_GREY:?};\n{WORLD_SHADE}{PROP_SHADER}"
    )
}

// Static props: each instance places its model by three transform rows and takes its light per
// vertex from the `.vhv` colours at its own base, or the map's ambient. Flat groups add a
// two-sided Lambert, as they have no texture to carry shape; textured ones end in the world shade.
const PROP_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var<storage, read> lights: array<u32>;
@group(1) @binding(1) var<uniform> ambient: vec4<f32>;
@group(2) @binding(0) var base: texture_2d<f32>;
@group(2) @binding(1) var base_sampler: sampler;
@group(2) @binding(2) var<uniform> material: vec4<u32>;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light: vec3<f32>,
};

// One `.vhv` colour as linear light, decoded as core's `vhv_light`: bytes B, G, R, A, and
// `(2c)^2.2` per unorm channel; the max keeps `pow` off zero, where WGSL leaves it undefined.
fn vhv_light(raw: u32) -> vec3<f32> {
    let c = unpack4x8unorm(raw).zyx;
    return pow(max(2.0 * c, vec3<f32>(1e-6)), vec3<f32>(2.2));
}

@vertex
fn vs(
    @builtin(vertex_index) index: u32,
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) row0: vec4<f32>,
    @location(4) row1: vec4<f32>,
    @location(5) row2: vec4<f32>,
    @location(6) light_base: u32,
) -> Out {
    let p = vec4<f32>(pos, 1.0);
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(dot(row0, p), dot(row1, p), dot(row2, p), 1.0);
    out.normal = vec3<f32>(dot(row0.xyz, normal), dot(row1.xyz, normal), dot(row2.xyz, normal));
    out.uv = uv;
    out.light = ambient.rgb;
    if (light_base != NO_LIGHT) {
        out.light = vhv_light(lights[light_base + index]);
    }
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let albedo = textureSample(base, base_sampler, in.uv);
    let n = normalize(in.normal);
    if (material.x == KIND_FLAT) {
        let lambert = 0.35 + 0.65 * abs(dot(n, u.light.xyz));
        return vec4<f32>(world_shade(vec3<f32>(FLAT_GREY), in.light * lambert), 1.0);
    }
    if (material.x == KIND_ALPHA_TEST && albedo.a < 0.5) {
        discard;
    }
    let alpha = select(1.0, albedo.a, material.x == KIND_TRANSLUCENT);
    return vec4<f32>(world_shade(albedo.rgb, in.light), alpha);
}
";

/// The prop pipelines: group 0 the frame uniforms, group 1 `lights` (the props' `.vhv` colours
/// and the ambient, vertex stage), group 2 a `gpu_texture::material_layout` group. They take
/// `PROP_VERTEX_BYTES` vertices in slot 0 and `PROP_INSTANCE_BYTES` instance records in slot 1,
/// and test against the map's depth.
pub(crate) struct PropPipelines {
    pub(crate) lights: wgpu::BindGroupLayout,
    /// Clockwise front faces (Source's winding) with back faces culled; writes depth.
    pub(crate) cull_back: wgpu::RenderPipeline,
    /// Both sides, depth written: flat and two-sided groups.
    pub(crate) cull_none: wgpu::RenderPipeline,
    /// Both sides, alpha blended over what is drawn, depth tested but not written.
    pub(crate) blended: wgpu::RenderPipeline,
}

impl PropPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        frame: &wgpu::BindGroupLayout,
        material: &wgpu::BindGroupLayout,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let lights = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewer prop lights"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Storage { read_only: true }),
                entry(1, wgpu::BufferBindingType::Uniform),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer props"),
            source: wgpu::ShaderSource::Wgsl(prop_shader().into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer props"),
            bind_group_layouts: &[Some(frame), Some(&lights), Some(material)],
            immediate_size: 0,
        });
        let vertex = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Uint32
        ];
        let build = |label, cull_mode, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: PROP_VERTEX_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &vertex,
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: PROP_INSTANCE_BYTES as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &instance,
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(blend.is_none()),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            cull_back: build("viewer props cull back", Some(wgpu::Face::Back), None),
            cull_none: build("viewer props cull none", None, None),
            blended: build(
                "viewer props blended",
                None,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            lights,
        }
    }
}

/// The uploaded props: one vertex, index, instance and light buffer shared by every model,
/// plus the map's ambient, and what the draws need to walk them.
pub(crate) struct GpuProps {
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) instances: wgpu::Buffer,
    /// Bytes the instance buffer holds room for.
    instance_capacity: u64,
    pub(crate) models: Vec<Option<PackedModel>>,
    /// The world's batches then the sky's, in `PropPack::skin_batch` order.
    pub(crate) batches: Vec<PropBatch>,
    /// Where the sky's batches start in `batches`.
    sky_from: usize,
    /// Each instance's origin, in instance order, for sorting the translucent draws.
    pub(crate) origins: Vec<[f32; 3]>,
    /// (instance, batch, group) of every blended group drawn, world then sky, each re-sorted
    /// far to near from its own eye every frame.
    translucent: [Vec<(u32, usize, usize)>; 2],
    /// The light and ambient buffers, bound as the pipelines' group 1, which keeps them alive.
    pub(crate) group: wgpu::BindGroup,
    /// `PropPack::gpu_bytes` of what was uploaded.
    pub(crate) bytes: u64,
    /// The applied textures; until then every group draws flat.
    pub(crate) skins: Option<PropSkins>,
}

/// Which of the props a draw takes: those standing in the world or those in the 3D sky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PropSet {
    World = 0,
    Sky = 1,
}

/// A model group's applied look: its material group, `None` drawing flat, and its pipeline.
#[derive(Clone, Copy)]
struct GroupLook {
    material: Option<u32>,
    pass: PropPass,
}

/// The props' textures on the GPU and, per batch, one look per model group in model order.
pub(crate) struct PropSkins {
    _textures: Vec<Option<wgpu::Texture>>,
    /// The distinct material groups, which the looks name by index.
    materials: Vec<wgpu::BindGroup>,
    looks: Vec<Vec<GroupLook>>,
    /// `ModelSkins::bytes` of what was applied.
    pub(crate) bytes: u64,
}

impl GpuProps {
    /// Uploads `pack`'s buffers; `None` when it has neither world nor sky batches to draw.
    /// The light buffer holds at least one entry, as a storage binding may not be empty.
    pub(crate) fn upload(
        device: &wgpu::Device,
        pipelines: &PropPipelines,
        pack: PropPack,
    ) -> Option<Self> {
        if pack.batches.is_empty() && pack.sky_batches.is_empty() {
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
        let lights = buffer("viewer prop lights", &lights, wgpu::BufferUsages::STORAGE);
        let ambient = buffer("viewer prop ambient", &ambient, wgpu::BufferUsages::UNIFORM);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewer prop lights"),
            layout: &pipelines.lights,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: ambient.as_entire_binding(),
                },
            ],
        });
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
            // Writable, so the demo's props can rewrite their instances every frame.
            instances: buffer(
                "viewer prop instances",
                &pack.instance_bytes,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            instance_capacity: pack.instance_bytes.len() as u64,
            group,
            bytes: pack.gpu_bytes(),
            models: pack.models,
            sky_from: pack.batches.len(),
            batches: [pack.batches, pack.sky_batches].concat(),
            origins: pack.origins,
            translucent: [Vec::new(), Vec::new()],
            skins: None,
        })
    }

    /// Uploads `skins`, whose look rows follow the batches, and textures the groups with them.
    /// Each texture uploads once and each (texture, kind) gets one material group, however many
    /// props share it; a group `prop_look` calls flat keeps no group and draws flat.
    pub(crate) fn apply_skins(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        skins: &ModelSkins,
    ) {
        let textures: Vec<Option<wgpu::Texture>> = (skins.textures.iter())
            .map(|texture| gpu_texture::upload(device, queue, texture, "viewer prop texture"))
            .collect();
        let uploaded: Vec<bool> = textures.iter().map(Option::is_some).collect();
        let views: Vec<Option<wgpu::TextureView>> = (textures.iter())
            .map(|t| t.as_ref().map(|t| t.create_view(&Default::default())))
            .collect();
        let mut shared: HashMap<(u32, u32), u32> = HashMap::new();
        let mut materials: Vec<wgpu::BindGroup> = Vec::new();
        let looks = (self.batches.iter().enumerate())
            .map(|(b, batch)| {
                let row = skins.looks.get(b);
                let groups = (self.models.get(batch.model as usize))
                    .and_then(Option::as_ref)
                    .map_or(&[][..], |model| &model.groups);
                groups
                    .iter()
                    .map(|group| {
                        let look = row.and_then(|row| row.get(group.material));
                        let picked = prop_look(look, &uploaded);
                        let texture =
                            (look.and_then(|l| l.texture)).filter(|_| picked.kind != KIND_FLAT);
                        let view = texture
                            .and_then(|i| views.get(i as usize)?.as_ref().map(|view| (i, view)));
                        let material = view.map(|(i, view)| {
                            *(shared.entry((i, picked.kind))).or_insert_with(|| {
                                materials.push(gpu_texture::material_group(
                                    device,
                                    layout,
                                    view,
                                    sampler,
                                    picked.kind,
                                ));
                                (materials.len() - 1) as u32
                            })
                        });
                        GroupLook {
                            material,
                            pass: picked.pass,
                        }
                    })
                    .collect()
            })
            .collect::<Vec<Vec<GroupLook>>>();
        self.skins = Some(PropSkins {
            _textures: textures,
            materials,
            looks,
            bytes: skins.bytes(),
        });
        self.list_translucent();
    }

    /// Replaces the instance records, batch ranges and origins of a world-only pack (growing the
    /// instance buffer to the next power of two when it is too small), keeps `sky_from` at
    /// `batches.len()`, and rebuilds the `PropSet::World` translucent list from the new ranges.
    pub(crate) fn set_instances(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        batches: Vec<PropBatch>,
        bytes: &[u8],
        origins: Vec<[f32; 3]>,
    ) {
        let needed = bytes.len() as u64;
        if needed > self.instance_capacity {
            let capacity = needed.next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewer prop instances"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.bytes = self.bytes - self.instance_capacity + capacity;
            self.instance_capacity = capacity;
        }
        if needed > 0 {
            queue.write_buffer(&self.instances, 0, bytes);
        }
        self.sky_from = batches.len();
        self.batches = batches;
        self.origins = origins;
        self.list_translucent();
    }

    // Lists every placed copy of each blended group for sorting, as blended groups draw one
    // instance at a time; with no skins applied nothing blends.
    fn list_translucent(&mut self) {
        self.translucent = [Vec::new(), Vec::new()];
        let Some(skins) = self.skins.as_ref() else {
            return;
        };
        for (b, (batch, row)) in self.batches.iter().zip(&skins.looks).enumerate() {
            let set = usize::from(b >= self.sky_from);
            for (g, _) in (row.iter().enumerate()).filter(|(_, l)| l.pass == PropPass::Blended) {
                (self.translucent[set]).extend(batch.instances.clone().map(|i| (i, b, g)));
            }
        }
    }

    // The pipeline and material group of a batch's model group, with the group's index for
    // skipping a rebind: its applied look, or flat (`None`) when none was applied or its texture
    // did not upload.
    fn look_of<'a>(
        &'a self,
        batch: usize,
        group: usize,
        flat: &'a wgpu::BindGroup,
    ) -> (PropPass, Option<u32>, &'a wgpu::BindGroup) {
        (self.skins.as_ref())
            .and_then(|skins| {
                let look = skins.looks.get(batch)?.get(group)?;
                let index = look.material?;
                let material = skins.materials.get(index as usize)?;
                Some((look.pass, Some(index), material))
            })
            .unwrap_or((PropPass::CullNone, None, flat))
    }

    /// Whether `set` has any batch to draw.
    pub(crate) fn has(&self, set: PropSet) -> bool {
        !self.batches[self.span(set)].is_empty()
    }

    // The indices in `batches` of `set`'s batches.
    fn span(&self, set: PropSet) -> std::ops::Range<usize> {
        match set {
            PropSet::World => 0..self.sky_from,
            PropSet::Sky => self.sky_from..self.batches.len(),
        }
    }

    /// Draws `set`'s opaque groups, one instanced call per (model, skin, group), cull-back ones
    /// first, and returns the calls made. Each model reads a vertex slice from its own start, so
    /// `vertex_index` stays model-local and indexes its instances' `.vhv` range; empty groups
    /// draw nothing and blended groups are left for the translucent pass.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PropPipelines,
        frame: &wgpu::BindGroup,
        flat: &wgpu::BindGroup,
        set: PropSet,
    ) -> u32 {
        let mut draws = 0;
        let passes = [
            (PropPass::CullBack, &pipelines.cull_back),
            (PropPass::CullNone, &pipelines.cull_none),
        ];
        // Batches of one model and groups of one material sit side by side, so the vertex slice
        // and material group rebind only when they change; `Some(None)` is the flat group.
        let mut sliced: Option<u32> = None;
        let mut bound: Option<Option<u32>> = None;
        for (wanted, pipeline) in passes {
            let mut piped = false;
            for b in self.span(set) {
                let batch = &self.batches[b];
                // A look the demo does not show this tick costs no call.
                if batch.instances.is_empty() {
                    continue;
                }
                let Some(model) = (self.models.get(batch.model as usize)).and_then(Option::as_ref)
                else {
                    continue;
                };
                for (g, group) in model.groups.iter().enumerate() {
                    let (look, index, material) = self.look_of(b, g, flat);
                    if group.count == 0 || look != wanted {
                        continue;
                    }
                    // The shared state binds once, at the first call, so a pack of empty models
                    // binds nothing it cannot slice.
                    if draws == 0 {
                        pass.set_bind_group(0, frame, &[]);
                        pass.set_bind_group(1, &self.group, &[]);
                        pass.set_vertex_buffer(1, self.instances.slice(..));
                        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
                    }
                    if !piped {
                        pass.set_pipeline(pipeline);
                        piped = true;
                    }
                    if sliced != Some(batch.model) {
                        let start = u64::from(model.first_vertex) * PROP_VERTEX_BYTES as u64;
                        pass.set_vertex_buffer(0, self.vertices.slice(start..));
                        sliced = Some(batch.model);
                    }
                    if bound != Some(index) {
                        pass.set_bind_group(2, material, &[]);
                        bound = Some(index);
                    }
                    let first = model.first_index + group.first;
                    pass.draw_indexed(first..first + group.count, 0, batch.instances.clone());
                    draws += 1;
                }
            }
        }
        draws
    }

    /// Draws `set`'s blended groups after the map's own, each instance alone and far to near
    /// from `eye` so nearer glass blends over farther, and returns the calls made.
    pub(crate) fn draw_blended(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PropPipelines,
        frame: &wgpu::BindGroup,
        flat: &wgpu::BindGroup,
        set: PropSet,
        eye: [f32; 3],
    ) -> u32 {
        let mut translucent = std::mem::take(&mut self.translucent[set as usize]);
        let draws = self.blended(&mut translucent, pass, pipelines, frame, flat, eye);
        self.translucent[set as usize] = translucent;
        draws
    }

    // The listed blended instances, re-sorted far to near from `eye` before drawing.
    fn blended(
        &self,
        translucent: &mut [(u32, usize, usize)],
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PropPipelines,
        frame: &wgpu::BindGroup,
        flat: &wgpu::BindGroup,
        eye: [f32; 3],
    ) -> u32 {
        if translucent.is_empty() {
            return 0;
        }
        let origins = &self.origins;
        let far = |&(i, _, _): &(u32, usize, usize)| {
            (origins.get(i as usize)).map_or(0., |&origin| distance2(origin, eye))
        };
        translucent.sort_unstable_by(|a, b| far(b).total_cmp(&far(a)));
        pass.set_pipeline(&pipelines.blended);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_vertex_buffer(1, self.instances.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        let mut draws = 0;
        // Neighbours in depth order often share a model or material, so each rebinds on change.
        let mut sliced: Option<u32> = None;
        let mut bound: Option<Option<u32>> = None;
        for &(i, b, g) in translucent.iter() {
            let Some((model_index, model)) = (self.batches.get(b)).and_then(|batch| {
                let model = self.models.get(batch.model as usize)?.as_ref()?;
                Some((batch.model, model))
            }) else {
                continue;
            };
            let Some(group) = model.groups.get(g).filter(|group| group.count > 0) else {
                continue;
            };
            if sliced != Some(model_index) {
                let start = u64::from(model.first_vertex) * PROP_VERTEX_BYTES as u64;
                pass.set_vertex_buffer(0, self.vertices.slice(start..));
                sliced = Some(model_index);
            }
            let (_, index, material) = self.look_of(b, g, flat);
            if bound != Some(index) {
                pass.set_bind_group(2, material, &[]);
                bound = Some(index);
            }
            let first = model.first_index + group.first;
            pass.draw_indexed(first..first + group.count, 0, i..i + 1);
            draws += 1;
        }
        draws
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
