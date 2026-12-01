//! Skinned class meshes packed for the GPU, and the per-player palette blocks the skinning
//! shader reads: a team colour, then one world-space 3x4 matrix per bone.

use std::ops::Range;

use tf2tools_core::BoneMatrix;

/// Bones one palette block holds; a rig with more is refused at mesh build.
pub const MAX_BONES: usize = 128;
/// Team colour (vec4), then MAX_BONES bones of three vec4 rows.
pub const PALETTE_BLOCK: usize = 16 + MAX_BONES * 48;
/// Position and normal (3 f32 each), four bone indices (u8), three weights (f32), uv (2 f32).
pub const SKIN_VERTEX_BYTES: usize = 48;

/// PALETTE_BLOCK rounded up to a multiple of `alignment` (a power of two, at least 1).
pub fn palette_stride(alignment: u32) -> u64 {
    (PALETTE_BLOCK as u64).next_multiple_of(u64::from(alignment.max(1)))
}

/// Player `index`'s dynamic offset: index * palette_stride(alignment).
pub fn palette_offset(index: usize, alignment: u32) -> u32 {
    (index as u64 * palette_stride(alignment)) as u32
}

/// Stands a model on `feet`, turned `yaw_deg` counter-clockwise about +Z.
pub fn model_to_world(feet: [f32; 3], yaw_deg: f32) -> BoneMatrix {
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    [
        [cos, -sin, 0., feet[0]],
        [sin, cos, 0., feet[1]],
        [0., 0., 1., feet[2]],
    ]
}

/// `a` after `b`: rotation a.R * b.R, translation a.R * b.t + a.t.
pub fn compose(a: &BoneMatrix, b: &BoneMatrix) -> BoneMatrix {
    let mut out = [[0.; 4]; 3];
    for (row, a_row) in out.iter_mut().zip(a) {
        for (col, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a_row[k] * b[k][col]).sum();
        }
        row[3] += a_row[3];
    }
    out
}

/// `m` applied to the point `p`.
pub fn apply(m: &BoneMatrix, p: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3])
}

/// Writes colour (alpha 1), then compose(world, bone) for each of the first MAX_BONES bones,
/// native-endian f32; bytes past the last bone are zeroed. Panics if `out` is shorter than
/// PALETTE_BLOCK.
pub fn write_block(out: &mut [u8], color: [f32; 3], world: &BoneMatrix, bones: &[BoneMatrix]) {
    let block = &mut out[..PALETTE_BLOCK];
    let floats = [color[0], color[1], color[2], 1.].into_iter().chain(
        bones
            .iter()
            .take(MAX_BONES)
            .flat_map(|bone| compose(world, bone).into_iter().flatten()),
    );
    let mut written = 0;
    for (cell, value) in block.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
        *cell = value.to_ne_bytes();
        written += 4;
    }
    // A block is reused across frames and classes, so stale bones past this rig must go.
    block[written..].fill(0);
}

/// One mesh group: a run of `count` entries of `indices` starting at `first`, drawn with the
/// model's material slot `material`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinGroup {
    pub first: usize,
    pub count: usize,
    pub eyeball: bool,
    pub material: usize,
}

/// A rig mesh's vertex streams and index list, borrowed for packing.
#[derive(Debug, Clone, Copy)]
pub struct SkinParts<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub bone_indices: &'a [[u8; 3]],
    pub bone_weights: &'a [[f32; 3]],
    pub indices: &'a [u16],
    pub groups: &'a [SkinGroup],
    pub uvs: &'a [[f32; 2]],
}

/// Why a rig mesh cannot be packed for skinning.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SkinMeshError {
    #[error("the vertex streams have different lengths")]
    LengthMismatch,
    #[error("the rig has {0} bones, more than a palette holds")]
    TooManyBones(usize),
    #[error("index {0} is past the last vertex")]
    IndexOutOfRange(u16),
    #[error("bone {0} is past the rig's last bone")]
    BoneOutOfRange(u8),
    #[error("group {0} runs past the indices or is not whole triangles")]
    BadGroup(usize),
}

/// A class mesh packed into skinning vertices, with the index ranges to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinMesh {
    vertex_bytes: Vec<u8>,
    indices: Vec<u16>,
    ranges: Vec<Range<u32>>,
    range_materials: Vec<usize>,
}

impl SkinMesh {
    /// Checks `parts` against a rig of `bones` bones and packs it; eyeball groups are left
    /// out and adjacent remaining groups with the same material merge into one draw range.
    pub fn new(parts: &SkinParts<'_>, bones: usize) -> Result<SkinMesh, SkinMeshError> {
        let count = parts.positions.len();
        if [
            parts.normals.len(),
            parts.bone_indices.len(),
            parts.bone_weights.len(),
            parts.uvs.len(),
        ]
        .iter()
        .any(|len| *len != count)
        {
            return Err(SkinMeshError::LengthMismatch);
        }
        if bones > MAX_BONES {
            return Err(SkinMeshError::TooManyBones(bones));
        }
        if let Some(index) = parts.indices.iter().find(|i| usize::from(**i) >= count) {
            return Err(SkinMeshError::IndexOutOfRange(*index));
        }
        // Zero-weight slots are checked too: the shader reads every slot it is given.
        if let Some(bone) = parts
            .bone_indices
            .iter()
            .flatten()
            .find(|b| usize::from(**b) >= bones)
        {
            return Err(SkinMeshError::BoneOutOfRange(*bone));
        }
        let mut ranges: Vec<Range<u32>> = Vec::new();
        let mut range_materials: Vec<usize> = Vec::new();
        for (i, group) in parts.groups.iter().enumerate() {
            let end = group.first.checked_add(group.count);
            if end.is_none_or(|end| end > parts.indices.len()) || group.count % 3 != 0 {
                return Err(SkinMeshError::BadGroup(i));
            }
            if group.eyeball || group.count == 0 {
                continue;
            }
            let range = group.first as u32..(group.first + group.count) as u32;
            let joins = ranges.last().is_some_and(|last| last.end == range.start)
                && range_materials.last() == Some(&group.material);
            match ranges.last_mut() {
                Some(last) if joins => last.end = range.end,
                _ => {
                    ranges.push(range);
                    range_materials.push(group.material);
                }
            }
        }

        let mut vertex_bytes = Vec::with_capacity(count * SKIN_VERTEX_BYTES);
        for v in 0..count {
            let floats = parts.positions[v].into_iter().chain(parts.normals[v]);
            vertex_bytes.extend(floats.flat_map(f32::to_ne_bytes));
            let [b0, b1, b2] = parts.bone_indices[v];
            vertex_bytes.extend([b0, b1, b2, 0]);
            // A weightless vertex would collapse to the origin, so it follows its first bone.
            let mut weights = parts.bone_weights[v];
            if weights == [0.; 3] {
                weights = [1., 0., 0.];
            }
            vertex_bytes.extend(weights.into_iter().flat_map(f32::to_ne_bytes));
            vertex_bytes.extend(parts.uvs[v].into_iter().flat_map(f32::to_ne_bytes));
        }
        Ok(SkinMesh {
            vertex_bytes,
            indices: parts.indices.to_vec(),
            ranges,
            range_materials,
        })
    }

    pub fn vertex_bytes(&self) -> &[u8] {
        &self.vertex_bytes
    }

    pub fn indices(&self) -> &[u16] {
        &self.indices
    }

    /// Index ranges to draw: non-eyeball groups, adjacent ones merged.
    pub fn ranges(&self) -> &[Range<u32>] {
        &self.ranges
    }

    /// The material slot of each entry of `ranges()`.
    pub fn range_materials(&self) -> &[usize] {
        &self.range_materials
    }

    /// Bytes the GPU buffers take: vertices plus indices.
    pub fn gpu_bytes(&self) -> usize {
        self.vertex_bytes.len() + self.indices.len() * size_of::<u16>()
    }

    /// Heap bytes this mesh holds on the CPU side.
    pub fn heap_bytes(&self) -> usize {
        self.vertex_bytes.capacity()
            + self.indices.capacity() * size_of::<u16>()
            + self.ranges.capacity() * size_of::<Range<u32>>()
            + self.range_materials.capacity() * size_of::<usize>()
    }
}
