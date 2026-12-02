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

use super::map_draw::WORLD_SHADE;
use super::prop_pack::{
    NO_LIGHT, PROP_INSTANCE_BYTES, PROP_VERTEX_BYTES, PackedModel, PropBatch, PropGroup, PropMesh,
    PropPack, PropPlace, PropScene,
};
use super::renderer::{COLOR_FORMAT, DEPTH_FORMAT};
use super::skin_draw::{KIND_ALPHA_TEST, KIND_FLAT, KIND_TRANSLUCENT, ModelSkins};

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
/// 32 B vertices in slot 0 and 64 B instance records in slot 1, and test against the map's depth.
pub(crate) struct PropPipelines {
    pub(crate) lights: wgpu::BindGroupLayout,
    /// Both sides, depth written: untextured props.
    pub(crate) flat: wgpu::RenderPipeline,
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
        let flat = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("viewer props flat"),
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
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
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
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { lights, flat }
    }
}

/// The uploaded props: one vertex, index, instance and light buffer shared by every model,
/// plus the map's ambient, and what the draws need to walk them.
pub(crate) struct GpuProps {
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) instances: wgpu::Buffer,
    pub(crate) models: Vec<Option<PackedModel>>,
    pub(crate) batches: Vec<PropBatch>,
    #[expect(
        dead_code,
        reason = "held for sorting translucent props, which do not draw yet"
    )]
    pub(crate) origins: Vec<[f32; 3]>,
    /// The light and ambient buffers, bound as the pipelines' group 1, which keeps them alive.
    pub(crate) group: wgpu::BindGroup,
    /// `PropPack::gpu_bytes` of what was uploaded.
    pub(crate) bytes: u64,
}

impl GpuProps {
    /// Uploads `pack`'s buffers; `None` when it has no batches to draw. The light buffer holds
    /// at least one entry, as a storage binding may not be empty.
    pub(crate) fn upload(
        device: &wgpu::Device,
        pipelines: &PropPipelines,
        pack: PropPack,
    ) -> Option<Self> {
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
            instances: buffer(
                "viewer prop instances",
                &pack.instance_bytes,
                wgpu::BufferUsages::VERTEX,
            ),
            group,
            bytes: pack.gpu_bytes(),
            models: pack.models,
            batches: pack.batches,
            origins: pack.origins,
        })
    }

    /// Draws every batch flat, one instanced call per (model, skin, group), and returns the
    /// calls made. Each model reads a vertex slice from its own start, so `vertex_index` stays
    /// model-local and indexes its instances' `.vhv` range; empty groups draw nothing.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PropPipelines,
        frame: &wgpu::BindGroup,
        flat: &wgpu::BindGroup,
    ) -> u32 {
        let mut draws = 0;
        for batch in &self.batches {
            let Some(model) = self
                .models
                .get(batch.model as usize)
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let mut groups = model.groups.iter().filter(|g| g.count > 0).peekable();
            if groups.peek().is_none() {
                continue;
            }
            // The shared state binds once, at the first call, so a pack of empty models binds
            // nothing it cannot slice.
            if draws == 0 {
                pass.set_pipeline(&pipelines.flat);
                pass.set_bind_group(0, frame, &[]);
                pass.set_bind_group(1, &self.group, &[]);
                pass.set_bind_group(2, flat, &[]);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
            }
            let start = u64::from(model.first_vertex) * PROP_VERTEX_BYTES as u64;
            pass.set_vertex_buffer(0, self.vertices.slice(start..));
            for group in groups {
                let first = model.first_index + group.first;
                pass.draw_indexed(first..first + group.count, 0, batch.instances.clone());
                draws += 1;
            }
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
