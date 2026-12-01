//! The map on the GPU: its vertex layout, one bind group per material plus the lightmap's,
//! the opaque, alpha-test and blended pipelines that draw it range by range, and the thread
//! that loads its textures.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{
    Lightmap, MapMesh, MapTexture, MapTextures, Surface, TexelFormat, TextureLimits,
    load_map_textures,
};
use wgpu::util::DeviceExt as _;

use super::renderer::{COLOR_FORMAT, Command, DEPTH_FORMAT};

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

/// The texture loads of one worker. Each load runs on its own thread and loops its result back
/// as `Command::TexturesDone` tagged with the generation it started under, so a result that a
/// newer scene or load has overtaken is dropped.
pub(crate) struct TextureLoads {
    loader: TextureLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl TextureLoads {
    pub(crate) fn new(loader: TextureLoader, loopback: mpsc::Sender<Command>) -> Self {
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

    /// Starts loading `mesh`'s textures on a `viewer-textures` thread, forgetting any older load.
    pub(crate) fn start(
        &mut self,
        tf_dir: PathBuf,
        map: PathBuf,
        mesh: Arc<MapMesh>,
        limits: TextureLimits,
    ) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let (loader, loopback) = (Arc::clone(&self.loader), self.loopback.clone());
        let spawned = std::thread::Builder::new()
            .name("viewer-textures".into())
            .spawn(move || {
                let result =
                    crate::crash::catching(|| loader(&tf_dir, &map, &mesh, limits, &cancel))
                        .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                let _ = loopback.send(Command::TexturesDone { generation, result });
            });
        // Without a thread the load fails at once, so the viewer still hears that it is over.
        if let Err(error) = spawned {
            let result = Err(format!("no texture thread: {error}"));
            let _ = self
                .loopback
                .send(Command::TexturesDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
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
        "const KIND_WATER: u32 = {KIND_WATER}u;\nconst KIND_UNLIT: u32 = {KIND_UNLIT}u;\n{MAP_SHADER}"
    )
}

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
    return vec4<f32>(albedo.rgb * light, albedo.a);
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
        let layout = |label, uniform_bytes| {
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty,
                count: None,
            };
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    entry(
                        0,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                    ),
                    entry(
                        1,
                        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    ),
                    entry(
                        2,
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(uniform_bytes),
                        },
                    ),
                ],
            })
        };
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewer lightmap"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let base_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewer map textures"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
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
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewer map uniform"),
            contents: uniform,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let view = texture.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewer map group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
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

/// The map on the GPU: one vertex buffer of [position, normal, uv, lightmap uv] (40 bytes),
/// one bind group per material, the lightmap bind group, and the ranges to draw.
pub(crate) struct MapScene {
    vertices: wgpu::Buffer,
    materials: Vec<Material>,
    lightmap: wgpu::BindGroup,
    ranges: Vec<MapRange>,
    // Indices of the translucent and water ranges, re-sorted far to near in place each frame.
    blended: Vec<usize>,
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
                let texture = texel_texture(
                    device,
                    queue,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    [texel[0], texel[1], texel[2], 255],
                );
                let group = layouts.material_group(device, &texture, Surface::Opaque);
                Material {
                    surface: Surface::Opaque,
                    texel: texture,
                    group,
                }
            })
            .collect();
        let white = texel_texture(
            device,
            queue,
            wgpu::TextureFormat::Rgb9e5Ufloat,
            RGB9E5_WHITE.to_ne_bytes(),
        );
        let lightmap = layouts.lightmap_group(device, &white, false);
        // A range past the buffer would fail validation, so only whole ones inside it draw.
        let ranges = mesh
            .ranges()
            .iter()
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
        Some(MapScene {
            vertices,
            materials,
            lightmap,
            ranges,
            blended: Vec::new(),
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
        bc: bool,
    ) {
        let uploaded: Vec<Option<wgpu::Texture>> = (textures.textures().iter())
            .map(|texture| upload_texture(device, queue, texture, bc))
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
        let materials = &self.materials;
        self.blended = (0..self.ranges.len())
            .filter(|&i| {
                (materials.get(self.ranges[i].material)).is_some_and(|m| is_blended(m.surface))
            })
            .collect();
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
        self.bind(pass, frame);
        for (pipeline, alpha_test) in [(&pipelines.opaque, false), (&pipelines.alpha_test, true)] {
            pass.set_pipeline(pipeline);
            for (range, material) in self.drawn() {
                let tested = matches!(material.surface, Surface::AlphaTest);
                if tested == alpha_test && !is_blended(material.surface) {
                    pass.set_bind_group(2, &material.group, &[]);
                    pass.draw(range.vertices.clone(), 0..1);
                }
            }
        }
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
        if self.blended.is_empty() {
            return;
        }
        let ranges = &self.ranges;
        let far = |i: &usize| distance2(ranges[*i].centroid, eye);
        self.blended
            .sort_unstable_by(|a, b| far(b).total_cmp(&far(a)));
        self.bind(pass, frame);
        pass.set_pipeline(&pipelines.translucent);
        for &i in &self.blended {
            let range = &self.ranges[i];
            pass.set_bind_group(2, &self.materials[range.material].group, &[]);
            pass.draw(range.vertices.clone(), 0..1);
        }
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, &self.lightmap, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
    }

    // Each range with its material; a range naming no material is skipped.
    fn drawn(&self) -> impl Iterator<Item = (&MapRange, &Material)> {
        (self.ranges.iter()).filter_map(|range| Some((range, self.materials.get(range.material)?)))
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

// A 1x1 texture of `format` holding the four bytes of `texel`.
fn texel_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    texel: [u8; 4],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: 1,
        height: 1,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer map texel"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &texel,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        size,
    );
    texture
}

// `texture` with every mip it stores, or None when the device lacks its format (BC without the
// feature) or its sizes and bytes would fail validation. A BC mip under 4x4 is one whole block,
// so each level copies at its physical, block-rounded size.
fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &MapTexture,
    bc: bool,
) -> Option<wgpu::Texture> {
    let (format, block_bytes) = match texture.format() {
        TexelFormat::Bc1 => (wgpu::TextureFormat::Bc1RgbaUnormSrgb, 8),
        TexelFormat::Bc2 => (wgpu::TextureFormat::Bc2RgbaUnormSrgb, 16),
        TexelFormat::Bc3 => (wgpu::TextureFormat::Bc3RgbaUnormSrgb, 16),
        TexelFormat::Rgba8Srgb => (wgpu::TextureFormat::Rgba8UnormSrgb, 4),
        _ => return None,
    };
    if format.is_compressed() && !bc {
        return None;
    }
    let (width, height, mips) = (texture.width(), texture.height(), texture.mips());
    let (block_w, block_h) = format.block_dimensions();
    let max_side = device.limits().max_texture_dimension_2d;
    let full_chain = 32 - width.max(height).leading_zeros();
    let fits = width > 0
        && height > 0
        && width <= max_side
        && height <= max_side
        && width.is_multiple_of(block_w)
        && height.is_multiple_of(block_h)
        && !mips.is_empty()
        && mips.len() as u32 <= full_chain;
    if !fits {
        return None;
    }
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // Every level's layout first, so a short mip uploads nothing rather than half a texture.
    let levels: Vec<(wgpu::Extent3d, u32, u32)> = (0..mips.len() as u32)
        .map(|level| {
            let extent = size
                .mip_level_size(level, wgpu::TextureDimension::D2)
                .physical_size(format);
            (
                extent,
                extent.width / block_w * block_bytes,
                extent.height / block_h,
            )
        })
        .collect();
    let whole = (levels.iter().zip(mips))
        .all(|((_, row, rows), bytes)| bytes.len() == *row as usize * *rows as usize);
    if !whole {
        return None;
    }
    let gpu = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer map texture"),
        size,
        mip_level_count: mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, ((extent, row, rows), bytes)) in levels.into_iter().zip(mips).enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(rows),
            },
            extent,
        );
    }
    Some(gpu)
}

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

fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}
