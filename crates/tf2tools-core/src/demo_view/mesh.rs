//! A BSP's drawable faces as a flat triangle list, brush entities placed where the map puts them.

use std::collections::HashMap;
use std::path::Path;

use super::ray_grid::{CELL, MAX_GRID_ENTRIES, RayGrid};
use crate::error::MapMeshError;
use crate::panic_mark::catching;

/// Most triangles a map may hold before it is refused.
pub const MAX_MAP_TRIANGLES: usize = 1_000_000;
/// Largest `.bsp` file read.
pub const MAX_MAP_BYTES: u64 = 512 * 1024 * 1024;

/// A texture the map draws: its normalized name and its texdata reflectivity.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapMaterial {
    name: String,
    reflectivity: [f32; 3],
}

impl MapMaterial {
    /// Lowercase, `/`-separated material path without a `.vmt` suffix, as `dev/dev_measuregeneric01`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The average color the compiler recorded for the texture, each channel 0..1.
    pub fn reflectivity(&self) -> [f32; 3] {
        self.reflectivity
    }
}

/// A run of vertices that all use one material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MaterialRange {
    material: u32,
    first_vertex: u32,
    vertex_count: u32,
}

impl MaterialRange {
    /// Index into [`MapMesh::materials`].
    pub fn material(&self) -> u32 {
        self.material
    }

    /// The range's first vertex in [`MapMesh::positions`].
    pub fn first_vertex(&self) -> u32 {
        self.first_vertex
    }

    /// Number of vertices in the range, a multiple of three.
    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }
}

/// A map as a triangle list with one flat normal and one texture UV per vertex, ordered by
/// material so each material's triangles form one range.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    materials: Vec<MapMaterial>,
    ranges: Vec<MaterialRange>,
    start: Option<([f32; 3], f32)>,
    grid: Option<RayGrid>,
}

impl MapMesh {
    /// Vertex positions, three per triangle.
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }

    /// One normal per vertex: its face's plane normal.
    pub fn normals(&self) -> &[[f32; 3]] {
        &self.normals
    }

    /// One base-texture UV per vertex, in texture repeats (1.0 is one full texture width).
    pub fn uvs(&self) -> &[[f32; 2]] {
        &self.uvs
    }

    /// Every drawn material once, in order of the first face that uses it.
    pub fn materials(&self) -> &[MapMaterial] {
        &self.materials
    }

    /// Contiguous vertex ranges sorted by material, together covering every vertex.
    pub fn ranges(&self) -> &[MaterialRange] {
        &self.ranges
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.positions.len() / 3
    }

    /// The `(min, max)` corners over every position.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        (min, max)
    }

    /// Origin and yaw in degrees of the first `info_player_teamspawn`, if the map has one.
    pub fn start(&self) -> Option<([f32; 3], f32)> {
        self.start
    }

    /// Distance along unit `dir` to the nearest triangle within `max_distance`; None on a miss,
    /// a bad input (non-finite, |dir| not within 1e-3 of 1, max_distance not > 0) or no grid.
    pub fn ray_hit(&self, origin: [f32; 3], dir: [f32; 3], max_distance: f32) -> Option<f32> {
        let finite = origin.iter().chain(&dir).all(|v| v.is_finite()) && max_distance.is_finite();
        let unit =
            ((dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt() - 1.).abs() <= 1e-3;
        if !(finite && unit && max_distance > 0.) {
            return None;
        }
        self.grid
            .as_ref()?
            .hit(&self.positions, origin, dir, max_distance)
    }

    /// The ray grid's heap bytes; 0 with no grid.
    pub fn grid_bytes(&self) -> usize {
        self.grid.as_ref().map_or(0, RayGrid::heap_bytes)
    }

    /// A mesh over bare positions with zero normals, no start and its grid built.
    #[cfg(test)]
    pub(crate) fn from_positions(positions: Vec<[f32; 3]>) -> MapMesh {
        MapMesh {
            normals: vec![[0.0; 3]; positions.len()],
            uvs: vec![[0.0; 2]; positions.len()],
            materials: Vec::new(),
            ranges: Vec::new(),
            grid: RayGrid::build(&positions, CELL, MAX_GRID_ENTRIES),
            positions,
            start: None,
        }
    }
}

// Parses up to three space-separated floats; a missing or unparsable component is zero.
fn vec3(text: Option<&str>) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (slot, part) in out.iter_mut().zip(text.unwrap_or("").split_whitespace()) {
        *slot = part.parse().unwrap_or(0.0);
    }
    out
}

// Source's AngleMatrix: pitch, yaw, roll in degrees, as three rows.
fn angle_matrix(angles: [f32; 3]) -> [[f32; 3]; 3] {
    let [sp, sy, sr] = angles.map(|a| a.to_radians().sin());
    let [cp, cy, cr] = angles.map(|a| a.to_radians().cos());
    [
        [cp * cy, sr * sp * cy - cr * sy, cr * sp * cy + sr * sy],
        [cp * sy, sr * sp * sy + cr * cy, cr * sp * sy - sr * cy],
        [-sp, sr * cp, cr * cp],
    ]
}

fn rotate(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn is_tools(name: &str) -> bool {
    name.get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("tools/"))
}

// Brush classes the game never draws as solid geometry: triggers, respawn room shells, volumes.
const NEVER_DRAWN: [&str; 13] = [
    "func_respawnroomvisualizer",
    "func_respawnroom",
    "func_nobuild",
    "func_regenerate",
    "func_areaportal",
    "func_areaportalwindow",
    "func_occluder",
    "func_capturezone",
    "func_upgradestation",
    "func_clip_vphysics",
    "func_viscluster",
    "func_dustmotes",
    "func_dustcloud",
];

// An entity whose brush the game leaves out: a trigger, a listed class or rendermode 10 (none).
fn never_drawn(entity: &vbsp::RawEntity) -> bool {
    let class = entity.prop("classname").unwrap_or("");
    class
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("trigger_"))
        || class.eq_ignore_ascii_case("dispenser_touch_trigger")
        || NEVER_DRAWN.iter().any(|c| class.eq_ignore_ascii_case(c))
        || entity.prop("rendermode").map(str::trim) == Some("10")
}

// A texdata name as a material path: lowercase, forward slashes, no `.vmt` suffix.
fn material_name(raw: &str) -> String {
    let name = raw.to_ascii_lowercase().replace('\\', "/");
    name.strip_suffix(".vmt")
        .map_or(name.clone(), str::to_owned)
}

// Base-texture UV of a local (unplaced) point: texel position over texture size.
fn project(info: &vbsp::TextureInfo, data: &vbsp::TextureData, p: [f32; 3]) -> [f32; 2] {
    let axis = |t: [f32; 4]| t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3];
    [
        axis(info.texture_transforms_u) / data.width.max(1) as f32,
        axis(info.texture_transforms_v) / data.height.max(1) as f32,
    ]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

// The undisplaced points of a displacement, x outer and y inner, with vbsp's own arithmetic so
// the floats match its `subdivided_face`. Corners start at the one nearest `start`.
fn displacement_grid(corners: [[f32; 3]; 4], start: [f32; 3], power: u32) -> Vec<[f32; 3]> {
    let length_squared = |v: [f32; 3]| v[0].powf(2.0) + v[1].powf(2.0) + v[2].powf(2.0);
    let first = (0..4)
        .min_by(|&a, &b| {
            let (a, b) = (sub(corners[a], start), sub(corners[b], start));
            length_squared(a)
                .partial_cmp(&length_squared(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(0);
    let mut c = corners;
    c.rotate_left(first);

    let steps = 2usize.pow(power) + 1;
    let step_scale = 1.0 / (steps as f32 - 1.0);
    let edge_intervals = [
        scale(sub(c[1], c[0]), step_scale),
        scale(sub(c[2], c[3]), step_scale),
    ];
    let mut out = Vec::with_capacity(steps * steps);
    for x in 0..steps {
        for y in 0..steps {
            let edge = [
                add(c[0], scale(edge_intervals[0], x as f32)),
                add(c[3], scale(edge_intervals[1], x as f32)),
            ];
            let segment_interval = scale(sub(edge[1], edge[0]), step_scale);
            out.push(add(edge[0], scale(segment_interval, y as f32)));
        }
    }
    out
}

// Per-point values of a displacement grid as triangles, read with vbsp's lookup
// `y * (steps + 1) + x` so positions and UVs land in the same order as its triangulation.
fn triangulate_grid<T: Copy>(points: &[T], power: u32) -> Vec<T> {
    let steps = 2usize.pow(power);
    let index = |x: usize, y: usize| points[y * (steps + 1) + x];
    let mut out = Vec::with_capacity(steps * steps * 6);
    for x in 0..steps {
        for y in 0..steps {
            out.extend([
                index(x, y),
                index(x + 1, y),
                index(x, y + 1),
                index(x + 1, y),
                index(x + 1, y + 1),
                index(x, y + 1),
            ]);
        }
    }
    out
}

// Source caps displacement power at 4; anything larger is corrupt and would allocate wildly.
const MAX_DISPLACEMENT_POWER: u32 = 4;

// A face's triangle corners in vbsp's order, each as (local position, point its UV projects
// from): a fan `[c, b, a]` for a plain face, the displaced grid for a displacement, whose UVs come
// from the flat grid. None for a displacement core cannot rebuild.
fn local_triangles(face: &vbsp::Handle<'_, vbsp::Face>) -> Option<Vec<([f32; 3], [f32; 3])>> {
    let corners: Vec<[f32; 3]> = face
        .vertices()
        .map(|v| [v.position.x, v.position.y, v.position.z])
        .collect();
    let Some(info) = face.displacement() else {
        let mut out = Vec::with_capacity(corners.len().saturating_sub(2) * 3);
        for i in 2..corners.len() {
            out.extend([corners[i], corners[i - 1], corners[0]].map(|p| (p, p)));
        }
        return Some(out);
    };
    let power = u32::try_from(info.power)
        .ok()
        .filter(|p| *p <= MAX_DISPLACEMENT_POWER)?;
    let corners: [[f32; 3]; 4] = corners.try_into().ok()?;
    let s = info.start_position;
    let grid = displacement_grid(corners, [s.x, s.y, s.z], power);
    let offsets: Vec<[f32; 3]> = info
        .displacement_vertices()
        .map(|d| {
            let d = d.displacement();
            [d.x, d.y, d.z]
        })
        .collect();
    if offsets.len() != grid.len() {
        return None;
    }
    let points: Vec<([f32; 3], [f32; 3])> = grid
        .iter()
        .zip(&offsets)
        .map(|(g, d)| (add(*g, *d), *g))
        .collect();
    Some(triangulate_grid(&points, power))
}

// One triangle corner as it enters the mesh: placed position, normal and texture UV.
type Corner = ([f32; 3], [f32; 3], [f32; 2]);

fn build(bsp: &[u8], max_triangles: usize) -> Result<MapMesh, MapMeshError> {
    let bsp = vbsp::Bsp::read(bsp).map_err(|e| MapMeshError::Unreadable(e.to_string()))?;

    // Brush model `*i` belongs to the entity that names it, which places it; None if unnamed.
    let owner = |index: usize| {
        let wanted = format!("*{index}");
        bsp.entities
            .iter()
            .find(|e| e.prop("model") == Some(wanted.as_str()))
    };

    // Faces are gathered in map order with their material, then stably sorted by material so
    // each material's triangles become one contiguous range.
    let mut materials: Vec<MapMaterial> = Vec::new();
    let mut by_name: HashMap<String, u32> = HashMap::new();
    let mut faces: Vec<(u32, Vec<Corner>)> = Vec::new();
    let mut triangles = 0;
    for (index, model) in bsp.models().enumerate() {
        // Model 0 is the world: never skipped and never moved.
        let entity = if index == 0 { None } else { owner(index) };
        if entity.as_ref().is_some_and(never_drawn) {
            continue;
        }
        let (origin, matrix) = entity.map_or(([0.0; 3], angle_matrix([0.0; 3])), |e| {
            (vec3(e.prop("origin")), angle_matrix(vec3(e.prop("angles"))))
        });
        for face in model.faces() {
            let texture = face.texture();
            if !face.is_visible() || is_tools(texture.name()) {
                continue;
            }
            let Some(corners) = local_triangles(&face) else {
                continue;
            };
            let data = texture.texture_data();
            let name = material_name(texture.name());
            let material = *by_name.entry(name.clone()).or_insert_with(|| {
                let r = data.reflectivity;
                materials.push(MapMaterial {
                    name,
                    reflectivity: [r.x, r.y, r.z],
                });
                materials.len() as u32 - 1
            });
            let normal = rotate(&matrix, {
                let n = face.normal();
                [n.x, n.y, n.z]
            });
            let vertices = corners
                .into_iter()
                .map(|(local, flat)| {
                    let p = add(rotate(&matrix, local), origin);
                    (p, normal, project(&texture, &data, flat))
                })
                .collect::<Vec<_>>();
            triangles += vertices.len() / 3;
            if triangles > max_triangles {
                return Err(MapMeshError::TooLarge);
            }
            faces.push((material, vertices));
        }
    }
    faces.sort_by_key(|(material, _)| *material);

    let count = faces.iter().map(|(_, v)| v.len()).sum();
    let (mut positions, mut normals, mut uvs) = (
        Vec::with_capacity(count),
        Vec::with_capacity(count),
        Vec::with_capacity(count),
    );
    let mut ranges: Vec<MaterialRange> = Vec::new();
    for (material, vertices) in faces {
        match ranges.last_mut() {
            Some(r) if r.material == material => r.vertex_count += vertices.len() as u32,
            _ => ranges.push(MaterialRange {
                material,
                first_vertex: positions.len() as u32,
                vertex_count: vertices.len() as u32,
            }),
        }
        for (p, n, uv) in vertices {
            positions.push(p);
            normals.push(n);
            uvs.push(uv);
        }
    }
    if positions.is_empty() {
        return Err(MapMeshError::Empty);
    }

    let start = bsp
        .entities
        .iter()
        .find(|e| e.prop("classname") == Some("info_player_teamspawn"))
        .map(|e| (vec3(e.prop("origin")), vec3(e.prop("angles"))[1]));
    let grid = RayGrid::build(&positions, CELL, MAX_GRID_ENTRIES);
    Ok(MapMesh {
        positions,
        normals,
        uvs,
        materials,
        ranges,
        start,
        grid,
    })
}

fn load_capped(bsp: &[u8], max_triangles: usize) -> Result<MapMesh, MapMeshError> {
    // vbsp unwraps on corrupt indices, so a panic is an unreadable map, not a crash.
    catching(|| build(bsp, max_triangles))
        .unwrap_or_else(|_| Err(MapMeshError::Unreadable("the map reader panicked".into())))
}

/// Builds the mesh of a `.bsp` held in memory. Errors on a map vbsp cannot read (or panics on),
/// a map with nothing drawn, or more than [`MAX_MAP_TRIANGLES`] triangles.
pub fn load_map_mesh(bsp: &[u8]) -> Result<MapMesh, MapMeshError> {
    load_capped(bsp, MAX_MAP_TRIANGLES)
}

/// Reads a `.bsp` file of at most [`MAX_MAP_BYTES`] and builds its mesh.
pub fn load_map_file(path: &Path) -> Result<MapMesh, MapMeshError> {
    load_map_file_capped(path, MAX_MAP_BYTES, MAX_MAP_TRIANGLES)
}

/// [`load_map_file`] with both caps given, so tests need not build a huge map.
#[doc(hidden)]
pub fn load_map_file_capped(
    path: &Path,
    max_bytes: u64,
    max_triangles: usize,
) -> Result<MapMesh, MapMeshError> {
    let unreadable = |e: std::io::Error| MapMeshError::Unreadable(e.to_string());
    if std::fs::metadata(path).map_err(unreadable)?.len() > max_bytes {
        return Err(MapMeshError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    load_capped(&bytes, max_triangles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::ray_grid::{CELL, RayGrid};

    #[test]
    fn the_displacement_grid_matches_vbsps_order() {
        // A power-1 grid over the unit square starting at corner 0: 3x3 points, x-major.
        let corners = [[0., 0., 0.], [2., 0., 0.], [2., 2., 0.], [0., 2., 0.]];
        let grid = displacement_grid(corners, [0., 0., 0.], 1);
        assert_eq!(grid.len(), 9);
        assert_eq!(grid[0], [0., 0., 0.]);
        assert_eq!(grid[1], [0., 1., 0.]); // y steps first within one x
        assert_eq!(grid[3], [1., 0., 0.]);
        assert_eq!(grid[8], [2., 2., 0.]);
    }

    #[test]
    fn grid_triangles_follow_vbsps_lookup() {
        // Power 1: 3x3 points numbered 0..9; vbsp reads point y * 3 + x for cell (x, y).
        let points: Vec<u32> = (0..9).collect();
        let tris = triangulate_grid(&points, 1);
        assert_eq!(tris.len(), 4 * 6);
        assert_eq!(&tris[..6], &[0, 1, 3, 1, 4, 3]);
        assert_eq!(&tris[6..12], &[3, 4, 6, 4, 7, 6]);
    }

    #[test]
    fn a_map_past_the_grid_cap_has_no_ray_test() {
        let p = vec![
            [-1000., -1000., 0.],
            [1000., -1000., 0.],
            [1000., 1000., 0.],
        ];
        let mesh = MapMesh {
            grid: RayGrid::build(&p, CELL, 1),
            normals: vec![[0., 0., 1.]; 3],
            uvs: vec![[0.; 2]; 3],
            materials: Vec::new(),
            ranges: Vec::new(),
            positions: p,
            start: None,
        };
        assert_eq!(mesh.grid_bytes(), 0);
        assert_eq!(mesh.ray_hit([500., -500., 50.], [0., 0., -1.], 96.), None);
        let built = MapMesh::from_positions(mesh.positions.clone());
        assert!(
            built
                .ray_hit([500., -500., 50.], [0., 0., -1.], 96.)
                .is_some()
        );
    }
}
