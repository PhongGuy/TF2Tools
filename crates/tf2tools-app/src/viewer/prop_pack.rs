//! A map's static props as the app sees them, and the CPU packer that lays them out for the GPU.
//!
//! The packer is pure: it validates each model once, appends the valid ones to shared vertex and
//! index bytes, and sorts the drawable instances into one batch per (model, skin).

use std::ops::Range;

use tf2tools_core::MoverPose;

/// Bytes per packed vertex: position, normal (3 f32 each), uv (2 f32).
pub const PROP_VERTEX_BYTES: usize = 32;
/// Bytes per packed instance: three transform rows (4 f32 each), light base u32, 12 B zero.
pub const PROP_INSTANCE_BYTES: usize = 64;
/// The light base of an instance lit by the map's ambient instead of its own vertex lighting.
pub const NO_LIGHT: u32 = u32::MAX;
/// The most bytes a map's packed prop vertices, indices and instances may take on the GPU.
pub const PROP_MESH_BUDGET: u64 = 48 << 20;
/// The most bytes a map's prop vertex lighting may take on the GPU.
pub const PROP_LIGHT_BUDGET: u64 = 16 << 20;
/// The props' own texture budget, kept apart from the model pool weapons share.
pub const PROP_TEXTURE_BUDGET: u64 = 48 << 20;
/// The most distinct prop models a map may pack.
pub const MAX_PROP_MODELS: usize = 512;
/// The most prop instances a map may pack.
pub const MAX_PROP_INSTANCES: usize = 16_384;
/// The most vertices one prop model may hold, so its indices fit in u16.
pub const MAX_PROP_VERTICES: usize = 65_536;

/// A run of a model's indices drawn with one material slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropGroup {
    pub first: u32,
    pub count: u32,
    pub material: usize,
}

/// One prop model's mesh, its indices local to its own vertices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropMesh {
    pub path: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u16>,
    pub groups: Vec<PropGroup>,
}

/// One placed prop: which model, where, which skin and where its vertex lighting starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropPlace {
    pub model: u32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub skin: u8,
    pub light: Option<u32>,
    pub in_sky: bool,
}

/// A map's static props, models and placements, with what the load had to leave out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropScene {
    pub models: Vec<PropMesh>,
    pub instances: Vec<PropPlace>,
    pub lights: Vec<u32>,
    pub ambient: [f32; 3],
    pub missing: usize,
    pub vhv_rejected: usize,
    pub light_over_budget: usize,
}

/// The packed instances of one (model, skin), a contiguous range of the instance records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropBatch {
    pub model: u32,
    pub skin: u8,
    pub instances: Range<u32>,
}

/// Where a packed model starts in the shared vertex and index buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedModel {
    pub first_vertex: u32,
    pub first_index: u32,
    pub groups: Vec<PropGroup>,
}

/// A prop scene laid out as GPU buffer bytes plus the batches that draw them.
#[derive(Debug, Clone, Default)]
pub struct PropPack {
    pub vertex_bytes: Vec<u8>,
    pub index_bytes: Vec<u8>,
    pub instance_bytes: Vec<u8>,
    pub lights: Vec<u32>,
    pub ambient: [f32; 3],
    /// One per scene model; `None` when invalid.
    pub models: Vec<Option<PackedModel>>,
    /// The world's instances, sorted by (model, skin), instances contiguous.
    pub batches: Vec<PropBatch>,
    /// The 3D sky's instances, sorted the same way and packed after every world instance.
    pub sky_batches: Vec<PropBatch>,
    /// The origin of each packed instance.
    pub origins: Vec<[f32; 3]>,
    pub sky: usize,
    pub skipped: usize,
}

impl PropPack {
    /// Packs every valid model back to back (indices model-local u16, the index bytes padded
    /// to a multiple of 4) and every drawable instance, stably sorted by (model, skin).
    /// A model is invalid when its position, normal and uv counts differ, it has more than
    /// MAX_PROP_VERTICES vertices, its index count is not a multiple of 3, an index names a
    /// vertex past its own, a group runs past its indices or its count is not a multiple of 3,
    /// or it lies past MAX_PROP_MODELS. In-sky instances pack into `sky_batches`, after the
    /// world's, and all count in `sky`; instances of a missing or invalid model, or past
    /// MAX_PROP_INSTANCES (world and sky together, in scene order), count in `skipped`. A light whose
    /// range `first..first + vertices` passes `lights` becomes NO_LIGHT.
    pub fn new(scene: &PropScene) -> PropPack {
        let mut pack = PropPack {
            lights: scene.lights.clone(),
            ambient: scene.ambient,
            ..PropPack::default()
        };

        // Each valid model's vertices and indices go on the end of the shared buffers.
        let mut vertices = 0u32;
        let mut indices = 0u32;
        for (i, mesh) in scene.models.iter().enumerate() {
            let packed = (i < MAX_PROP_MODELS && valid(mesh)).then(|| {
                pack_mesh(&mut pack, mesh);
                let placed = PackedModel {
                    first_vertex: vertices,
                    first_index: indices,
                    groups: mesh.groups.clone(),
                };
                vertices += mesh.positions.len() as u32;
                indices += mesh.indices.len() as u32;
                placed
            });
            pack.models.push(packed);
        }
        while !pack.index_bytes.len().is_multiple_of(4) {
            pack.index_bytes.push(0);
        }

        // Keep the first drawable instances up to the cap, world and sky alike, then order each
        // by (model, skin); the sort is stable, so instances of a batch keep their map order.
        let (mut world, mut sky) = (Vec::new(), Vec::new());
        for place in &scene.instances {
            let packed = pack
                .models
                .get(place.model as usize)
                .and_then(Option::as_ref);
            pack.sky += usize::from(place.in_sky);
            if packed.is_none() || world.len() + sky.len() == MAX_PROP_INSTANCES {
                pack.skipped += 1;
            } else if place.in_sky {
                sky.push(place);
            } else {
                world.push(place);
            }
        }
        world.sort_by_key(|place| (place.model, place.skin));
        sky.sort_by_key(|place| (place.model, place.skin));

        // The sky's run follows the world's in the one instance buffer.
        pack.batches = pack_run(&mut pack, scene, &world);
        pack.sky_batches = pack_run(&mut pack, scene, &sky);
        pack
    }

    /// (model, skin) of each world batch, then of each sky batch: the prop texture batch.
    pub fn skin_batch(&self) -> Vec<(u32, u8)> {
        (self.batches.iter().chain(&self.sky_batches))
            .map(|b| (b.model, b.skin))
            .collect()
    }

    /// Vertex plus index bytes.
    pub fn mesh_bytes(&self) -> u64 {
        (self.vertex_bytes.len() + self.index_bytes.len()) as u64
    }

    /// Four bytes per light.
    pub fn light_bytes(&self) -> u64 {
        4 * self.lights.len() as u64
    }

    /// Mesh, light and instance bytes together.
    pub fn gpu_bytes(&self) -> u64 {
        self.mesh_bytes() + self.light_bytes() + self.instance_bytes.len() as u64
    }

    /// One per group of each world and sky batch's model.
    pub fn draws(&self) -> usize {
        (self.batches.iter().chain(&self.sky_batches))
            .filter_map(|b| self.models.get(b.model as usize)?.as_ref())
            .map(|m| m.groups.len())
            .sum()
    }
}

// Writes `places` after the instances already packed, one batch per (model, skin) run.
fn pack_run(pack: &mut PropPack, scene: &PropScene, places: &[&PropPlace]) -> Vec<PropBatch> {
    let mut batches: Vec<PropBatch> = Vec::new();
    for place in places {
        let i = pack.origins.len() as u32;
        let vertex_count = scene.models[place.model as usize].positions.len() as u64;
        write_instance(pack, place, vertex_count);
        match batches.last_mut() {
            Some(batch) if (batch.model, batch.skin) == (place.model, place.skin) => {
                batch.instances.end = i + 1;
            }
            _ => batches.push(PropBatch {
                model: place.model,
                skin: place.skin,
                instances: i..i + 1,
            }),
        }
    }
    batches
}

// A model is drawable only when every index and group stays inside its own data.
fn valid(mesh: &PropMesh) -> bool {
    let vertices = mesh.positions.len();
    let indices = mesh.indices.len() as u64;
    vertices == mesh.normals.len()
        && vertices == mesh.uvs.len()
        && vertices <= MAX_PROP_VERTICES
        && indices.is_multiple_of(3)
        && mesh.indices.iter().all(|&i| usize::from(i) < vertices)
        && mesh.groups.iter().all(|g| {
            g.count.is_multiple_of(3) && u64::from(g.first) + u64::from(g.count) <= indices
        })
}

fn pack_mesh(pack: &mut PropPack, mesh: &PropMesh) {
    for ((position, normal), uv) in mesh.positions.iter().zip(&mesh.normals).zip(&mesh.uvs) {
        for value in position.iter().chain(normal).chain(uv) {
            pack.vertex_bytes.extend_from_slice(&value.to_ne_bytes());
        }
    }
    for index in &mesh.indices {
        pack.index_bytes.extend_from_slice(&index.to_ne_bytes());
    }
}

// One 64 B record: the model-to-map rows, the light base (checked in u64 so it cannot wrap),
// then zero padding.
fn write_instance(pack: &mut PropPack, place: &PropPlace, vertex_count: u64) {
    let rows = MoverPose::new(0, place.origin, place.angles).matrix();
    for value in rows.iter().flatten() {
        pack.instance_bytes.extend_from_slice(&value.to_ne_bytes());
    }
    let base = place
        .light
        .filter(|&first| u64::from(first) + vertex_count <= pack.lights.len() as u64)
        .unwrap_or(NO_LIGHT);
    pack.instance_bytes.extend_from_slice(&base.to_ne_bytes());
    pack.instance_bytes.extend_from_slice(&[0; 12]);
    pack.origins.push(place.origin);
}
