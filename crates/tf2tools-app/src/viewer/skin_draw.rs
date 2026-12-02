//! The players' RED and BLU skins: one batch of textures and looks read from a TF2 folder,
//! indexed by class and team.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{
    ClassRig, GameMaterials, MapTexture, ModelTextures, StudioMaterials, StudioPak, Surface, Team,
    TextureLimits, TfClass, load_model_textures,
};

use super::renderer::{COLOR_FORMAT, Command, DEPTH_FORMAT};
use super::{gpu_texture, skin};

/// Batch entries: nine classes, each in RED then BLU.
pub const SKIN_ENTRIES: usize = 18;
/// The player skins' texture budget.
pub const PLAYER_SKIN_BUDGET: u64 = 40 << 20;
/// The longest side a player skin texture keeps.
pub const PLAYER_SKIN_SIDE: u32 = 1024;

/// How one material slot draws: its texture's index in `ModelSkins::textures`, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinLook {
    pub texture: Option<u32>,
    pub surface: Surface,
    pub two_sided: bool,
}

/// Textures and, per batch entry, one look per material slot.
#[derive(Debug, Clone, Default)]
pub struct ModelSkins {
    pub textures: Vec<MapTexture>,
    pub looks: Vec<Vec<SkinLook>>,
}

impl ModelSkins {
    /// The summed bytes of every texture.
    pub fn bytes(&self) -> u64 {
        self.textures.iter().map(MapTexture::bytes).sum()
    }

    /// Core's batch result, moved into the app's own fields.
    pub fn from_core(textures: ModelTextures) -> ModelSkins {
        let (textures, looks) = textures.into_parts();
        let looks = looks
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|look| SkinLook {
                        texture: look.texture(),
                        surface: look.surface(),
                        two_sided: look.two_sided(),
                    })
                    .collect()
            })
            .collect();
        ModelSkins { textures, looks }
    }
}

/// Loads the 18 player skins from a `tf` folder; blocking; the error is the log line.
pub type SkinLoader =
    Arc<dyn Fn(&Path, TextureLimits, &AtomicBool) -> Result<ModelSkins, String> + Send + Sync>;

/// Entry `2 * (index in TfClass::ALL) + (0 RED, 1 BLU)`; None for a class outside `ALL`.
pub fn skin_entry(class: TfClass, team: Team) -> Option<usize> {
    let index = TfClass::ALL.iter().position(|c| *c == class)?;
    Some(2 * index + usize::from(team != Team::Red))
}

/// The game's materials and each class's material table, in `TfClass::ALL` order, `None` for
/// a class whose rig failed.
pub struct SkinSources {
    pub materials: GameMaterials,
    pub sets: Vec<Option<StudioMaterials>>,
}

/// Opens the folder's model pak and material VPKs, then reads each class's material table by
/// loading its rig and dropping it. Fails on a missing install or when `cancel` is set.
pub fn skin_sources(tf_dir: &Path, cancel: &AtomicBool) -> Result<SkinSources, String> {
    let pak = StudioPak::open(tf_dir).map_err(|e| e.to_string())?;
    let materials = GameMaterials::open(tf_dir).map_err(|e| e.to_string())?;
    let mut sets = Vec::with_capacity(TfClass::ALL.len());
    for class in TfClass::ALL {
        if cancel.load(Ordering::Relaxed) {
            return Err("the player skins were cancelled".to_owned());
        }
        match ClassRig::load_from(&pak, class) {
            Ok(rig) => sets.push(Some(rig.materials().clone())),
            Err(error) => {
                tracing::warn!(?class, %error, "the demo viewer draws this class without its skin");
                sets.push(None);
            }
        }
    }
    Ok(SkinSources { materials, sets })
}

/// Loads every loaded class's RED and BLU skin in one batch fitted to `limits`; a failed class
/// keeps two empty look lists, so `looks.len() == SKIN_ENTRIES`.
pub fn skin_batch(
    sources: &mut SkinSources,
    limits: TextureLimits,
    cancel: &AtomicBool,
) -> Result<ModelSkins, String> {
    let batch: Vec<(&StudioMaterials, u8)> = sources
        .sets
        .iter()
        .flatten()
        .flat_map(|set| [(set, 0), (set, 1)])
        .collect();
    let loaded = load_model_textures(&mut sources.materials, &batch, limits, cancel)
        .map_err(|e| e.to_string())?;
    let ModelSkins { textures, looks } = ModelSkins::from_core(loaded);

    // Spread the loaded classes' rows back over all nine, leaving failed classes empty.
    let mut rows = looks.into_iter();
    let mut spread = Vec::with_capacity(SKIN_ENTRIES);
    for set in &sources.sets {
        for _ in 0..2 {
            spread.push(match set {
                Some(_) => rows.next().unwrap_or_default(),
                None => Vec::new(),
            });
        }
    }
    spread.resize_with(SKIN_ENTRIES, Vec::new);
    Ok(ModelSkins {
        textures,
        looks: spread,
    })
}

/// `skin_sources` then `skin_batch`.
pub fn core_skins() -> SkinLoader {
    Arc::new(|tf_dir, limits, cancel| {
        let mut sources = skin_sources(tf_dir, cancel)?;
        skin_batch(&mut sources, limits, cancel)
    })
}

/// The player skin load in flight. Each `start` runs the loader on a `viewer-skins` thread that
/// loops its result back as `Command::SkinsDone` tagged with its generation, so a result that a
/// newer start overtook is recognised and dropped.
pub(crate) struct SkinLoads {
    loader: SkinLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl SkinLoads {
    pub(crate) fn new(loader: SkinLoader, loopback: mpsc::Sender<Command>) -> Self {
        Self {
            loader,
            loopback,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Makes the load in flight stale and tells its loader to stop early.
    pub(crate) fn forget(&mut self) {
        self.generation += 1;
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Starts loading `tf_dir`'s player skins under `limits`, forgetting any older load.
    pub(crate) fn start(&mut self, tf_dir: PathBuf, limits: TextureLimits) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let (loader, loopback) = (Arc::clone(&self.loader), self.loopback.clone());
        let spawned = std::thread::Builder::new()
            .name("viewer-skins".into())
            .spawn(move || {
                let result = crate::crash::catching(|| loader(&tf_dir, limits, &cancel))
                    .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                let _ = loopback.send(Command::SkinsDone { generation, result });
            });
        // Without a thread the load fails at once, so the viewer still hears that it is over.
        if let Err(error) = spawned {
            let result = Err(format!("no skin thread: {error}"));
            let _ = self
                .loopback
                .send(Command::SkinsDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
}

/// Material kinds as the skinned shader reads them; water and unlit draw opaque on a model.
pub(crate) const KIND_OPAQUE: u32 = 0;
pub(crate) const KIND_ALPHA_TEST: u32 = 1;
pub(crate) const KIND_TRANSLUCENT: u32 = 2;
/// An untextured group: the team or palette colour, lit two-sided.
pub(crate) const KIND_FLAT: u32 = 5;

/// The kind a model material draws as, shared by players, weapons and props so they agree.
pub(crate) fn surface_kind(surface: Surface) -> u32 {
    match surface {
        Surface::AlphaTest => KIND_ALPHA_TEST,
        Surface::Translucent => KIND_TRANSLUCENT,
        Surface::Opaque | Surface::Water { .. } | Surface::Unlit => KIND_OPAQUE,
        // A surface kind added later draws opaque until models learn it.
        _ => KIND_OPAQUE,
    }
}

// Skinned models: each vertex blends up to three bones of its palette block, whose bones already
// hold the world transform. A textured group is half-Lambert lit; the flat kind keeps the palette
// colour lit two-sided. The texture is sampled before branching, in uniform control flow; an
// alpha-tested texel under half alpha is cut out, and only translucent groups keep their alpha.
const SKIN_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Bone { x: vec4<f32>, y: vec4<f32>, z: vec4<f32> };
struct Palette { color: vec4<f32>, bones: array<Bone, 128> };
@group(1) @binding(0) var<uniform> palette: Palette;

struct Material { kind: u32, pad0: u32, pad1: u32, pad2: u32 };
@group(2) @binding(0) var base: texture_2d<f32>;
@group(2) @binding(1) var base_sampler: sampler;
@group(2) @binding(2) var<uniform> m: Material;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

fn apply(b: Bone, p: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(dot(b.x, p), dot(b.y, p), dot(b.z, p));
}

@vertex
fn vs(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) bones: vec4<u32>,
    @location(3) weights: vec3<f32>,
    @location(4) uv: vec2<f32>,
) -> Out {
    let p = vec4<f32>(pos, 1.0);
    let n = vec4<f32>(normal, 0.0);
    var world = vec3<f32>(0.0);
    var turned = vec3<f32>(0.0);
    for (var i = 0u; i < 3u; i++) {
        let bone = palette.bones[min(bones[i], 127u)];
        world += weights[i] * apply(bone, p);
        turned += weights[i] * apply(bone, n);
    }
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(world, 1.0);
    out.normal = turned;
    out.uv = uv;
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let albedo = textureSample(base, base_sampler, in.uv);
    let n = normalize(in.normal);
    if (m.kind == 5u) {
        return vec4<f32>(pow(palette.color.rgb, vec3<f32>(2.2)) * (0.35 + 0.65 * abs(dot(n, u.light.xyz))), 1.0);
    }
    if (m.kind == 1u && albedo.a < 0.5) {
        discard;
    }
    let alpha = select(1.0, albedo.a, m.kind == 2u);
    let h = 0.5 * dot(n, u.light.xyz) + 0.5;
    return vec4<f32>(albedo.rgb * (0.35 + 0.65 * h * h), alpha);
}
";

/// The skinned model pipelines. All take 48 B skinning vertices, group 0 the frame uniforms,
/// group 1 a palette block at a dynamic offset and group 2 a `gpu_texture::material_layout`
/// group, and test against the map's depth.
pub(crate) struct SkinPipelines {
    /// Clockwise front faces (Source's winding) with back faces culled; writes depth.
    pub(crate) cull_back: wgpu::RenderPipeline,
    /// Both sides, for flat and `$nocull` groups; writes depth.
    pub(crate) cull_none: wgpu::RenderPipeline,
    /// Both sides, alpha blended, depth tested but not written, so nothing behind is hidden.
    pub(crate) blended: wgpu::RenderPipeline,
}

impl SkinPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        palette_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer models"),
            source: wgpu::ShaderSource::Wgsl(SKIN_SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer models"),
            bind_group_layouts: &[Some(layout), Some(palette_layout), Some(material_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Uint8x4,
            3 => Float32x3,
            4 => Float32x2,
        ];
        let build = |label, cull_mode, depth_write, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: skin::SKIN_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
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
            cull_back: build(
                "viewer models cull back",
                Some(wgpu::Face::Back),
                true,
                None,
            ),
            cull_none: build("viewer models cull none", None, true, None),
            blended: build(
                "viewer models blended",
                None,
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
        }
    }
}

/// The shared flat group: a 1x1 white texel with kind `FLAT`, built once per device. The
/// texture is returned so it outlives the group.
pub(crate) fn flat_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let white = gpu_texture::texel(device, queue, [255; 4]);
    let view = white.create_view(&Default::default());
    let group = gpu_texture::material_group(device, layout, &view, sampler, KIND_FLAT);
    (white, group)
}

/// How one model range draws: its pipeline, its material group, and whether it waits for the
/// translucent pass. `looks[material]` when present with an uploaded texture, else flat with
/// `cull_none`.
pub(crate) fn look_draw<'a>(
    looks: Option<&'a [LookGroup]>,
    material: usize,
    flat: &'a wgpu::BindGroup,
    pipelines: &'a SkinPipelines,
) -> (&'a wgpu::RenderPipeline, &'a wgpu::BindGroup, bool) {
    let textured = looks
        .and_then(|row| row.get(material))
        .and_then(|look| look.group.as_ref().map(|group| (look, group)));
    match textured {
        Some((look, group)) if look.kind == KIND_TRANSLUCENT => (&pipelines.blended, group, true),
        Some((look, group)) if look.two_sided => (&pipelines.cull_none, group, false),
        Some((_, group)) => (&pipelines.cull_back, group, false),
        None => (&pipelines.cull_none, flat, false),
    }
}

/// One material slot on the GPU: its group when its texture is present and uploaded, else
/// `None`, which draws flat.
pub(crate) struct LookGroup {
    pub(crate) group: Option<wgpu::BindGroup>,
    pub(crate) kind: u32,
    pub(crate) two_sided: bool,
}

/// The player skins on the GPU: each texture uploaded once, then a group per (entry, slot).
pub(crate) struct GpuSkins {
    _textures: Vec<Option<wgpu::Texture>>,
    pub(crate) looks: Vec<Vec<LookGroup>>,
    pub(crate) bytes: u64,
}

impl GpuSkins {
    /// Uploads `skins`; a texture the device refuses leaves its slots flat.
    pub(crate) fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        skins: &ModelSkins,
    ) -> Self {
        let textures: Vec<Option<wgpu::Texture>> = skins
            .textures
            .iter()
            .map(|texture| gpu_texture::upload(device, queue, texture, "viewer player skin"))
            .collect();
        let views: Vec<Option<wgpu::TextureView>> = textures
            .iter()
            .map(|t| t.as_ref().map(|t| t.create_view(&Default::default())))
            .collect();
        let looks = skins
            .looks
            .iter()
            .map(|row| {
                row.iter()
                    .map(|look| {
                        let kind = surface_kind(look.surface);
                        let view = look
                            .texture
                            .and_then(|i| views.get(i as usize))
                            .and_then(Option::as_ref);
                        LookGroup {
                            group: view.map(|view| {
                                gpu_texture::material_group(device, layout, view, sampler, kind)
                            }),
                            kind,
                            two_sided: look.two_sided,
                        }
                    })
                    .collect()
            })
            .collect();
        Self {
            _textures: textures,
            looks,
            bytes: skins.bytes(),
        }
    }
}
