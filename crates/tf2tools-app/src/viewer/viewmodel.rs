//! The first-person viewmodel: the seam to a class's arms as the render worker uses them, the
//! core arms behind it, and the arms' palette block in eye space (x forward, y left, z up).

use std::sync::Arc;

use tf2tools_core::{ArmsRig, BoneMatrix, Skeleton, StudioMaterials, TfClass, ViewInput};

use super::held::{GpuHeld, Merge};
use super::math::{WEAPON_GREY, team_color, viewmodel_proj};
use super::renderer::{UNIFORM_BYTES, draw_ranges, upload_mesh};
use super::rig;
use super::skin::{self, MAX_BONES, SkinMesh};
use super::skin_draw::{LookGroup, SkinPipelines};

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
    /// Their material table, when their textures can be loaded.
    fn materials(&self) -> Option<&StudioMaterials> {
        None
    }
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
    fn materials(&self) -> Option<&StudioMaterials> {
        Some(self.arms.materials())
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
    let colour = team_color(input.team());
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

/// Bonemerges a weapon onto the posed `arms_bones` and appends its `stride` block: WEAPON_GREY
/// and `merge.bones()` bones in eye space.
pub fn push_weapon(
    merge: &dyn Merge,
    arms_bones: &[BoneMatrix],
    weapon_bones: &mut [BoneMatrix],
    stride: usize,
    out: &mut Vec<u8>,
) {
    let weapon_bones = &mut weapon_bones[..merge.bones().min(MAX_BONES)];
    merge.apply(arms_bones, weapon_bones);
    let start = out.len();
    out.resize(start + stride, 0);
    skin::write_block(
        &mut out[start..],
        WEAPON_GREY,
        &skin::model_to_world([0.; 3], 0.),
        weapon_bones,
    );
}

// A class's loaded arms with their skinned mesh uploaded once, and their materials cloned
// once so each texture request shares them with the loader thread.
pub(crate) struct GpuArms {
    pub(crate) arms: Arc<dyn ViewRig>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    pub(crate) materials: Option<Arc<StudioMaterials>>,
}

impl GpuArms {
    pub(crate) fn upload(device: &wgpu::Device, arms: Arc<dyn ViewRig>) -> Self {
        let (vertices, indices) = upload_mesh(device, arms.mesh());
        let materials = arms.materials().cloned().map(Arc::new);
        Self {
            arms,
            vertices,
            indices,
            materials,
        }
    }
}

// The one merge kept: the folder generation, class and weapon path it was built for, and the
// merge, None when the weapon cannot merge onto those arms.
type CachedMerge = ((u64, TfClass, String), Option<Arc<dyn Merge>>);

/// The viewmodel's own uniform and two-block palette (arms, then weapon), so the players'
/// palette blocks never shift, and the posing scratch kept across frames.
pub(crate) struct ViewmodelPass {
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    palette: wgpu::Buffer,
    palette_group: wgpu::BindGroup,
    arms_bones: Vec<BoneMatrix>,
    weapon_bones: Vec<BoneMatrix>,
    bytes: Vec<u8>,
    stride: usize,
    weapon_offset: u32,
    // First person follows one player, so one merge serves until the class or weapon changes.
    merge: Option<CachedMerge>,
    weapon_drawn: bool,
}

impl ViewmodelPass {
    /// `uniform_layout` and `palette_layout` are the skin pipeline's first two bind-group layouts.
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
            arms_bones: vec![[[0.; 4]; 3]; MAX_BONES],
            weapon_bones: vec![[[0.; 4]; 3]; MAX_BONES],
            bytes: Vec::new(),
            stride: usize::try_from(stride).unwrap_or(usize::MAX),
            weapon_offset: skin::palette_offset(1, alignment),
            merge: None,
            weapon_drawn: false,
        }
    }

    /// `held`'s merge onto `skeleton`, reused while the generation, class and path stay the
    /// last ones asked; any change rebuilds and replaces the one kept.
    pub(crate) fn merge_for(
        &mut self,
        generation: u64,
        class: TfClass,
        path: &str,
        held: &GpuHeld,
        skeleton: Option<&Skeleton>,
    ) -> Option<Arc<dyn Merge>> {
        let kept = (self.merge.as_ref())
            .is_some_and(|((g, c, p), _)| *g == generation && *c == class && p == path);
        if !kept {
            let key = (generation, class, path.to_owned());
            self.merge = Some((key, held.merge_onto(skeleton)));
        }
        self.merge.as_ref()?.1.clone()
    }

    /// The path of the weapon the last `prepare` posed; None when it posed the arms alone.
    pub(crate) fn weapon_path(&self) -> Option<&str> {
        let ((_, _, path), _) = self.merge.as_ref().filter(|_| self.weapon_drawn)?;
        Some(path)
    }

    /// Poses `arms` for `input`, then `weapon` merged onto them, and writes the pass's
    /// projection for a `width` x `height` frame, its eye-space light and the blocks; false,
    /// writing nothing, when the pose says no.
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        (arms, weapon): (&dyn ViewRig, Option<&dyn Merge>),
        input: &ViewInput,
        (width, height): (u32, u32),
    ) -> bool {
        self.bytes.clear();
        self.weapon_drawn = false;
        if !push_arms(
            arms,
            input,
            &mut self.arms_bones,
            self.stride,
            &mut self.bytes,
        ) {
            return false;
        }
        if let Some(merge) = weapon {
            let posed = &self.arms_bones[..arms.bones().min(MAX_BONES)];
            push_weapon(
                merge,
                posed,
                &mut self.weapon_bones,
                self.stride,
                &mut self.bytes,
            );
            self.weapon_drawn = true;
        }
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let [x, y, z] = VIEWMODEL_LIGHT;
        let mut uniform = [0u8; UNIFORM_BYTES as usize];
        let values = viewmodel_proj(aspect)
            .into_iter()
            .flatten()
            .chain([x, y, z, 0.]);
        for (chunk, value) in uniform.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *chunk = value.to_ne_bytes();
        }
        queue.write_buffer(&self.uniforms, 0, &uniform);
        queue.write_buffer(&self.palette, 0, &self.bytes);
        true
    }

    /// Draws `arms`, then `weapon` at the second block, over the finished world: the colour is
    /// kept, but depth starts cleared, since the world's depth is discarded and its scale is not
    /// the viewmodel's. Each range draws through its look (one team's row of the model's set),
    /// flat where the set or look is missing; opaque ranges of both first, then translucent.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        (color, depth): (&wgpu::TextureView, &wgpu::TextureView),
        flat: (&wgpu::BindGroup, &SkinPipelines),
        (arms, arms_looks): (&GpuArms, Option<&[LookGroup]>),
        (weapon, weapon_looks): (Option<&GpuHeld>, Option<&[LookGroup]>),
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
        pass.set_bind_group(0, &self.uniform_group, &[]);
        let weapon = weapon.filter(|_| self.weapon_drawn);
        let palette = &self.palette_group;
        for translucent in [false, true] {
            let buffers = (&arms.vertices, &arms.indices);
            let mesh = arms.arms.mesh();
            draw_ranges(
                &mut pass,
                mesh,
                buffers,
                (palette, 0),
                arms_looks,
                flat,
                translucent,
            );
            if let Some(weapon) = weapon {
                let buffers = (&weapon.vertices, &weapon.indices);
                let block = (palette, self.weapon_offset);
                let mesh = weapon.mesh();
                draw_ranges(
                    &mut pass,
                    mesh,
                    buffers,
                    block,
                    weapon_looks,
                    flat,
                    translucent,
                );
            }
        }
    }
}
