//! Texture upload shared by the map and the models: core texel formats as wgpu formats, each
//! mip's copy layout, whole-texture upload, 1x1 texels, the base sampler and the material group.

use tf2tools_core::{MapTexture, TexelFormat};
use wgpu::util::DeviceExt as _;

/// The wgpu format a core texel format uploads as: BC1/2/3 and RGBA8, all sRGB.
pub fn wgpu_format(format: TexelFormat) -> wgpu::TextureFormat {
    known_format(format).unwrap_or(wgpu::TextureFormat::Rgba8UnormSrgb)
}

// The format core names, or None for a format added later, which `upload` refuses.
fn known_format(format: TexelFormat) -> Option<wgpu::TextureFormat> {
    match format {
        TexelFormat::Bc1 => Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
        TexelFormat::Bc2 => Some(wgpu::TextureFormat::Bc2RgbaUnormSrgb),
        TexelFormat::Bc3 => Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb),
        TexelFormat::Rgba8Srgb => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        _ => None,
    }
}

/// How one mip level of a `width` x `height` texture is copied: bytes per row and rows of the
/// source data, and the physical copy extent (whole 4x4 blocks for BC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MipCopy {
    pub bytes_per_row: u32,
    pub rows: u32,
    pub extent: [u32; 2],
}

/// The copy layout of mip `level`. A BC mip under 4x4 is still one whole block, so each level
/// copies at its physical, block-rounded size.
pub fn mip_copy(format: TexelFormat, width: u32, height: u32, level: u32) -> MipCopy {
    layout_of(wgpu_format(format), width, height, level)
}

fn layout_of(format: wgpu::TextureFormat, width: u32, height: u32, level: u32) -> MipCopy {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let extent = size
        .mip_level_size(level, wgpu::TextureDimension::D2)
        .physical_size(format);
    let (block_w, block_h) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None).unwrap_or(4);
    MipCopy {
        bytes_per_row: extent.width / block_w * block_bytes,
        rows: extent.height / block_h,
        extent: [extent.width, extent.height],
    }
}

/// Uploads every mip of `texture`; None when the device lacks its format (BC without the
/// feature) or its sizes and bytes would fail validation.
pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &MapTexture,
    label: &str,
) -> Option<wgpu::Texture> {
    let format = known_format(texture.format())?;
    let bc = device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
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
    // Every level's layout first, so a short mip uploads nothing rather than half a texture.
    let levels: Vec<MipCopy> = (0..mips.len() as u32)
        .map(|level| layout_of(format, width, height, level))
        .collect();
    let whole = (levels.iter().zip(mips))
        .all(|(copy, bytes)| bytes.len() == copy.bytes_per_row as usize * copy.rows as usize);
    if !whole {
        return None;
    }
    let gpu = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, (copy, bytes)) in levels.into_iter().zip(mips).enumerate() {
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
                bytes_per_row: Some(copy.bytes_per_row),
                rows_per_image: Some(copy.rows),
            },
            wgpu::Extent3d {
                width: copy.extent[0],
                height: copy.extent[1],
                depth_or_array_layers: 1,
            },
        );
    }
    Some(gpu)
}

/// A 1x1 Rgba8UnormSrgb texture of `rgba`.
pub fn texel(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4]) -> wgpu::Texture {
    texel_in(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, rgba)
}

/// A 1x1 texture of any four-byte `format` holding `bytes`.
pub fn texel_in(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    bytes: [u8; 4],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: 1,
        height: 1,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer texel"),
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
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        size,
    );
    texture
}

/// Repeat, linear, mipmap linear.
pub fn base_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("viewer base textures"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

/// The material uniform's size: one `vec4<u32>` whose x is the kind.
const KIND_BYTES: u64 = 16;

/// Group layout: binding 0 texture, 1 sampler, 2 a 16-byte uniform whose first u32 is `kind`.
pub fn material_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    group_layout(device, "viewer material", KIND_BYTES)
}

/// A fragment group layout of a filterable 2D texture, its sampler and a uniform of
/// `uniform_bytes`.
pub fn group_layout(
    device: &wgpu::Device,
    label: &str,
    uniform_bytes: u64,
) -> wgpu::BindGroupLayout {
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
}

/// A material group over `view` with its own uniform holding `kind`.
pub fn material_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    kind: u32,
) -> wgpu::BindGroup {
    let mut bytes = [0u8; KIND_BYTES as usize];
    bytes[..4].copy_from_slice(&kind.to_ne_bytes());
    group(device, layout, view, sampler, &bytes)
}

/// `view`, `sampler` and a new uniform buffer of `uniform` bound as a group of `layout`.
pub fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    uniform: &[u8],
) -> wgpu::BindGroup {
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("viewer group uniform"),
        contents: uniform,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("viewer group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_texel_format_maps_to_its_srgb_wgpu_format() {
        use wgpu::TextureFormat as F;
        assert_eq!(wgpu_format(TexelFormat::Bc1), F::Bc1RgbaUnormSrgb);
        assert_eq!(wgpu_format(TexelFormat::Bc2), F::Bc2RgbaUnormSrgb);
        assert_eq!(wgpu_format(TexelFormat::Bc3), F::Bc3RgbaUnormSrgb);
        assert_eq!(wgpu_format(TexelFormat::Rgba8Srgb), F::Rgba8UnormSrgb);
    }

    #[test]
    fn block_mips_copy_whole_blocks_and_rgba_mips_copy_their_texels() {
        let copy = |bytes_per_row, rows, extent| MipCopy {
            bytes_per_row,
            rows,
            extent,
        };
        // 16x8 BC1: level 0 is 4x2 blocks of 8 bytes; level 3 (2x1) is still one whole block.
        assert_eq!(mip_copy(TexelFormat::Bc1, 16, 8, 0), copy(32, 2, [16, 8]));
        assert_eq!(mip_copy(TexelFormat::Bc1, 16, 8, 3), copy(8, 1, [4, 4]));
        assert_eq!(mip_copy(TexelFormat::Bc3, 16, 8, 1), copy(32, 1, [8, 4]));
        assert_eq!(
            mip_copy(TexelFormat::Rgba8Srgb, 16, 8, 2),
            copy(16, 2, [4, 2])
        );
    }
}
