//! The map's sky: the thread that loads its six faces, and the 2D cube that draws them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use tf2tools_core::{SkyBox, TextureLimits, load_sky_box};
use wgpu::util::DeviceExt as _;

use super::gpu_texture;
use super::math::{centred_view_proj, sky_cube_vertices};
use super::renderer::{COLOR_FORMAT, Command, DEPTH_FORMAT, UNIFORM_BYTES, uniform_bytes};

/// Loads one map's sky; the real one is `load_sky_box`. Blocking; the error is the log line.
pub type SkyLoader = Arc<
    dyn Fn(&Path, &Path, &str, TextureLimits, &AtomicBool) -> Result<SkyBox, String> + Send + Sync,
>;

/// `load_sky_box` with its error as text.
pub fn core_sky() -> SkyLoader {
    Arc::new(|tf_dir, map, name, limits, cancel| {
        load_sky_box(tf_dir, map, name, limits, cancel).map_err(|e| e.to_string())
    })
}

/// One worker's sky loads. Each runs on its own `viewer-sky` thread and loops back one
/// `Command::SkyDone` tagged with the generation it started under, so a newer scene drops it.
pub(crate) struct SkyLoads {
    loader: SkyLoader,
    loopback: mpsc::Sender<Command>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl SkyLoads {
    pub(crate) fn new(loader: SkyLoader, loopback: mpsc::Sender<Command>) -> Self {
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

    /// Starts loading the sky `name`, forgetting any older load.
    pub(crate) fn start(
        &mut self,
        tf_dir: PathBuf,
        map: PathBuf,
        name: String,
        limits: TextureLimits,
    ) {
        self.forget();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        let generation = self.generation;
        let loader = Arc::clone(&self.loader);
        let loopback = self.loopback.clone();
        let spawned = std::thread::Builder::new()
            .name("viewer-sky".into())
            .spawn(move || {
                let result =
                    crate::crash::catching(|| loader(&tf_dir, &map, &name, limits, &cancel))
                        .unwrap_or_else(|payload| Err(crate::crash::panic_text(payload.as_ref())));
                let _ = loopback.send(Command::SkyDone { generation, result });
            });
        // Without a thread the load fails at once, so the viewer still hears that it is over.
        if let Err(error) = spawned {
            let result = Err(format!("no sky thread: {error}"));
            let _ = self.loopback.send(Command::SkyDone { generation, result });
        }
    }

    /// Whether a result from `generation` belongs to the newest load.
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }
}

/// The grey a missing or refused face draws, as an sRGB texel.
pub(crate) const SKY_GREY: [u8; 4] = [128, 128, 128, 255];

const SKY_SHADER: &str = r#"
struct Uniforms { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var face: texture_2d<f32>;
@group(1) @binding(1) var face_sampler: sampler;

struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.uv = uv;
    return out;
}

// Unlit: the sky shows its texels as they are.
@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(face, face_sampler, in.uv).rgb, 1.0);
}
"#;

/// The 2D sky: a cube around the eye showing the six faces, drawn first with no depth so
/// everything after it covers it.
pub(crate) struct SkyCube {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    face_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    // Each face's texture beside its group, in core's `SKY_FACES` order; None until a sky applies.
    faces: Option<[(wgpu::Texture, wgpu::BindGroup); 6]>,
}

impl SkyCube {
    pub(crate) fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewer sky cube uniforms"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewer sky cube"),
            layout: frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let face_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewer sky face"),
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
            ],
        });
        // Clamped so neighbouring faces meet without a seam of the opposite edge.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewer sky faces"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bytes: Vec<u8> = (sky_cube_vertices().iter().flatten())
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewer sky cube"),
            contents: &bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let pipeline = Self::pipeline(device, frame_layout, &face_layout);
        Self {
            pipeline,
            vertices,
            uniforms,
            frame_group,
            face_layout,
            sampler,
            faces: None,
        }
    }

    // Unlit and behind everything: depth is never tested or written. The faces wind clockwise
    // as seen from inside, so the back faces culled are the ones facing away from the eye.
    fn pipeline(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        face_layout: &wgpu::BindGroupLayout,
    ) -> wgpu::RenderPipeline {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer sky cube"),
            source: wgpu::ShaderSource::Wgsl(SKY_SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer sky cube"),
            bind_group_layouts: &[Some(frame_layout), Some(face_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("viewer sky cube"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 20,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                front_face: wgpu::FrontFace::Cw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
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
        })
    }

    /// Uploads the six faces through `gpu_texture::upload`; a None face, or one that call refuses
    /// (it returns None), binds the SKY_GREY texel instead.
    pub(crate) fn apply(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, sky: &SkyBox) {
        let faces = sky.faces().each_ref().map(|face| {
            let texture = (face.as_ref())
                .and_then(|face| gpu_texture::upload(device, queue, face, "viewer sky face"))
                .unwrap_or_else(|| gpu_texture::texel(device, queue, SKY_GREY));
            let view = texture.create_view(&Default::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewer sky face"),
                layout: &self.face_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            (texture, group)
        });
        self.faces = Some(faces);
    }

    pub(crate) fn clear(&mut self) {
        self.faces = None;
    }

    pub(crate) fn ready(&self) -> bool {
        self.faces.is_some()
    }

    /// Writes `centred_view_proj(view_proj)` and a zero light into the cube's uniform.
    pub(crate) fn prepare(&self, queue: &wgpu::Queue, view_proj: [[f32; 4]; 4]) {
        let bytes = uniform_bytes(centred_view_proj(view_proj), [0.0; 4]);
        queue.write_buffer(&self.uniforms, 0, &bytes);
    }

    /// Six draws, face k with its group at group 1, vertices 6k..6k + 6.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(faces) = &self.faces else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for (k, (_, group)) in (0u32..).zip(faces) {
            pass.set_bind_group(1, group, &[]);
            pass.draw(6 * k..6 * k + 6, 0..1);
        }
    }
}
