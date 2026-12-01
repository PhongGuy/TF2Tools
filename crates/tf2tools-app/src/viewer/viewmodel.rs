//! The first-person viewmodel: the seam to a class's arms as the render worker uses them, the
//! core arms behind it, and the arms' palette block in eye space (x forward, y left, z up).

use std::sync::Arc;

use tf2tools_core::{ArmsRig, BoneMatrix, Skeleton, Team, ViewInput};

use super::math::{BLU, RED, viewmodel_proj};
use super::renderer::{UNIFORM_BYTES, upload_mesh};
use super::rig;
use super::skin::{self, MAX_BONES, SkinMesh};

/// The light in eye space, a unit vector; tuned against the game in QA.
pub const VIEWMODEL_LIGHT: [f32; 3] = [-0.3042, 0.4056, 0.8619];

/// A class's first-person arms as the render worker uses them.
pub trait ViewRig: Send + Sync {
    fn mesh(&self) -> &SkinMesh;
    /// Bones `pose` writes; at most skin::MAX_BONES.
    fn bones(&self) -> usize;
    /// False when the slot has no idle clip: draw no viewmodel, never the bind pose.
    fn pose(&self, input: &ViewInput, out: &mut [BoneMatrix]) -> bool;
    /// The skeleton a held weapon bonemerges onto; fakes have none.
    fn skeleton(&self) -> Option<&Skeleton>;
    fn heap_bytes(&self) -> usize;
}

/// `ArmsRig` with its mesh as a `SkinMesh` (eyeballs out); `pose` is `ArmsRig::pose`.
pub(crate) struct CoreArms {
    arms: ArmsRig,
    mesh: SkinMesh,
    bones: usize,
}

impl CoreArms {
    /// Packs the arms' mesh for the GPU; more than MAX_BONES bones is an error.
    pub(crate) fn new(arms: ArmsRig) -> Result<CoreArms, String> {
        let bones = arms.skeleton().bones().len();
        let mesh = rig::pack(arms.mesh(), bones)?;
        Ok(CoreArms { arms, mesh, bones })
    }
}

impl ViewRig for CoreArms {
    fn mesh(&self) -> &SkinMesh {
        &self.mesh
    }
    fn bones(&self) -> usize {
        self.bones
    }
    fn pose(&self, input: &ViewInput, out: &mut [BoneMatrix]) -> bool {
        self.arms.pose(input, out)
    }
    fn skeleton(&self) -> Option<&Skeleton> {
        Some(self.arms.skeleton())
    }
    fn heap_bytes(&self) -> usize {
        self.arms.heap_bytes() + self.mesh.heap_bytes()
    }
}

/// Poses `arms` into `bones` (at least MAX_BONES long) and appends one `stride` block: the team
/// colour and the bones in eye space (identity world). False, appending nothing, when `pose` is.
pub fn push_arms(
    arms: &dyn ViewRig,
    input: &ViewInput,
    bones: &mut [BoneMatrix],
    stride: usize,
    out: &mut Vec<u8>,
) -> bool {
    let bones = &mut bones[..arms.bones().min(MAX_BONES)];
    if !arms.pose(input, bones) {
        return false;
    }
    let colour = match input.team() {
        Team::Red => RED,
        Team::Blue | _ => BLU,
    };
    let start = out.len();
    out.resize(start + stride, 0);
    skin::write_block(
        &mut out[start..],
        colour,
        &skin::model_to_world([0.; 3], 0.),
        bones,
    );
    true
}

// A class's loaded arms with their skinned mesh uploaded once.
pub(crate) struct GpuArms {
    pub(crate) arms: Arc<dyn ViewRig>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

impl GpuArms {
    pub(crate) fn upload(device: &wgpu::Device, arms: Arc<dyn ViewRig>) -> Self {
        let (vertices, indices) = upload_mesh(device, arms.mesh());
        Self {
            arms,
            vertices,
            indices,
        }
    }
}

/// The viewmodel's own uniform and two-block palette, so the players' palette blocks never
/// shift, and the posing scratch kept across frames.
pub(crate) struct ViewmodelPass {
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    palette: wgpu::Buffer,
    palette_group: wgpu::BindGroup,
    bones: Vec<BoneMatrix>,
    bytes: Vec<u8>,
    stride: usize,
}

impl ViewmodelPass {
    /// `uniform_layout` and `palette_layout` are the skin pipeline's two bind-group layouts.
    pub(crate) fn new(
        device: &wgpu::Device,
        uniform_layout: &wgpu::BindGroupLayout,
        palette_layout: &wgpu::BindGroupLayout,
        alignment: u32,
    ) -> Self {
        let stride = skin::palette_stride(alignment);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewer viewmodel uniforms"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewer viewmodel uniforms"),
            layout: uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewer viewmodel palette"),
            size: 2 * stride,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let palette_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewer viewmodel palette"),
            layout: palette_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &palette,
                    offset: 0,
                    size: wgpu::BufferSize::new(skin::PALETTE_BLOCK as u64),
                }),
            }],
        });
        Self {
            uniforms,
            uniform_group,
            palette,
            palette_group,
            bones: vec![[[0.; 4]; 3]; MAX_BONES],
            bytes: Vec::new(),
            stride: usize::try_from(stride).unwrap_or(usize::MAX),
        }
    }

    /// Poses `arms` for `input` and writes the pass's projection for a `width` x `height` frame,
    /// its eye-space light and the arms' block; false, writing nothing, when the pose says no.
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        arms: &dyn ViewRig,
        input: &ViewInput,
        (width, height): (u32, u32),
    ) -> bool {
        self.bytes.clear();
        if !push_arms(arms, input, &mut self.bones, self.stride, &mut self.bytes) {
            return false;
        }
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let [x, y, z] = VIEWMODEL_LIGHT;
        let mut uniform = Vec::with_capacity(UNIFORM_BYTES as usize);
        for value in viewmodel_proj(aspect)
            .iter()
            .flatten()
            .chain(&[x, y, z, 0.])
        {
            uniform.extend_from_slice(&value.to_ne_bytes());
        }
        queue.write_buffer(&self.uniforms, 0, &uniform);
        queue.write_buffer(&self.palette, 0, &self.bytes);
        true
    }

    /// Draws `arms` over the finished world: the colour is kept, but depth starts cleared, since
    /// the world's depth is discarded and its scale is not the viewmodel's.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        (color, depth): (&wgpu::TextureView, &wgpu::TextureView),
        pipeline: &wgpu::RenderPipeline,
        arms: &GpuArms,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewer viewmodel"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.uniform_group, &[]);
        pass.set_bind_group(1, &self.palette_group, &[0]);
        pass.set_vertex_buffer(0, arms.vertices.slice(..));
        pass.set_index_buffer(arms.indices.slice(..), wgpu::IndexFormat::Uint16);
        for range in arms.arms.mesh().ranges() {
            pass.draw_indexed(range.clone(), 0, 0..1);
        }
    }
}
