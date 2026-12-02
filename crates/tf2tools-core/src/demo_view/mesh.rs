//! A BSP's drawable faces as a flat triangle list, brush entities placed where the map puts them.

use std::collections::HashMap;
use std::path::Path;

use super::areas::MapAreas;
use super::lumps::{LUMP_FACES_HDR, LUMP_LIGHTING, MAX_LUMP_BYTES, lump_len, read_lump};
use super::placement::{SkyCamera, sky_camera};
use super::ray_grid::{CELL, MAX_GRID_ENTRIES, RayGrid};
use super::tracks::MoverPose;
use crate::error::MapMeshError;
use crate::panic_mark::catching;

/// Most triangles a map may hold before it is refused.
pub const MAX_MAP_TRIANGLES: usize = 1_000_000;
/// Largest `.bsp` file read.
pub const MAX_MAP_BYTES: u64 = 512 * 1024 * 1024;

/// Brush entity classes that move in play; their models are drawn per pose, not baked.
const MOVING_CLASSES: [&str; 12] = [
    "func_door",
    "func_door_rotating",
    "func_movelinear",
    "func_tracktrain",
    "func_train",
    "func_rotating",
    "func_plat",
    "func_platrot",
    "func_water_analog",
    "func_button",
    "func_rot_button",
    "momentary_rot_button",
];

/// A moving brush model `*N` kept out of the static mesh, in the model's own coordinates.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MoverPart {
    model: u32,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    lightmap_uvs: Vec<[f32; 2]>,
    ranges: Vec<MaterialRange>,
    rest: MoverPose,
}

impl MoverPart {
    /// The brush model number N of the map's `*N`.
    pub fn model(&self) -> u32 {
        self.model
    }

    /// Model-local vertex positions, three per triangle.
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }

    /// One model-local normal per vertex: its face's plane normal.
    pub fn normals(&self) -> &[[f32; 3]] {
        &self.normals
    }

    /// One base-texture UV per vertex, in texture repeats, from the model-local corners.
    pub fn uvs(&self) -> &[[f32; 2]] {
        &self.uvs
    }

    /// One lightmap UV per vertex in the map's atlas; an unlit face samples the white tile's
    /// centre; all zero with no layout.
    pub fn lightmap_uvs(&self) -> &[[f32; 2]] {
        &self.lightmap_uvs
    }

    /// The part's vertices as contiguous ranges sorted by material; `material()` indexes
    /// [`MapMesh::materials`], `first_vertex()` counts from the part's first vertex.
    pub fn ranges(&self) -> &[MaterialRange] {
        &self.ranges
    }

    /// Where the map places the model before anything moves it.
    pub fn rest(&self) -> MoverPose {
        self.rest
    }
}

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

    /// The range's first vertex in [`MapMesh::positions`], or in its [`MoverPart`]'s own.
    pub fn first_vertex(&self) -> u32 {
        self.first_vertex
    }

    /// Number of vertices in the range, a multiple of three.
    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }
}

/// One lit face's rectangle in the lightmap atlas, inside a one-texel border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct LightTile {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    face: u32,
    offset: u32,
    styles: u8,
    bumped: bool,
}

impl LightTile {
    /// Left edge of the tile's luxels in atlas texels.
    pub fn x(&self) -> u32 {
        self.x
    }

    /// Top edge of the tile's luxels in atlas texels.
    pub fn y(&self) -> u32 {
        self.y
    }

    /// Luxels across: the face's lightmap width plus one.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Luxels down: the face's lightmap height plus one.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The face's index in the faces lump; `u32::MAX` for the white tile.
    pub fn face(&self) -> u32 {
        self.face
    }

    /// Byte offset of the face's samples in the LDR lighting lump.
    pub fn offset(&self) -> u32 {
        self.offset
    }

    /// Number of light style slots read, up to the first unused (255) slot.
    pub fn styles(&self) -> u8 {
        self.styles
    }

    /// Whether the face carries bumped lightmaps (texinfo flag 0x800).
    pub fn bumped(&self) -> bool {
        self.bumped
    }

    /// A tile with every field given, for the atlas fill tests.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)] // a test constructor taking every field
    pub(crate) fn for_test(
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        face: u32,
        offset: u32,
        styles: u8,
        bumped: bool,
    ) -> LightTile {
        LightTile {
            x,
            y,
            width,
            height,
            face,
            offset,
            styles,
            bumped,
        }
    }
}

/// Where every lit face's lightmap sits in one square atlas, plus a reserved white tile.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LightmapLayout {
    side: u32,
    white: LightTile,
    tiles: Vec<LightTile>,
}

impl LightmapLayout {
    /// The atlas side in texels: 512, 1024 or 2048.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// A 2x2 tile the caller fills with neutral light, sampled by every unlit face.
    pub fn white(&self) -> &LightTile {
        &self.white
    }

    /// One tile per lit drawn face, in face order.
    pub fn tiles(&self) -> &[LightTile] {
        &self.tiles
    }

    /// A layout of `side` holding `tiles`, with the white tile at the origin.
    #[cfg(test)]
    pub(crate) fn for_test(side: u32, tiles: Vec<LightTile>) -> LightmapLayout {
        let white = LightTile::for_test(1, 1, 2, 2, u32::MAX, 0, 0, false);
        LightmapLayout { side, white, tiles }
    }
}

/// A map as a triangle list with one flat normal and one texture UV per vertex, ordered by
/// material so each material's triangles form one range. The 3D skybox's faces follow the
/// world's in the same buffers, under their own ranges.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    lightmap_uvs: Vec<[f32; 2]>,
    lightmap: Option<LightmapLayout>,
    materials: Vec<MapMaterial>,
    ranges: Vec<MaterialRange>,
    sky_ranges: Vec<MaterialRange>,
    world_end: usize,
    sky_camera: Option<SkyCamera>,
    sky_name: Option<String>,
    start: Option<([f32; 3], f32)>,
    grid: Option<RayGrid>,
    movers: Vec<MoverPart>,
    hdr: bool,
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

    /// One lightmap UV per vertex, normalised into the atlas; all zero with no layout.
    pub fn lightmap_uvs(&self) -> &[[f32; 2]] {
        &self.lightmap_uvs
    }

    /// The lightmap atlas layout; None when no drawn face is lit or the tiles exceed 2048.
    pub fn lightmap_layout(&self) -> Option<&LightmapLayout> {
        self.lightmap.as_ref()
    }

    /// Every drawn material once, in order of the first face that uses it, moving parts' included.
    pub fn materials(&self) -> &[MapMaterial] {
        &self.materials
    }

    /// The world's contiguous vertex ranges sorted by material; with [`Self::sky_ranges`] they
    /// cover every vertex.
    pub fn ranges(&self) -> &[MaterialRange] {
        &self.ranges
    }

    /// Ranges of the faces in the sky camera's area, by material, after every world range.
    pub fn sky_ranges(&self) -> &[MaterialRange] {
        &self.sky_ranges
    }

    /// The sky camera, when the map has a valid one standing in an area; None draws no 3D sky.
    pub fn sky_camera(&self) -> Option<SkyCamera> {
        self.sky_camera
    }

    /// Worldspawn's sky name, cleaned as `sky_name_of` does.
    pub fn sky_name(&self) -> Option<&str> {
        self.sky_name.as_deref()
    }

    /// The moving brush models, by ascending model number; none of them is in [`Self::positions`].
    pub fn movers(&self) -> &[MoverPart] {
        &self.movers
    }

    /// The moving part drawn for brush model `*model`, if it is one.
    pub fn mover(&self, model: u32) -> Option<&MoverPart> {
        let at = self.movers.binary_search_by_key(&model, |p| p.model).ok()?;
        self.movers.get(at)
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.positions.len() / 3
    }

    /// The `(min, max)` corners over every world position; the 3D skybox is left out.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &self.positions[..self.world_end] {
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

    /// Distance along unit `dir` to the nearest world triangle within `max_distance`; None on a
    /// miss, a bad input (non-finite, |dir| not within 1e-3 of 1, max_distance not > 0) or no grid.
    pub fn ray_hit(&self, origin: [f32; 3], dir: [f32; 3], max_distance: f32) -> Option<f32> {
        let finite = origin.iter().chain(&dir).all(|v| v.is_finite()) && max_distance.is_finite();
        let unit =
            ((dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt() - 1.).abs() <= 1e-3;
        if !(finite && unit && max_distance > 0.) {
            return None;
        }
        self.grid
            .as_ref()?
            .hit(&self.positions[..self.world_end], origin, dir, max_distance)
    }

    /// The ray grid's heap bytes; 0 with no grid.
    pub fn grid_bytes(&self) -> usize {
        self.grid.as_ref().map_or(0, RayGrid::heap_bytes)
    }

    /// Whether its lighting came from the HDR faces lump, as an HDR-only compile's does.
    pub fn hdr_lighting(&self) -> bool {
        self.hdr
    }

    /// A mesh over bare positions with zero normals, no start and its grid built.
    #[cfg(test)]
    pub(crate) fn from_positions(positions: Vec<[f32; 3]>) -> MapMesh {
        MapMesh {
            normals: vec![[0.0; 3]; positions.len()],
            uvs: vec![[0.0; 2]; positions.len()],
            lightmap_uvs: vec![[0.0; 2]; positions.len()],
            lightmap: None,
            materials: Vec::new(),
            ranges: Vec::new(),
            sky_ranges: Vec::new(),
            world_end: positions.len(),
            sky_camera: None,
            sky_name: None,
            grid: RayGrid::build(&positions, CELL, MAX_GRID_ENTRIES),
            positions,
            start: None,
            movers: Vec::new(),
            hdr: false,
        }
    }
}

/// How far past a face's centroid, along its normal, its area is probed.
const SKY_PROBE: f32 = 1.0;

/// The mean of `vertices` plus SKY_PROBE along `normal`; None when empty.
fn face_probe(vertices: &[[f32; 3]], normal: [f32; 3]) -> Option<[f32; 3]> {
    if vertices.is_empty() {
        return None;
    }
    let count = vertices.len() as f32;
    let sum = vertices.iter().fold([0.0f32; 3], |acc, v| {
        [acc[0] + v[0], acc[1] + v[1], acc[2] + v[2]]
    });
    Some(std::array::from_fn(|i| {
        sum[i] / count + normal[i] * SKY_PROBE
    }))
}

/// `origin` when it parses to three finite numbers, else the centre of mins..maxs.
fn entity_probe(origin: Option<&str>, mins: [f32; 3], maxs: [f32; 3]) -> [f32; 3] {
    // Unlike `vec3`, a missing or bad part is no origin at all, so the bounds decide.
    let parsed: Option<Vec<f32>> = origin.map(|text| {
        text.split_whitespace()
            .map(|part| part.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect::<Option<Vec<f32>>>()
            .unwrap_or_default()
    });
    match parsed.as_deref() {
        Some(&[x, y, z]) => [x, y, z],
        _ => std::array::from_fn(|i| (mins[i] + maxs[i]) / 2.0),
    }
}

/// Lowercased, 1..=64 chars of [a-z0-9_-]; else None. `sky.rs` reuses it.
pub(super) fn sky_name_of(raw: Option<&str>) -> Option<String> {
    let name = raw?.to_ascii_lowercase();
    let plain = name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    (plain && (1..=64).contains(&name.len())).then_some(name)
}

/// The camera and its area when both exist: None for no camera, no readable areas (a bad
/// leaf lump) or a camera in a solid leaf.
fn sky_area(areas: Option<&MapAreas>, camera: Option<SkyCamera>) -> Option<(SkyCamera, u16)> {
    let camera = camera?;
    Some((camera, areas?.area_at(camera.origin)?))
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
pub(crate) fn angle_matrix(angles: [f32; 3]) -> [[f32; 3]; 3] {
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

// Lightmap luxel coordinate of a local point, measured from the face's lightmap mins.
fn luxel(info: &vbsp::TextureInfo, mins: [i32; 2], p: [f32; 3]) -> [f32; 2] {
    let axis = |t: [f32; 4]| t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3];
    [
        axis(info.light_map_scale) - mins[0] as f32,
        axis(info.light_map_transform) - mins[1] as f32,
    ]
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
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
    let c = corners_from(corners, start);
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

// A displacement's corners rotated so the one nearest `start` comes first, as vbsp does.
fn corners_from(corners: [[f32; 3]; 4], start: [f32; 3]) -> [[f32; 3]; 4] {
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
    c
}

// Luxel coordinates over a displacement grid, bilinear between the rotated corners' own
// coordinates at `(x, y) / 2^power`, x outer like `displacement_grid`.
fn luxel_grid(c: [[f32; 2]; 4], power: u32) -> Vec<[f32; 2]> {
    let steps = 2usize.pow(power);
    let mut out = Vec::with_capacity((steps + 1) * (steps + 1));
    for x in 0..=steps {
        let fx = x as f32 / steps as f32;
        let edge = [lerp2(c[0], c[1], fx), lerp2(c[3], c[2], fx)];
        for y in 0..=steps {
            out.push(lerp2(edge[0], edge[1], y as f32 / steps as f32));
        }
    }
    out
}

// Luxel coordinates over a displacement grid, x outer like `displacement_grid`. A displacement's
// lightmap is not projected: it spans the face's `size` from the start corner, u along the
// corner 0 -> 3 edge and v along 0 -> 1, as Valve's `CalcLuxelCoords` lays it out.
fn displacement_luxels(size: [i32; 2], power: u32) -> Vec<[f32; 2]> {
    let [u, v] = size.map(|s| s as f32);
    luxel_grid([[0.0, 0.0], [0.0, v], [u, v], [u, 0.0]], power)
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

// One local triangle corner: its position, the point its texture UV projects from and its
// lightmap luxel coordinate.
type Local = ([f32; 3], [f32; 3], [f32; 2]);

// A face's triangle corners in vbsp's order: a fan `[c, b, a]` for a plain face, the displaced
// grid for a displacement, whose texture UVs come from the flat grid and whose luxels are
// interpolated from its corners. None for a plain face with under three corners or a
// displacement core cannot rebuild.
fn local_triangles(face: &vbsp::Handle<'_, vbsp::Face>) -> Option<Vec<Local>> {
    let corners: Vec<[f32; 3]> = face
        .vertices()
        .map(|v| [v.position.x, v.position.y, v.position.z])
        .collect();
    let texture = face.texture();
    let mins = face.light_map_texture_min;
    let Some(info) = face.displacement() else {
        if corners.len() < 3 {
            return None;
        }
        let mut out = Vec::with_capacity(corners.len().saturating_sub(2) * 3);
        for i in 2..corners.len() {
            out.extend(
                [corners[i], corners[i - 1], corners[0]].map(|p| (p, p, luxel(&texture, mins, p))),
            );
        }
        return Some(out);
    };
    let power = u32::try_from(info.power)
        .ok()
        .filter(|p| *p <= MAX_DISPLACEMENT_POWER)?;
    let corners: [[f32; 3]; 4] = corners.try_into().ok()?;
    let s = info.start_position;
    let start = [s.x, s.y, s.z];
    // vbsp sums the vertex range in i32, so a hostile start past the end skips the face.
    info.displacement_vertex_start
        .checked_add(info.vertex_count())?;
    let grid = displacement_grid(corners, start, power);
    let luxels = displacement_luxels(face.light_map_texture_size, power);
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
    let points: Vec<Local> = grid
        .iter()
        .zip(&offsets)
        .zip(&luxels)
        .map(|((g, d), l)| (add(*g, *d), *g, *l))
        .collect();
    Some(triangulate_grid(&points, power))
}

// Atlas sides tried in turn; a map whose tiles fit none of them gets no lightmap.
const ATLAS_SIDES: [u32; 3] = [512, 1024, 2048];
// Largest lightmap size a lit face may give; its tile is one luxel larger each way.
const MAX_LIGHTMAP_SIZE: u32 = 256;

// Shelf-packs luxel rectangles, each inside a one-texel border, into the smallest atlas side
// that holds them all. The first rect goes first (the white tile), the rest tallest first with
// ties in input order. Returns the side and each rect's luxel origin in input order.
fn pack(sizes: &[(u32, u32)]) -> Option<(u32, Vec<(u32, u32)>)> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    if let Some(rest) = order.get_mut(1..) {
        rest.sort_by_key(|&i| std::cmp::Reverse(sizes[i].1));
    }
    ATLAS_SIDES.into_iter().find_map(|side| {
        let mut at = vec![(0, 0); sizes.len()];
        let (mut x, mut y, mut shelf) = (0u32, 0u32, 0u32);
        for &i in &order {
            let (w, h) = (sizes[i].0 + 2, sizes[i].1 + 2);
            if x + w > side {
                (x, y, shelf) = (0, y + shelf, 0);
            }
            if w > side || y + h > side {
                return None;
            }
            at[i] = (x + 1, y + 1);
            x += w;
            shelf = shelf.max(h);
        }
        Some((side, at))
    })
}

// Style slots in use: Source stops reading at the first unused (255) slot.
fn style_count(styles: [u8; 4]) -> u8 {
    styles.iter().take_while(|s| **s != 255).count() as u8
}

// Bytes of one face record, in the faces lump and in FacesHdr alike.
const FACE_BYTES: usize = 56;

// The styles and light offset of face `index` in a FacesHdr lump; None past its end.
fn hdr_lighting(faces_hdr: &[u8], index: u32) -> Option<([u8; 4], i32)> {
    let start = usize::try_from(index).ok()?.checked_mul(FACE_BYTES)?;
    let record = faces_hdr.get(start..start.checked_add(FACE_BYTES)?)?;
    let styles = record[16..20].try_into().ok()?;
    let offset = i32::from_le_bytes(record[20..24].try_into().ok()?);
    Some((styles, offset))
}

// A drawn face's tile before packing, or None when the face has no usable lightmap: no light
// offset, every style slot unused, or a size outside 0..=256. An LDR-unlit face of an HDR-only
// map (`faces_hdr` given) takes its styles and offset from its HDR record; sizes match in both.
fn light_tile(
    face: &vbsp::Handle<'_, vbsp::Face>,
    index: u32,
    faces_hdr: Option<&[u8]>,
) -> Option<LightTile> {
    let ldr_lit = face.light_offset >= 0 && face.styles[0] != 255;
    let (styles, offset) = match faces_hdr {
        Some(faces_hdr) if !ldr_lit => hdr_lighting(faces_hdr, index)?,
        _ => (face.styles, face.light_offset),
    };
    let offset = u32::try_from(offset).ok()?;
    let styles = style_count(styles);
    if styles == 0 {
        return None;
    }
    let size = |v: i32| {
        u32::try_from(v)
            .ok()
            .filter(|v| *v <= MAX_LIGHTMAP_SIZE)
            .map(|v| v + 1)
    };
    let [width, height] = face.light_map_texture_size;
    Some(LightTile {
        x: 0,
        y: 0,
        width: size(width)?,
        height: size(height)?,
        face: index,
        offset,
        styles,
        bumped: face.texture().flags.contains(vbsp::TextureFlags::BUMPLIGHT),
    })
}

// Packs the white tile and every lit face's tile, world first; None with no lit face or when
// even the world's tiles fit no side. Movers' tiles that push past every side are left out, so
// their faces sample the white tile while the world stays lit.
fn layout(world: Vec<LightTile>, movers: Vec<LightTile>) -> Option<LightmapLayout> {
    if world.is_empty() && movers.is_empty() {
        return None;
    }
    let mut all = world.clone();
    all.extend(movers);
    pack_tiles(all).or_else(|| pack_tiles(world).filter(|l| !l.tiles.is_empty()))
}

// Places the white tile and `tiles` in the smallest side that holds them.
fn pack_tiles(mut tiles: Vec<LightTile>) -> Option<LightmapLayout> {
    let mut sizes = vec![(2, 2)];
    sizes.extend(tiles.iter().map(|t| (t.width, t.height)));
    let (side, at) = pack(&sizes)?;
    for (tile, (x, y)) in tiles.iter_mut().zip(&at[1..]) {
        (tile.x, tile.y) = (*x, *y);
    }
    let white = LightTile {
        x: at[0].0,
        y: at[0].1,
        width: 2,
        height: 2,
        face: u32::MAX,
        offset: 0,
        styles: 0,
        bumped: false,
    };
    Some(LightmapLayout { side, white, tiles })
}

// One triangle corner as it enters the mesh: placed position, normal, texture UV and luxel
// coordinate within its face's lightmap.
type Corner = ([f32; 3], [f32; 3], [f32; 2], [f32; 2]);
// A moving part's face held until the atlas exists: its material, lightmap tile and corners.
type HeldFace = (u32, Option<usize>, Vec<Corner>);

// The rest pose of brush model `*index` when its owning entity has a moving class.
fn mover_rest(index: usize, entity: &vbsp::RawEntity) -> Option<MoverPose> {
    let class = entity.prop("classname")?;
    let model = u32::try_from(index).ok()?;
    let moving = MOVING_CLASSES.iter().any(|c| class.eq_ignore_ascii_case(c));
    moving.then(|| {
        MoverPose::new(
            model,
            vec3(entity.prop("origin")),
            vec3(entity.prop("angles")),
        )
    })
}

fn build(bytes: &[u8], max_triangles: usize) -> Result<MapMesh, MapMeshError> {
    // An HDR-only compile leaves the LDR lighting lump empty and lights only the FacesHdr
    // copy, so its tiles come from there; a FacesHdr that will not read leaves the map unlit.
    let faces_hdr = (lump_len(bytes, LUMP_LIGHTING) == Some(0))
        .then(|| read_lump(bytes, LUMP_FACES_HDR, MAX_LUMP_BYTES).unwrap_or_default());
    let bsp = vbsp::Bsp::read(bytes).map_err(|e| MapMeshError::Unreadable(e.to_string()))?;

    // A point is sky when it stands in the sky camera's area; with no usable camera nothing is.
    let areas = MapAreas::read(bytes, &bsp);
    let sky = sky_area(areas.as_ref(), sky_camera(&bsp));
    let in_sky = |point: [f32; 3]| {
        sky.zip(areas.as_ref())
            .is_some_and(|((_, area), areas)| areas.area_at(point) == Some(area))
    };

    // Brush model `*i` belongs to the entity that names it, which places it; None if unnamed.
    let owner = |index: usize| {
        let wanted = format!("*{index}");
        bsp.entities
            .iter()
            .find(|e| e.prop("model") == Some(wanted.as_str()))
    };

    // Faces are gathered in map order with their material, then stably sorted by material so
    // each material's triangles become one contiguous range. Moving brushes go to `movers`.
    let mut materials: Vec<MapMaterial> = Vec::new();
    let mut by_name: HashMap<String, u32> = HashMap::new();
    // Each face keeps whether it is sky and the index of its lightmap tile, if lit, to place its
    // luxels once packed.
    let mut faces: Vec<(bool, u32, Option<usize>, Vec<Corner>)> = Vec::new();
    // World tiles and movers' tiles are kept apart so the atlas can drop the movers' alone.
    let (mut tiles, mut mover_tiles): (Vec<LightTile>, Vec<LightTile>) = (Vec::new(), Vec::new());
    // A moving part holds its faces until the atlas exists, then becomes vertices and ranges.
    let mut movers: Vec<(MoverPart, Vec<HeldFace>)> = Vec::new();
    let mut triangles = 0;
    for (index, model) in bsp.models().enumerate() {
        // Model 0 is the world: never skipped and never moved.
        let entity = if index == 0 { None } else { owner(index) };
        if entity.as_ref().is_some_and(never_drawn) {
            continue;
        }
        // A moving brush keeps its own coordinates; the entity's placement is its rest pose.
        let mut part = entity
            .as_ref()
            .and_then(|e| mover_rest(index, e))
            .map(|rest| {
                let part = MoverPart {
                    model: rest.model(),
                    positions: Vec::new(),
                    normals: Vec::new(),
                    uvs: Vec::new(),
                    lightmap_uvs: Vec::new(),
                    ranges: Vec::new(),
                    rest,
                };
                (part, Vec::new())
            });
        let (origin, matrix) = match entity.as_ref() {
            Some(e) if part.is_none() => {
                (vec3(e.prop("origin")), angle_matrix(vec3(e.prop("angles"))))
            }
            _ => ([0.0; 3], angle_matrix([0.0; 3])),
        };
        // A static brush entity is sky or world as a whole, by its origin or bounds centre;
        // unowned models are probed face by face like the world.
        let model_sky = match entity.as_ref() {
            Some(e) if part.is_none() => Some(in_sky(entity_probe(
                e.prop("origin"),
                [model.mins.x, model.mins.y, model.mins.z],
                [model.maxs.x, model.maxs.y, model.maxs.z],
            ))),
            _ => None,
        };
        for (k, face) in model.faces().enumerate() {
            let texture = face.texture();
            if !face.is_visible() || is_tools(texture.name()) {
                continue;
            }
            let Some(corners) = local_triangles(&face) else {
                continue;
            };
            let normal = rotate(&matrix, {
                let n = face.normal();
                [n.x, n.y, n.z]
            });
            triangles += corners.len() / 3;
            if triangles > max_triangles {
                return Err(MapMeshError::TooLarge);
            }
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
            let vertices = corners
                .into_iter()
                .map(|(local, flat, luxel)| {
                    let p = add(rotate(&matrix, local), origin);
                    (p, normal, project(&texture, &data, flat), luxel)
                })
                .collect::<Vec<_>>();
            // A face index that does not fit stays unlit rather than naming a bogus face.
            let index = u32::try_from(model.first_face)
                .ok()
                .and_then(|first| first.checked_add(u32::try_from(k).ok()?));
            let tile = index
                .and_then(|i| light_tile(&face, i, faces_hdr.as_deref()))
                .map(|t| {
                    let list = if part.is_some() {
                        &mut mover_tiles
                    } else {
                        &mut tiles
                    };
                    list.push(t);
                    list.len() - 1
                });
            // A mover's face is textured and lit like the world's but never sky, so it skips
            // the probe and stays out of `faces`.
            if let Some((_, held)) = part.as_mut() {
                held.push((material, tile, vertices));
                continue;
            }
            let sky = model_sky.unwrap_or_else(|| {
                let placed: Vec<[f32; 3]> = vertices.iter().map(|v| v.0).collect();
                face_probe(&placed, normal).is_some_and(in_sky)
            });
            faces.push((sky, material, tile, vertices));
        }
        movers.extend(part.filter(|(_, held)| !held.is_empty()));
    }
    // A camera whose area would take every face is no skybox, so the whole map stays world.
    let sky_camera = match faces.iter().any(|f| !f.0) {
        true => sky.map(|(camera, _)| camera),
        false => {
            faces.iter_mut().for_each(|f| f.0 = false);
            None
        }
    };
    faces.sort_by_key(|(sky, material, _, _)| (*sky, *material));
    let world_tiles = tiles.len();
    let lightmap = layout(tiles, mover_tiles);

    // A lit face's luxel lands at its texel centre inside its tile; an unlit face samples the
    // white tile's centre, as does a mover whose tile was left out; with no atlas the value is
    // never read.
    let place = |tile: Option<usize>, [s, t]: [f32; 2]| -> [f32; 2] {
        let Some(layout) = &lightmap else {
            return [0.0; 2];
        };
        let side = layout.side as f32;
        match tile.and_then(|i| layout.tiles.get(i)) {
            Some(tile) => [
                (tile.x as f32 + s + 0.5) / side,
                (tile.y as f32 + t + 0.5) / side,
            ],
            None => [
                (layout.white.x as f32 + 1.0) / side,
                (layout.white.y as f32 + 1.0) / side,
            ],
        }
    };

    // Each part's faces become one run per material, their luxels placed in the same atlas.
    let movers: Vec<MoverPart> = movers
        .into_iter()
        .map(|(mut part, mut held)| {
            held.sort_by_key(|(material, _, _)| *material);
            for (material, tile, vertices) in held {
                match part.ranges.last_mut() {
                    Some(r) if r.material == material => r.vertex_count += vertices.len() as u32,
                    _ => part.ranges.push(MaterialRange {
                        material,
                        first_vertex: part.positions.len() as u32,
                        vertex_count: vertices.len() as u32,
                    }),
                }
                for (p, n, uv, luxel) in vertices {
                    part.positions.push(p);
                    part.normals.push(n);
                    part.uvs.push(uv);
                    part.lightmap_uvs
                        .push(place(tile.map(|i| world_tiles + i), luxel));
                }
            }
            part
        })
        .collect();

    let count = faces.iter().map(|(_, _, _, v)| v.len()).sum();
    let (mut positions, mut normals, mut uvs, mut lightmap_uvs) = (
        Vec::with_capacity(count),
        Vec::with_capacity(count),
        Vec::with_capacity(count),
        Vec::with_capacity(count),
    );
    let mut ranges: Vec<MaterialRange> = Vec::new();
    let mut sky_ranges: Vec<MaterialRange> = Vec::new();
    let mut world_end = 0;
    for (sky, material, tile, vertices) in faces {
        let ranges = if sky { &mut sky_ranges } else { &mut ranges };
        match ranges.last_mut() {
            Some(r) if r.material == material => r.vertex_count += vertices.len() as u32,
            _ => ranges.push(MaterialRange {
                material,
                first_vertex: positions.len() as u32,
                vertex_count: vertices.len() as u32,
            }),
        }
        for (p, n, uv, luxel) in vertices {
            positions.push(p);
            normals.push(n);
            uvs.push(uv);
            lightmap_uvs.push(place(tile, luxel));
        }
        if !sky {
            world_end = positions.len();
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
    let sky_name = sky_name_of(
        bsp.entities
            .iter()
            .find(|e| e.prop("classname") == Some("worldspawn"))
            .and_then(|e| e.prop("skyname")),
    );
    let grid = RayGrid::build(&positions[..world_end], CELL, MAX_GRID_ENTRIES);
    Ok(MapMesh {
        positions,
        normals,
        uvs,
        lightmap_uvs,
        lightmap,
        materials,
        ranges,
        sky_ranges,
        world_end,
        sky_camera,
        sky_name,
        start,
        grid,
        movers,
        hdr: faces_hdr.is_some(),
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
    use crate::demo_view::areas::{AreaNode, MapAreas};
    use crate::demo_view::placement::SkyCamera;
    use crate::demo_view::ray_grid::{CELL, RayGrid};
    use crate::demo_view::test_support::{BspOptions, Split, bsp};

    #[test]
    fn the_writer_puts_the_split_where_asked_and_names_the_sky() {
        let map = bsp(&BspOptions {
            split: Some(Split { back_solid: false }),
            split_dist: 90.0,
            sky_name: Some("sky_x"),
            ..BspOptions::default()
        });
        let parsed = vbsp::Bsp::read(&map).unwrap();
        let areas = MapAreas::read(&map, &parsed).unwrap();
        assert_eq!(
            (areas.area_at([91., 0., 0.]), areas.area_at([89., 0., 0.])),
            (Some(1), Some(2))
        );
        let world = parsed
            .entities
            .iter()
            .find(|e| e.prop("classname") == Some("worldspawn"))
            .unwrap();
        assert_eq!(world.prop("skyname"), Some("sky_x"));
        let unnamed = vbsp::Bsp::read(&bsp(&BspOptions::default())).unwrap();
        assert!(unnamed.entities.iter().all(|e| e.prop("skyname").is_none()));
    }

    #[test]
    fn no_readable_areas_or_no_camera_area_means_no_sky() {
        // Plane x = 0: leaf 0 in front is area 3, leaf 1 behind is solid.
        let node = AreaNode {
            normal: [1., 0., 0.],
            dist: 0.,
            children: [-1, -2],
        };
        let areas = MapAreas::from_parts(vec![Some(3), None], vec![node]);
        let camera = SkyCamera {
            origin: [1., 0., 0.],
            scale: 16.,
        };
        assert_eq!(sky_area(Some(&areas), Some(camera)), Some((camera, 3)));
        assert_eq!(
            sky_area(None, Some(camera)),
            None,
            "an unreadable leaf lump"
        );
        assert_eq!(sky_area(Some(&areas), None), None);
        let in_solid = SkyCamera {
            origin: [-1., 0., 0.],
            scale: 16.,
        };
        assert_eq!(
            sky_area(Some(&areas), Some(in_solid)),
            None,
            "a camera in a solid leaf"
        );
    }

    #[test]
    fn a_face_is_probed_just_off_its_centroid() {
        let flat = [[0., 0., 0.], [3., 0., 0.], [0., 3., 0.]];
        assert_eq!(face_probe(&flat, [0., 0., 1.]), Some([1., 1., SKY_PROBE]));
        // A displacement's probe follows its displaced points, not its flat base.
        let raised = [
            [0., 0., 10.],
            [3., 0., 10.],
            [0., 3., 10.],
            [3., 3., 10.],
            [0., 3., 10.],
            [3., 0., 10.],
        ];
        assert_eq!(
            face_probe(&raised, [0., 0., 1.]),
            Some([1.5, 1.5, 10. + SKY_PROBE])
        );
        assert_eq!(face_probe(&[], [0., 0., 1.]), None);
    }

    #[test]
    fn a_brush_entity_is_probed_at_its_origin_or_its_bounds_centre() {
        let (mins, maxs) = ([0., 0., 0.], [64., 64., 8.]);
        assert_eq!(entity_probe(Some("100 0 -4"), mins, maxs), [100., 0., -4.]);
        for bad in [None, Some(""), Some("1 2"), Some("nan 0 0"), Some("a b c")] {
            assert_eq!(entity_probe(bad, mins, maxs), [32., 32., 4.], "{bad:?}");
        }
    }

    #[test]
    fn sky_names_are_plain_lowercase_words() {
        assert_eq!(
            sky_name_of(Some("Sky_TF2_04")).as_deref(),
            Some("sky_tf2_04")
        );
        assert_eq!(
            sky_name_of(Some("sky-night_01")).as_deref(),
            Some("sky-night_01")
        );
        let long = "s".repeat(65);
        for bad in [
            None,
            Some(""),
            Some("../x"),
            Some("sky/x"),
            Some("a b"),
            Some(long.as_str()),
        ] {
            assert_eq!(sky_name_of(bad), None, "{bad:?}");
        }
    }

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
    fn displacement_luxels_span_the_faces_lightmap_from_the_start_corner() {
        // A koth_product_final strip whose lightmap axes project it to 1 x 79 luxels, though it
        // was compiled as an 80 x 2 lightmap laid out from its start corner.
        let luxels = displacement_luxels([80, 2], 2);
        assert_eq!(luxels.len(), 25);
        // x outer: point 0 is the start corner, 20 its v neighbour, 4 its u neighbour.
        assert_eq!(luxels[0], [0., 0.]);
        assert_eq!(luxels[20], [0., 2.]);
        assert_eq!(luxels[24], [80., 2.]);
        assert_eq!(luxels[4], [80., 0.]);
        assert_eq!(luxels[12], [40., 1.]);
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
    fn styles_stop_at_the_first_unused_slot() {
        assert_eq!(style_count([0, 255, 3, 255]), 1);
        assert_eq!(style_count([0, 1, 2, 3]), 4);
        assert_eq!(style_count([255, 0, 0, 0]), 0);
    }

    #[test]
    fn packing_picks_the_smallest_side_and_refuses_what_cannot_fit() {
        assert_eq!(pack(&[(2, 2)]).map(|(side, _)| side), Some(512));
        let big: Vec<(u32, u32)> = vec![(257, 257); 9];
        assert_eq!(pack(&big).map(|(side, _)| side), Some(1024));
        let huge: Vec<(u32, u32)> = vec![(257, 257); 64];
        assert_eq!(pack(&huge), None);
        let (_, at) = pack(&[(3, 3), (5, 5)]).unwrap();
        assert_eq!(at.len(), 2);
        assert_ne!(at[0], at[1]);
    }

    #[test]
    fn door_tiles_that_overflow_the_atlas_leave_the_world_lit() {
        let tile = |face| LightTile {
            x: 0,
            y: 0,
            width: 257,
            height: 257,
            face,
            offset: 0,
            styles: 1,
            bumped: false,
        };
        let world: Vec<LightTile> = (0..9).map(tile).collect();
        let doors: Vec<LightTile> = (9..80).map(tile).collect();
        let fitted = layout(world.clone(), doors[..2].to_vec()).unwrap();
        assert_eq!(fitted.tiles().len(), 11);
        let fallback = layout(world, doors).unwrap();
        assert_eq!(fallback.side(), 1024);
        assert_eq!(fallback.tiles().len(), 9);
        assert!(fallback.tiles().iter().all(|t| t.face < 9));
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
            lightmap_uvs: vec![[0.; 2]; 3],
            lightmap: None,
            materials: Vec::new(),
            ranges: Vec::new(),
            sky_ranges: Vec::new(),
            world_end: p.len(),
            sky_camera: None,
            sky_name: None,
            positions: p,
            start: None,
            movers: Vec::new(),
            hdr: false,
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
