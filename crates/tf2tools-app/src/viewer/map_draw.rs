//! The map on the GPU: its vertex layout, one bind group per material plus the lightmap's,
//! and the opaque, alpha-test and blended pipelines that draw it range by range.

use std::ops::Range;

use tf2tools_core::{MapMesh, Surface};
use wgpu::util::DeviceExt as _;

use super::renderer::{COLOR_FORMAT, DEPTH_FORMAT};

/// `[position; 3, normal; 3, uv; 2, lightmap uv; 2]` as f32.
pub(crate) const MAP_VERTEX_BYTES: u64 = 40;
/// One `vec4<u32>` uniform: the lightmap's `lit` flag, or a material's surface kind.
const FLAG_BYTES: u64 = 16;
/// A material's surface kind as the shader reads it; only unlit changes the light today.
const KIND_LIT: u32 = 0;
const KIND_UNLIT: u32 = 1;

// The map's look: each texel of the base texture times either the flat two-sided shade the
// viewer always drew or, once a lightmap arrives, its baked light (stored at half scale).
const MAP_SHADER: &str = r"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

@group(1) @binding(0) var lightmap: texture_2d<f32>;
@group(1) @binding(1) var lightmap_sampler: sampler;
@group(1) @binding(2) var<uniform> lit: vec4<u32>;

@group(2) @binding(0) var base: texture_2d<f32>;
@group(2) @binding(1) var base_sampler: sampler;
@group(2) @binding(2) var<uniform> kind: vec4<u32>;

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
    let albedo = textureSample(base, base_sampler, in.uv);
    let baked = textureSample(lightmap, lightmap_sampler, in.lightmap_uv).rgb * 2.0;
    let plain = vec3<f32>(0.35 + 0.65 * abs(dot(normalize(in.normal), u.light.xyz)));
    var light = select(plain, baked, lit.x != 0u);
    light = select(light, vec3<f32>(1.0), kind.x == 1u);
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
        let layout = |label| {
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
                            min_binding_size: wgpu::BufferSize::new(FLAG_BYTES),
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
            lightmap: layout("viewer lightmap"),
            material: layout("viewer material"),
            lightmap_sampler,
            base_sampler,
        }
    }

    // One texture, sampler and flag uniform bound as a group of `layout`.
    fn group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &wgpu::Texture,
        sampler: &wgpu::Sampler,
        flag: u32,
    ) -> wgpu::BindGroup {
        let mut bytes = [0u8; FLAG_BYTES as usize];
        bytes[..4].copy_from_slice(&flag.to_ne_bytes());
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewer map flag"),
            contents: &bytes,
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
            source: wgpu::ShaderSource::Wgsl(MAP_SHADER.into()),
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
                let group = layouts.group(
                    device,
                    &layouts.material,
                    &texture,
                    &layouts.base_sampler,
                    surface_kind(Surface::Opaque),
                );
                Material {
                    surface: Surface::Opaque,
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
        let lightmap = layouts.group(
            device,
            &layouts.lightmap,
            &white,
            &layouts.lightmap_sampler,
            0,
        );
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
        })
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
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &MapPipelines,
        frame: &wgpu::BindGroup,
        eye: [f32; 3],
    ) {
        let mut blended: Vec<(&MapRange, &Material)> = self
            .drawn()
            .filter(|(_, material)| is_blended(material.surface))
            .collect();
        if blended.is_empty() {
            return;
        }
        blended
            .sort_by(|a, b| distance2(b.0.centroid, eye).total_cmp(&distance2(a.0.centroid, eye)));
        self.bind(pass, frame);
        pass.set_pipeline(&pipelines.translucent);
        for (range, material) in blended {
            pass.set_bind_group(2, &material.group, &[]);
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
        Surface::Unlit => KIND_UNLIT,
        Surface::Opaque | Surface::AlphaTest | Surface::Translucent | Surface::Water { .. } => {
            KIND_LIT
        }
        // A surface kind added later is drawn lit until the viewer learns it.
        _ => KIND_LIT,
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
