//! The map on the GPU: its vertex layout, one bind group per material plus the lightmap's,
//! the opaque, alpha-test and blended pipelines that draw it range by range, and the thread
//! that loads its textures.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{
    Lightmap, MapMesh, MapTextures, MaterialRange, Surface, TextureLimits, load_map_textures,
};
use wgpu::util::DeviceExt as _;

use super::gpu_texture;
use super::prop_draw::PropLoader;
use super::prop_pack::PropPack;
use super::renderer::{COLOR_FORMAT, Command, DEPTH_FORMAT};
use super::skin_draw::ModelSkins;

/// Loads one map's textures; the real one is `tf2tools_core::load_map_textures`, tests fake it.
/// Blocking; the error is the log line.
pub type TextureLoader = Arc<
    dyn Fn(&Path, &Path, &MapMesh, TextureLimits, &AtomicBool) -> Result<MapTextures, String>
        + Send
        + Sync,
>;

/// `load_map_textures` with its error as text.
pub fn core_textures() -> TextureLoader {
    Arc::new(|tf_dir, map, mesh, limits, cancel| {
        load_map_textures(tf_dir, map, mesh, limits, cancel).map_err(|e| e.to_string())
    })
}

/// The texture loads of one worker. Each load runs on its own thread: the map's textures, then
/// its props, then the props' textures, each looped back as a command tagged with the generation
/// it started under, so a result that a newer scene or load has overtaken is dropped.
pub(crate) struct TextureLoads {
    loader: TextureLoader,
    props: PropLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl TextureLoads {
    pub(crate) fn new(
        loader: TextureLoader,
        props: PropLoader,
        loopback: mpsc::Sender<Command>,
    ) -> Self {
        Self {
            loader,
            props,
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

    /// Starts loading `mesh`'s textures on a `viewer-textures` thread, forgetting any older load;
    /// its props follow, their textures held to `prop_limits`.
    pub(crate) fn start(
        &mut self,
        (tf_dir, map): (PathBuf, PathBuf),
        mesh: Arc<MapMesh>,
        limits: TextureLimits,
        prop_limits: TextureLimits,
    ) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let (loader, props) = (Arc::clone(&self.loader), Arc::clone(&self.props));
        let loopback = self.loopback.clone();
        let spawned = std::thread::Builder::new()
            .name("viewer-textures".into())
            .spawn(move || {
                let result =
                    crate::crash::catching(|| loader(&tf_dir, &map, &mesh, limits, &cancel))
                        .unwrap_or_else(panicked);
                let _ = loopback.send(Command::TexturesDone { generation, result });
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let from = PropRead {
                    files: (&tf_dir, &map),
                    mesh: &mesh,
                    limits: prop_limits,
                    cancel: &cancel,
                };
                load_props(&props, &from, generation, &loopback);
            });
        // Without a thread both loads fail at once, so the viewer still hears that they are over.
        if let Err(error) = spawned {
            let error = format!("no texture thread: {error}");
            let result = Err(error.clone());
            let _ = self
                .loopback
                .send(Command::TexturesDone { generation, result });
            let result = Err(error);
            let _ = self
                .loopback
                .send(Command::PropsDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
}

// A caught panic as the stage's failure.
pub(crate) fn panicked<T>(payload: Box<dyn std::any::Any + Send>) -> Result<T, String> {
    Err(crate::crash::panic_text(payload.as_ref()))
}

// Where one prop load reads from and how far it may go.
struct PropRead<'a> {
    files: (&'a Path, &'a Path),
    mesh: &'a MapMesh,
    limits: TextureLimits,
    cancel: &'a AtomicBool,
}

// The props stage of a texture load: the scene is read and packed here, off the worker, and
// always answered by one `PropsDone`; a packed scene is then answered by one `PropTexturesDone`,
// without asking the source when nothing draws. A panic anywhere becomes that stage's failure.
fn load_props(
    props: &PropLoader,
    from: &PropRead<'_>,
    generation: u64,
    loopback: &mpsc::Sender<Command>,
) {
    let read = crate::crash::catching(|| {
        let mut source = props(from.files.0, from.files.1);
        let scene = source.props(from.mesh, from.cancel)?;
        Ok((source, PropPack::new(&scene)))
    })
    .unwrap_or_else(panicked);
    let (mut source, pack) = match read {
        Ok(read) => read,
        Err(error) => {
            let result = Err(error);
            let _ = loopback.send(Command::PropsDone { generation, result });
            return;
        }
    };
    let batch = pack.skin_batch();
    let _ = loopback.send(Command::PropsDone {
        generation,
        result: Ok(pack),
    });
    if from.cancel.load(Ordering::Relaxed) {
        return;
    }
    let result = if batch.is_empty() {
        Ok(ModelSkins::default())
    } else {
        crate::crash::catching(|| source.textures(&batch, from.limits, from.cancel))
            .unwrap_or_else(panicked)
    };
    let _ = loopback.send(Command::PropTexturesDone { generation, result });
}

/// `[position; 3, normal; 3, uv; 2, lightmap uv; 2]` as f32.
pub(crate) const MAP_VERTEX_BYTES: u64 = 40;
/// The lightmap's uniform: one `vec4<u32>` whose x is the `lit` flag.
const LIT_BYTES: u64 = 16;
/// A material's uniform: its water tint as `vec4<f32>`, then its surface kind as `vec4<u32>`.
const LOOK_BYTES: u64 = 32;
/// A material's surface kind as the shader reads it; `map_shader` hands these to the WGSL.
const KIND_OPAQUE: u32 = 0;
const KIND_ALPHA_TEST: u32 = 1;
const KIND_TRANSLUCENT: u32 = 2;
const KIND_WATER: u32 = 3;
const KIND_UNLIT: u32 = 4;

// The shader with the Rust surface kinds declared as WGSL constants, so the two never drift.
fn map_shader() -> String {
    format!(
        "const KIND_WATER: u32 = {KIND_WATER}u;\nconst KIND_UNLIT: u32 = {KIND_UNLIT}u;\n{WORLD_SHADE}{MAP_SHADER}"
    )
}

/// How the world turns a surface's linear albedo and light into its colour; the map and the
/// props both end in it, so a prop sits in the same light as the wall beside it.
pub(crate) const WORLD_SHADE: &str = r"
fn world_shade(albedo: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    return albedo * light;
}
";

// The map's look: each texel of the base texture (water: its tint at half alpha) times either
// the flat two-sided shade the viewer always drew or, once a lightmap arrives, its baked linear
// light (Source's 2x overbright of a half-scale gamma lightmap, in linear terms; untiled faces
// sample a neutral 1.0). Unlit surfaces take full light.
const MAP_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

@group(1) @binding(0) var lightmap: texture_2d<f32>;
@group(1) @binding(1) var lightmap_sampler: sampler;
@group(1) @binding(2) var<uniform> lit: vec4<u32>;

@group(2) @binding(0) var base: texture_2d<f32>;
@group(2) @binding(1) var base_sampler: sampler;
struct Look { tint: vec4<f32>, kind: vec4<u32> };
@group(2) @binding(2) var<uniform> look: Look;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) lightmap_uv: vec2<f32>,
};

@vertex
fn vs(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) lightmap_uv: vec2<f32>,
) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.lightmap_uv = lightmap_uv;
    return out;
}

fn shade(in: Out) -> vec4<f32> {
    let sampled = textureSample(base, base_sampler, in.uv);
    let albedo = select(sampled, vec4<f32>(look.tint.rgb, 0.5), look.kind.x == KIND_WATER);
    let baked = textureSample(lightmap, lightmap_sampler, in.lightmap_uv).rgb;
    let plain = vec3<f32>(0.35 + 0.65 * abs(dot(normalize(in.normal), u.light.xyz)));
    var light = select(plain, baked, lit.x != 0u);
    light = select(light, vec3<f32>(1.0), look.kind.x == KIND_UNLIT);
    return vec4<f32>(world_shade(albedo.rgb, light), albedo.a);
}

@fragment
fn fs_opaque(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(shade(in).rgb, 1.0);
}

@fragment
fn fs_alpha_test(in: Out) -> @location(0) vec4<f32> {
    let color = shade(in);
    if color.a < 0.5 {
        discard;
    }
    return vec4<f32>(color.rgb, 1.0);
}

@fragment
fn fs_blended(in: Out) -> @location(0) vec4<f32> {
    return shade(in);
}
";

/// Bind group layouts: group 1 the lightmap (texture, sampler, uniform `lit`), group 2 one
/// material (texture, sampler, uniform surface kind). Holds the two samplers they bind.
pub(crate) struct MapLayouts {
    lightmap: wgpu::BindGroupLayout,
    material: wgpu::BindGroupLayout,
    lightmap_sampler: wgpu::Sampler,
    base_sampler: wgpu::Sampler,
}

impl MapLayouts {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = |label, uniform_bytes| gpu_texture::group_layout(device, label, uniform_bytes);
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewer lightmap"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let base_sampler = gpu_texture::base_sampler(device);
        Self {
            lightmap: layout("viewer lightmap", LIT_BYTES),
            material: layout("viewer material", LOOK_BYTES),
            lightmap_sampler,
            base_sampler,
        }
    }

    // The lightmap group: its texture, sampler and `lit` flag.
    fn lightmap_group(
        &self,
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        lit: bool,
    ) -> wgpu::BindGroup {
        let mut bytes = [0u8; LIT_BYTES as usize];
        bytes[..4].copy_from_slice(&u32::from(lit).to_ne_bytes());
        let sampler = &self.lightmap_sampler;
        self.group(device, &self.lightmap, texture, sampler, &bytes)
    }

    // One material's group: its texture, sampler, and its surface as kind and water tint.
    fn material_group(
        &self,
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        surface: Surface,
    ) -> wgpu::BindGroup {
        // `$fogcolor` is gamma-encoded, so it is decoded to match the sRGB-sampled textures.
        let tint = if let Surface::Water { tint } = surface {
            tint.map(srgb_to_linear)
        } else {
            [0.0; 3]
        };
        let mut bytes = Vec::with_capacity(LOOK_BYTES as usize);
        for value in tint.iter().chain(&[0.0]) {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        for value in [surface_kind(surface), 0, 0, 0] {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        self.group(device, &self.material, texture, &self.base_sampler, &bytes)
    }

    // One texture, sampler and uniform bound as a group of `layout`.
    fn group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &wgpu::Texture,
        sampler: &wgpu::Sampler,
        uniform: &[u8],
    ) -> wgpu::BindGroup {
        let view = texture.create_view(&Default::default());
        gpu_texture::group(device, layout, &view, sampler, uniform)
    }
}

/// The three map pipelines over the 40-byte map vertices: opaque and alpha-test write depth,
/// blended reads it only and blends by alpha.
pub(crate) struct MapPipelines {
    opaque: wgpu::RenderPipeline,
    alpha_test: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
}

impl MapPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        frame: &wgpu::BindGroupLayout,
        layouts: &MapLayouts,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer map"),
            source: wgpu::ShaderSource::Wgsl(map_shader().into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer map"),
            bind_group_layouts: &[
                Some(frame),
                Some(&layouts.lightmap),
                Some(&layouts.material),
            ],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2
        ];
        // No culling: vbsp's triangle winding is not consistent, and both sides draw.
        let build = |label, entry, depth_write, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: MAP_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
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
                    entry_point: Some(entry),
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
            opaque: build("viewer map opaque", "fs_opaque", true, None),
            alpha_test: build("viewer map alpha test", "fs_alpha_test", true, None),
            translucent: build(
                "viewer map translucent",
                "fs_blended",
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
        }
    }
}

struct Material {
    surface: Surface,
    // The 1x1 reflectivity texel it draws with until, or unless, a texture arrives.
    texel: wgpu::Texture,
    group: wgpu::BindGroup,
}

// A run of vertices in one material, with its centroid for sorting blended runs.
struct MapRange {
    material: usize,
    vertices: Range<u32>,
    centroid: [f32; 3],
}

// One list of ranges drawn together: the world's, or the 3D skybox's.
#[derive(Default)]
struct RangeList {
    ranges: Vec<MapRange>,
    // Indices of the translucent and water ranges, re-sorted far to near in place each frame.
    blended: Vec<usize>,
}

impl RangeList {
    // Keeps only whole ranges inside the buffer's `count` vertices, since one past it would
    // fail validation.
    fn new(mesh: &MapMesh, ranges: &[MaterialRange], count: u32) -> Self {
        let ranges = (ranges.iter())
            .filter_map(|range| {
                let end = range.first_vertex().checked_add(range.vertex_count())?;
                (range.vertex_count() > 0 && end <= count).then(|| MapRange {
                    material: range.material() as usize,
                    vertices: range.first_vertex()..end,
                    centroid: centroid(
                        &mesh.positions()[range.first_vertex() as usize..end as usize],
                    ),
                })
            })
            .collect();
        RangeList {
            ranges,
            blended: Vec::new(),
        }
    }

    fn collect_blended(&mut self, materials: &[Material]) {
        let ranges = &self.ranges;
        self.blended = (0..ranges.len())
            .filter(|&i| (materials.get(ranges[i].material)).is_some_and(|m| is_blended(m.surface)))
            .collect();
    }
}

/// The map on the GPU: one vertex buffer of [position, normal, uv, lightmap uv] (40 bytes),
/// one bind group per material, the lightmap bind group, and the world's and the 3D skybox's
/// ranges to draw.
pub(crate) struct MapScene {
    vertices: wgpu::Buffer,
    materials: Vec<Material>,
    lightmap: wgpu::BindGroup,
    world: RangeList,
    sky: RangeList,
}

impl MapScene {
    /// Uploads `mesh` with each material a 1x1 texel of its reflectivity and a white, unlit
    /// lightmap; `None` for a mesh with nothing to draw.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &MapLayouts,
        mesh: &MapMesh,
    ) -> Option<MapScene> {
        let count = u32::try_from(mesh.positions().len()).ok()?;
        if count == 0 {
            return None;
        }
        let mut bytes = Vec::with_capacity(mesh.positions().len() * MAP_VERTEX_BYTES as usize);
        for (i, position) in mesh.positions().iter().enumerate() {
            let normal = mesh.normals().get(i).copied().unwrap_or_default();
            let uv = mesh.uvs().get(i).copied().unwrap_or_default();
            let light_uv = mesh.lightmap_uvs().get(i).copied().unwrap_or_default();
            let values = position.iter().chain(&normal).chain(&uv).chain(&light_uv);
            for value in values {
                bytes.extend_from_slice(&value.to_ne_bytes());
            }
        }
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewer map vertices"),
            contents: &bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let materials = mesh
            .materials()
            .iter()
            .map(|material| {
                let texel = material.reflectivity().map(srgb_byte);
                let texture =
                    gpu_texture::texel(device, queue, [texel[0], texel[1], texel[2], 255]);
                let group = layouts.material_group(device, &texture, Surface::Opaque);
                Material {
                    surface: Surface::Opaque,
                    texel: texture,
                    group,
                }
            })
            .collect();
        let white = gpu_texture::texel_in(
            device,
            queue,
            wgpu::TextureFormat::Rgb9e5Ufloat,
            RGB9E5_WHITE.to_ne_bytes(),
        );
        let lightmap = layouts.lightmap_group(device, &white, false);
        Some(MapScene {
            vertices,
            materials,
            lightmap,
            world: RangeList::new(mesh, mesh.ranges(), count),
            sky: RangeList::new(mesh, mesh.sky_ranges(), count),
        })
    }

    /// Draws each material with its loaded texture and surface (one without a texture keeps
    /// its colour texel) and lights the map with the loaded lightmap. A texture or lightmap the
    /// device cannot take, or whose bytes do not fit its size, is skipped with a warning.
    pub(crate) fn apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &MapLayouts,
        textures: &MapTextures,
    ) {
        let uploaded: Vec<Option<wgpu::Texture>> = (textures.textures().iter())
            .map(|texture| gpu_texture::upload(device, queue, texture, "viewer map texture"))
            .collect();
        let skipped = uploaded.iter().filter(|t| t.is_none()).count();
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "the demo viewer could not upload some map textures"
            );
        }
        for (material, look) in self.materials.iter_mut().zip(textures.looks()) {
            let texture = look
                .texture()
                .and_then(|i| uploaded.get(i as usize)?.as_ref())
                .unwrap_or(&material.texel);
            material.surface = look.surface();
            material.group = layouts.material_group(device, texture, material.surface);
        }
        self.world.collect_blended(&self.materials);
        self.sky.collect_blended(&self.materials);
        if let Some(lightmap) = textures.lightmap() {
            match upload_lightmap(device, queue, lightmap) {
                Some(texture) => {
                    self.lightmap = layouts.lightmap_group(device, &texture, true);
                }
                None => tracing::warn!(
                    side = lightmap.side(),
                    "the demo viewer could not upload the map's lightmap"
                ),
            }
        }
    }

    /// Opaque and alpha-test ranges, with depth write. `render` calls it first.
    pub(crate) fn draw_opaque(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
    ) {
        self.opaque(&self.world, pass, pipelines, frame);
    }

    /// Translucent and water ranges, far to near from `eye`, depth write off. `render` calls it
    /// after the boxes and skinned players.
    pub(crate) fn draw_blended(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        eye: [f32; 3],
    ) {
        let mut world = std::mem::take(&mut self.world);
        self.blended(&mut world, pass, pipelines, frame, eye);
        self.world = world;
    }

    /// Opaque and alpha-test mover ranges from `vertices`, in the map's materials and lightmap.
    /// `render` calls it in the world pass, after the props and before the boxes.
    pub(crate) fn draw_movers(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        vertices: wgpu::BufferSlice<'_>,
        ranges: &[(u32, Range<u32>)],
    ) {
        self.bind(pass, frame);
        pass.set_vertex_buffer(0, vertices);
        for (pipeline, alpha_test) in [(&pipelines.opaque, false), (&pipelines.alpha_test, true)] {
            pass.set_pipeline(pipeline);
            for (range, material) in self.posed(&vertices, ranges) {
                let tested = matches!(material.surface, Surface::AlphaTest);
                if tested == alpha_test && !is_blended(material.surface) {
                    pass.set_bind_group(2, &material.group, &[]);
                    pass.draw(range.clone(), 0..1);
                }
            }
        }
    }

    /// Translucent and water mover ranges, unsorted; `render` calls it right after
    /// `draw_blended`.
    pub(crate) fn draw_movers_blended(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        vertices: wgpu::BufferSlice<'_>,
        ranges: &[(u32, Range<u32>)],
    ) {
        let mut blended = (self.posed(&vertices, ranges))
            .filter(|(_, material)| is_blended(material.surface))
            .peekable();
        if blended.peek().is_none() {
            return;
        }
        self.bind(pass, frame);
        pass.set_vertex_buffer(0, vertices);
        pass.set_pipeline(&pipelines.translucent);
        for (range, material) in blended {
            pass.set_bind_group(2, &material.group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }

    /// Whether the mesh has sky ranges to draw.
    pub(crate) fn has_sky(&self) -> bool {
        !self.sky.ranges.is_empty()
    }

    /// The sky's opaque and alpha-test ranges, with `frame` as group 0.
    pub(crate) fn draw_sky_opaque(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
    ) {
        self.opaque(&self.sky, pass, pipelines, frame);
    }

    /// The sky's blended ranges, far to near from `eye` (sky space), with `frame` as group 0.
    pub(crate) fn draw_sky_blended(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        eye: [f32; 3],
    ) {
        let mut sky = std::mem::take(&mut self.sky);
        self.blended(&mut sky, pass, pipelines, frame, eye);
        self.sky = sky;
    }

    fn opaque(
        &self,
        list: &RangeList,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
    ) {
        self.bind(pass, frame);
        for (pipeline, alpha_test) in [(&pipelines.opaque, false), (&pipelines.alpha_test, true)] {
            pass.set_pipeline(pipeline);
            for (range, material) in self.drawn(list) {
                let tested = matches!(material.surface, Surface::AlphaTest);
                if tested == alpha_test && !is_blended(material.surface) {
                    pass.set_bind_group(2, &material.group, &[]);
                    pass.draw(range.vertices.clone(), 0..1);
                }
            }
        }
    }

    // The list's blended ranges, re-sorted far to near from `eye` before drawing.
    fn blended(
        &self,
        list: &mut RangeList,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        eye: [f32; 3],
    ) {
        if list.blended.is_empty() {
            return;
        }
        let ranges = &list.ranges;
        let far = |i: &usize| distance2(ranges[*i].centroid, eye);
        list.blended
            .sort_unstable_by(|a, b| far(b).total_cmp(&far(a)));
        self.bind(pass, frame);
        pass.set_pipeline(&pipelines.translucent);
        for &i in &list.blended {
            let range = &list.ranges[i];
            pass.set_bind_group(2, &self.materials[range.material].group, &[]);
            pass.draw(range.vertices.clone(), 0..1);
        }
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, &self.lightmap, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
    }

    // Each of the list's ranges with its material; a range naming no material is skipped.
    fn drawn<'a>(
        &'a self,
        list: &'a RangeList,
    ) -> impl Iterator<Item = (&'a MapRange, &'a Material)> {
        (list.ranges.iter()).filter_map(|range| Some((range, self.materials.get(range.material)?)))
    }

    // Each mover range with its material, skipping one naming no material or reaching past the
    // posed `vertices`, since drawing past the bound buffer would fail validation.
    fn posed<'a>(
        &'a self,
        vertices: &wgpu::BufferSlice<'_>,
        ranges: &'a [(u32, Range<u32>)],
    ) -> impl Iterator<Item = (&'a Range<u32>, &'a Material)> + use<'a> {
        let count = vertices.size() / MAP_VERTEX_BYTES;
        (ranges.iter())
            .filter(move |(_, range)| range.start < range.end && u64::from(range.end) <= count)
            .filter_map(|(material, range)| Some((range, self.materials.get(*material as usize)?)))
    }
}

fn is_blended(surface: Surface) -> bool {
    matches!(surface, Surface::Translucent | Surface::Water { .. })
}

fn surface_kind(surface: Surface) -> u32 {
    match surface {
        Surface::Opaque => KIND_OPAQUE,
        Surface::AlphaTest => KIND_ALPHA_TEST,
        Surface::Translucent => KIND_TRANSLUCENT,
        Surface::Water { .. } => KIND_WATER,
        Surface::Unlit => KIND_UNLIT,
        // A surface kind added later is drawn opaque until the viewer learns it.
        _ => KIND_OPAQUE,
    }
}

/// Packed RGB9E5 for (1, 1, 1): mantissas of 256 under a shared exponent of 16.
const RGB9E5_WHITE: u32 = 256 | (256 << 9) | (256 << 18) | (16 << 27);

// The lightmap atlas as one RGB9E5 texture, or None when its side and texels disagree or the
// device cannot hold it.
fn upload_lightmap(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    lightmap: &Lightmap,
) -> Option<wgpu::Texture> {
    let side = lightmap.side();
    let max_side = device.limits().max_texture_dimension_2d;
    if side == 0 || side > max_side || lightmap.texels().len() != side as usize * side as usize {
        return None;
    }
    let size = wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer lightmap"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgb9e5Ufloat,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes: Vec<u8> = (lightmap.texels().iter())
        .flat_map(|texel| texel.to_ne_bytes())
        .collect();
    queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * side),
            rows_per_image: Some(side),
        },
        size,
    );
    Some(texture)
}

// A linear 0..1 channel as an sRGB byte, by the standard transfer.
fn srgb_byte(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

// A gamma-encoded 0..1 channel as linear, by the standard sRGB transfer.
fn srgb_to_linear(encoded: f32) -> f32 {
    let c = encoded.clamp(0.0, 1.0);
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn centroid(positions: &[[f32; 3]]) -> [f32; 3] {
    let n = positions.len().max(1) as f32;
    let sum = positions.iter().fold([0.0; 3], |acc, p| {
        [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]
    });
    sum.map(|s| s / n)
}

pub(crate) fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}
