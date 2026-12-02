//! Camera math for the viewer in Source's frame (Z up, yaw counter-clockwise from +X, positive
//! pitch looks down), player box geometry, the row unpadding the GPU readback needs, and the
//! prop instance math: each prop's matrix, and the demo's props batched into instance records.

use std::collections::HashMap;
use std::sync::Arc;

use tf2tools_core::{
    AnimSlots, DemoSnapshot, DemoTracks, MapMesh, MoverPose, PlayerId, ProjectileKind,
    ProjectileView, PropView, Team,
};

use super::prop_pack::{NO_LIGHT, PROP_INSTANCE_BYTES, PropBatch};
use super::{PlayerBox, PlayerDraw, ProjectileShot, PropDraw};

/// Degrees of turn per pixel of mouse drag.
pub const LOOK_DEG_PER_PX: f32 = 0.22;
/// How far above a spawn's origin the camera starts.
pub const EYE_HEIGHT: f32 = 64.0;
/// Near clip distance in map units.
pub const NEAR: f32 = 4.0;
/// Far clip distance in map units.
pub const FAR: f32 = 32768.0;
/// Half the vertical field of view as a tangent: 90 degrees horizontal at 4:3.
pub const TAN_HALF_VFOV: f32 = 0.75;
/// tan(27 deg) * 3/4: Source's 54 degree viewmodel FOV, horizontal at 4:3, as a vertical tan-half.
pub const VIEWMODEL_TAN_HALF_VFOV: f32 = 0.382;
/// The viewmodel pass's near clip distance in map units.
pub const VIEWMODEL_NEAR: f32 = 1.0;
/// The viewmodel pass's far clip distance in map units.
pub const VIEWMODEL_FAR: f32 = 256.0;

/// A player box's side in map units.
pub const BOX_WIDTH: f32 = 48.0;
/// A standing player box's height.
pub const BOX_HEIGHT: f32 = 82.0;
/// A crouched player box's height.
pub const BOX_DUCKED_HEIGHT: f32 = 62.0;
/// RED's box colour, sRGB `#B8383B`.
pub const RED: [f32; 3] = [184.0 / 255.0, 56.0 / 255.0, 59.0 / 255.0];
/// BLU's box colour, sRGB `#5885A2`.
pub const BLU: [f32; 3] = [88.0 / 255.0, 133.0 / 255.0, 162.0 / 255.0];
/// A held weapon's flat colour, neutral grey.
pub const WEAPON_GREY: [f32; 3] = [0.5, 0.5, 0.5];
/// A long shot's length along its heading.
pub const SHOT_LONG: f32 = 24.0;
/// A long shot's width across its heading.
pub const SHOT_THIN: f32 = 6.0;
/// A round shot's size on every axis.
pub const SHOT_ROUND: f32 = 8.0;
/// The fewest logical pixels a shot's narrower side covers on screen, however far it is.
pub const MIN_SHOT_PX: f32 = 6.0;
/// In first person, shots nearer the eye than this are hidden, like the followed box.
pub const PROJECTILE_HIDE_NEAR: f32 = 32.0;
/// The steepest pitch the camera starts at, as `FreeFly` allows.
const MAX_PITCH: f32 = 89.0;

/// A box corner: map-space position and sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxVertex {
    pub position: [f32; 3],
    pub color: [f32; 3],
}

/// wgpu's row alignment for texture-to-buffer copies.
const ROW_ALIGNMENT: u32 = 256;

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The column-major view-projection for a camera at `eye`, mapping depth `NEAR..FAR` to `0..1`.
pub fn view_proj(eye: [f32; 3], yaw_deg: f32, pitch_deg: f32, aspect: f32) -> [[f32; 4]; 4] {
    perspective(eye, yaw_deg, pitch_deg, aspect, TAN_HALF_VFOV, NEAR, FAR)
}

/// The column-major projection of eye space (x forward, y left, z up, eye at the origin),
/// mapping depth VIEWMODEL_NEAR..VIEWMODEL_FAR to 0..1 and keeping the vertical FOV at any aspect.
pub fn viewmodel_proj(aspect: f32) -> [[f32; 4]; 4] {
    let (tan_half, near, far) = (VIEWMODEL_TAN_HALF_VFOV, VIEWMODEL_NEAR, VIEWMODEL_FAR);
    perspective([0.; 3], 0., 0., aspect, tan_half, near, far)
}

// A camera at `eye` with vertical tan-half `tan_half`, mapping depth `near..far` to `0..1`.
fn perspective(
    eye: [f32; 3],
    yaw_deg: f32,
    pitch_deg: f32,
    aspect: f32,
    tan_half: f32,
    near: f32,
    far: f32,
) -> [[f32; 4]; 4] {
    let (sy, cy) = yaw_deg.to_radians().sin_cos();
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    let forward = [cp * cy, cp * sy, -sp];
    let right = [sy, -cy, 0.0];
    let up = cross(right, forward);
    // Each clip row is a scaled view axis dotted with (p - eye); w carries the view distance d,
    // so the divide yields `far / (far - near) * (d - near) / d`, 0 at near and 1 at far.
    let sx = 1.0 / (tan_half * aspect);
    let sz = 1.0 / tan_half;
    let depth = far / (far - near);
    let rows = [
        (right, sx, 0.0),
        (up, sz, 0.0),
        (forward, depth, -depth * near),
        (forward, 1.0, 0.0),
    ];
    let mut m = [[0.0; 4]; 4];
    for (row, (axis, scale, offset)) in rows.into_iter().enumerate() {
        for col in 0..3 {
            m[col][row] = axis[col] * scale;
        }
        m[3][row] = -dot(axis, eye) * scale + offset;
    }
    m
}

/// The camera position a `view_proj` matrix was built from.
pub fn eye_of(m: [[f32; 4]; 4]) -> [f32; 3] {
    // The eye is the one point whose clip x, y and w are all zero: three planes, solved by
    // Cramer's rule. Each row is `a . p = d` with `a` from the first three columns.
    let row = |r: usize| ([m[0][r], m[1][r], m[2][r]], -m[3][r]);
    let [(a, x), (b, y), (c, z)] = [row(0), row(1), row(3)];
    let det = dot(a, cross(b, c));
    if det.abs() < f32::EPSILON {
        return [0.0; 3];
    }
    let solve = |col: usize| {
        let swap = |mut v: [f32; 3], s: f32| {
            v[col] = s;
            v
        };
        dot(swap(a, x), cross(swap(b, y), swap(c, z))) / det
    };
    [solve(0), solve(1), solve(2)]
}

/// `m * translate(t)`: drawing p with the result draws p + t with `m`.
pub fn translated(m: [[f32; 4]; 4], t: [f32; 3]) -> [[f32; 4]; 4] {
    // A translation only moves the constant column, so fold `t` through the linear part.
    let mut out = m;
    for row in 0..4 {
        out[3][row] += m[0][row] * t[0] + m[1][row] * t[1] + m[2][row] * t[2];
    }
    out
}

/// The 3D skybox's view-projection for sky-space points: `m` from a camera at
/// `origin + eye / scale`, `eye` being `eye_of(m)`.
pub fn sky_view_proj(m: [[f32; 4]; 4], origin: [f32; 3], scale: f32) -> [[f32; 4]; 4] {
    // Shifting sky space so the sky camera lands on the eye keeps the view's angles and
    // projection, so the sky draws at its own unscaled size and depth.
    let eye = eye_of(m);
    translated(m, [0, 1, 2].map(|i| eye[i] - origin[i] - eye[i] / scale))
}

/// `m` centred on its eye: the 2D sky cube is drawn around the origin.
pub fn centred_view_proj(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    translated(m, eye_of(m))
}

/// Half the side of the 2D sky cube, past NEAR and well inside FAR.
pub const SKY_CUBE_HALF: f32 = 64.0;

/// Each face's corners as unit-cube directions for UVs (0,0), (1,0), (1,1), (0,1), in
/// rt, lf, bk, ft, up, dn order.
/// That order matches core's `SKY_FACES` suffixes, so face k draws `SkyBox::faces()[k]`.
pub const SKY_FACE_CORNERS: [[[f32; 3]; 4]; 6] = [
    [[1., 1., 1.], [1., -1., 1.], [1., -1., -1.], [1., 1., -1.]],
    [
        [-1., -1., 1.],
        [-1., 1., 1.],
        [-1., 1., -1.],
        [-1., -1., -1.],
    ],
    [[-1., 1., 1.], [1., 1., 1.], [1., 1., -1.], [-1., 1., -1.]],
    [
        [1., -1., 1.],
        [-1., -1., 1.],
        [-1., -1., -1.],
        [1., -1., -1.],
    ],
    [[-1., 1., 1.], [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.]],
    [
        [1., 1., -1.],
        [1., -1., -1.],
        [-1., -1., -1.],
        [-1., 1., -1.],
    ],
];

/// 36 vertices `[x, y, z, u, v]`: face k is vertices 6k..6k+6, triangles (0, 1, 2), (0, 2, 3)
/// of its corners times SKY_CUBE_HALF.
pub fn sky_cube_vertices() -> Vec<[f32; 5]> {
    const UVS: [[f32; 2]; 4] = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    SKY_FACE_CORNERS
        .iter()
        .flat_map(|face| {
            [0, 1, 2, 0, 2, 3].map(|i| {
                let [x, y, z] = face[i].map(|c| c * SKY_CUBE_HALF);
                [x, y, z, UVS[i][0], UVS[i][1]]
            })
        })
        .collect()
}

/// The `(d_yaw, d_pitch)` in degrees for a drag: right turns right, down looks down, and
/// `scale` multiplies the turn per pixel.
pub fn drag_look(dx_px: f32, dy_px: f32, scale: f32) -> (f32, f32) {
    let per_px = LOOK_DEG_PER_PX * scale;
    (-dx_px * per_px, dy_px * per_px)
}

/// Bytes in one readback row: `width * 4` rounded up to wgpu's 256-byte copy alignment.
pub fn padded_row_bytes(width: u32) -> u32 {
    (width * 4).div_ceil(ROW_ALIGNMENT) * ROW_ALIGNMENT
}

/// Tightly packed `width * height` BGRA rows from a readback padded per `padded_row_bytes`.
/// Rows missing from a short `padded` are left out.
pub fn unpad_rows(padded: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = padded_row_bytes(width) as usize;
    let row = width as usize * 4;
    // One slice copy per row; a per-byte iterator chain cost milliseconds at 1080p.
    let mut out = Vec::with_capacity(row * height as usize);
    for chunk in padded.chunks(stride).take(height as usize) {
        out.extend_from_slice(chunk.get(..row).unwrap_or(chunk));
    }
    out
}

/// Eye, yaw and pitch: the first RED player's eye (else the first player's), pitch clamped to
/// +-89; without players, the first spawn at eye height facing its yaw, else the middle of the
/// map's bounds looking along +X (the origin for an empty mesh), with pitch 0.
pub fn start_camera(mesh: &MapMesh, snapshot: Option<&DemoSnapshot>) -> ([f32; 3], f32, f32) {
    let players = snapshot.map_or(&[][..], DemoSnapshot::players);
    let chosen = players
        .iter()
        .find(|p| p.team() == Team::Red)
        .or_else(|| players.first());
    if let Some(p) = chosen {
        let [x, y, z] = p.feet();
        let pitch = p.pitch().clamp(-MAX_PITCH, MAX_PITCH);
        return ([x, y, z + p.eye_height()], p.yaw(), pitch);
    }
    if let Some((origin, yaw)) = mesh.start() {
        return ([origin[0], origin[1], origin[2] + EYE_HEIGHT], yaw, 0.0);
    }
    if mesh.triangle_count() == 0 {
        return ([0.0; 3], 0.0, 0.0);
    }
    let (min, max) = mesh.bounds();
    ([0, 1, 2].map(|i| (min[i] + max[i]) / 2.0), 0.0, 0.0)
}

/// The snapshot's players as boxes, in its order; none for `None`.
pub fn player_boxes(snapshot: Option<&DemoSnapshot>) -> Arc<[PlayerBox]> {
    player_boxes_except(snapshot, None)
}

/// The snapshot's players as boxes, in its order, leaving out `hidden` (the followed eye).
pub fn player_boxes_except(
    snapshot: Option<&DemoSnapshot>,
    hidden: Option<PlayerId>,
) -> Arc<[PlayerBox]> {
    snapshot
        .map_or(&[][..], DemoSnapshot::players)
        .iter()
        .filter(|p| Some(p.id()) != hidden)
        .map(|p| PlayerBox {
            feet: p.feet(),
            yaw_deg: p.yaw(),
            ducked: p.ducked(),
            team: p.team(),
        })
        .collect()
}

/// `tracks.at(tick)`'s players in order, leaving out `hidden`, each with `anim_input` at `tick`.
pub fn player_draws(
    tracks: &DemoTracks,
    tick: f64,
    hidden: Option<PlayerId>,
    slots: &AnimSlots,
) -> Arc<[PlayerDraw]> {
    let snapshot = tracks.at(tick);
    let bodies = player_boxes_except(Some(&snapshot), hidden);
    // The bodies keep the snapshot's order and filter, so the ids zip onto them one to one.
    snapshot
        .players()
        .iter()
        .filter(|p| Some(p.id()) != hidden)
        .zip(bodies.iter())
        .map(|(p, &body)| PlayerDraw {
            body,
            anim: tracks.anim_input(p.id(), tick, slots),
        })
        .collect()
}

// Corner indices into `player_box_vertices`' corners: bit 0 is front (+X), bit 1 left (+Y),
// bit 2 top. Each face lists its corners counter-clockwise seen from outside.
const FACES: [[usize; 4]; 6] = [
    [1, 3, 7, 5], // front, +X
    [0, 4, 6, 2], // back, -X
    [2, 6, 7, 3], // left, +Y
    [0, 1, 5, 4], // right, -Y
    [4, 5, 7, 6], // top
    [0, 2, 3, 1], // bottom
];

/// 12 triangles wound counter-clockwise seen from outside; the face toward the yaw is 25 % lighter.
pub fn player_box_vertices(player: &PlayerBox) -> [BoxVertex; 36] {
    let half = BOX_WIDTH / 2.0;
    let height = if player.ducked {
        BOX_DUCKED_HEIGHT
    } else {
        BOX_HEIGHT
    };
    let (sin, cos) = player.yaw_deg.to_radians().sin_cos();
    // Corners in the box's own frame (+X forward, +Y left), turned by the yaw and set on the feet.
    let corners: [[f32; 3]; 8] = std::array::from_fn(|i| {
        let x = if i & 1 == 0 { -half } else { half };
        let y = if i & 2 == 0 { -half } else { half };
        let z = if i & 4 == 0 { 0.0 } else { height };
        let [fx, fy, fz] = player.feet;
        [fx + x * cos - y * sin, fy + x * sin + y * cos, fz + z]
    });
    let base = match player.team {
        Team::Red => RED,
        Team::Blue | _ => BLU,
    };
    let front = base.map(|c| c + (1.0 - c) * 0.25);
    let mut out = [BoxVertex {
        position: [0.0; 3],
        color: base,
    }; 36];
    for (face, quad) in FACES.iter().enumerate() {
        let color = if face == 0 { front } else { base };
        for (slot, corner) in [0, 1, 2, 0, 2, 3].into_iter().enumerate() {
            out[face * 6 + slot] = BoxVertex {
                position: corners[quad[corner]],
                color,
            };
        }
    }
    out
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let len = dot(a, a).sqrt();
    a.map(|c| c / len)
}

pub(crate) fn team_color(team: Team) -> [f32; 3] {
    match team {
        Team::Red => RED,
        Team::Blue | _ => BLU,
    }
}

/// Where shots are seen from: the eye and the viewport's height in logical pixels, so a shot
/// covers the same size on a 2x display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotSight {
    pub eye: [f32; 3],
    pub height_px: u32,
}

/// The views as shots, in order; with `hide_near` (the first-person eye), shots closer than
/// `PROJECTILE_HIDE_NEAR` to it are left out. With a `sight`, each shot grows with its distance
/// so it covers at least `MIN_SHOT_PX`; without one (no measured viewport) it keeps its base size.
pub fn projectile_shots(
    views: &[ProjectileView],
    hide_near: Option<[f32; 3]>,
    sight: Option<ShotSight>,
) -> Arc<[ProjectileShot]> {
    views
        .iter()
        .filter(|view| {
            hide_near.is_none_or(|eye| {
                let d = [0, 1, 2].map(|i| view.position()[i] - eye[i]);
                dot(d, d) >= PROJECTILE_HIDE_NEAR * PROJECTILE_HIDE_NEAR
            })
        })
        .map(|view| {
            // Only kinds that fly nose first lie along their heading, and only once they moved.
            let shaped_long = match view.kind() {
                ProjectileKind::Rocket
                | ProjectileKind::Arrow
                | ProjectileKind::Flare
                | ProjectileKind::EnergyBall
                | ProjectileKind::EnergyRing => true,
                ProjectileKind::Pipe
                | ProjectileKind::Sticky
                | ProjectileKind::Thrown
                | ProjectileKind::Other
                | _ => false,
            };
            let long = shaped_long && view.heading().is_some();
            let narrow = if long { SHOT_THIN } else { SHOT_ROUND };
            ProjectileShot {
                position: view.position(),
                heading: view.heading(),
                long,
                team: view.team(),
                scale: sight.map_or(1.0, |sight| shot_scale(view.position(), narrow, sight)),
            }
        })
        .collect()
}

// How much a shot whose narrower side is `narrow` units must grow at `at` to cover
// `MIN_SHOT_PX`: one unit at distance d spans `height / (2 d tan(vfov / 2))` pixels.
fn shot_scale(at: [f32; 3], narrow: f32, sight: ShotSight) -> f32 {
    if sight.height_px == 0 {
        return 1.0;
    }
    let d = [0, 1, 2].map(|i| at[i] - sight.eye[i]);
    let units_per_px = 2.0 * dot(d, d).sqrt() * TAN_HALF_VFOV / sight.height_px as f32;
    (MIN_SHOT_PX * units_per_px / narrow).max(1.0)
}

/// 8 triangles wound counter-clockwise seen from outside, in the team colour mixed halfway to white.
pub fn projectile_vertices(shot: &ProjectileShot) -> [BoxVertex; 24] {
    // A right-handed frame with u along the heading (else +X), so every face's tips can be
    // ordered by the sign of its octant and still wind outward.
    let u = shot
        .heading
        .filter(|_| shot.long)
        .unwrap_or([1.0, 0.0, 0.0]);
    let helper = if u[2].abs() > 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let v = normalize(cross(helper, u));
    let w = cross(u, v);
    let (a, b) = if shot.long {
        (SHOT_LONG / 2.0, SHOT_THIN / 2.0)
    } else {
        (SHOT_ROUND / 2.0, SHOT_ROUND / 2.0)
    };
    let (a, b) = (a * shot.scale, b * shot.scale);
    let color = team_color(shot.team).map(|c| c + (1.0 - c) * 0.5);
    let tip = |axis: [f32; 3], scale: f32| [0, 1, 2].map(|i| shot.position[i] + axis[i] * scale);
    let mut out = [BoxVertex {
        position: shot.position,
        color,
    }; 24];
    for octant in 0..8 {
        let su = if octant & 1 == 0 { 1.0 } else { -1.0 };
        let sv = if octant & 2 == 0 { 1.0 } else { -1.0 };
        let sw = if octant & 4 == 0 { 1.0 } else { -1.0 };
        let mut face = [tip(u, su * a), tip(v, sv * b), tip(w, sw * b)];
        if su * sv * sw < 0.0 {
            face.swap(1, 2);
        }
        for (slot, position) in face.into_iter().enumerate() {
            out[octant * 3 + slot] = BoxVertex { position, color };
        }
    }
    out
}

/// Every moving part of `mesh` in map coordinates as map vertices `[position 3, normal 3, uv 2,
/// lightmap uv 2]`, in part order: each placed by its pose in `poses`, or by its rest pose when
/// it has none there. Poses are sorted by model, as `movers_at` returns them; poses for models
/// without a part are ignored, normals turn with the rotation only and UVs pass through.
pub fn mover_vertices(mesh: &MapMesh, poses: &[MoverPose]) -> Vec<[f32; 10]> {
    let total = mesh.movers().iter().map(|p| p.positions().len()).sum();
    let mut out = Vec::with_capacity(total);
    for part in mesh.movers() {
        let pose = poses
            .binary_search_by_key(&part.model(), MoverPose::model)
            .map_or_else(|_| part.rest(), |at| poses[at]);
        let m = pose.matrix();
        let turn = |v: &[f32; 3]| m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
        // One vertex per position, as `mover_ranges` counts them; a missing UV reads as zero.
        for (i, p) in part.positions().iter().enumerate() {
            let [x, y, z] = turn(p);
            let [nx, ny, nz] = turn(&part.normals().get(i).copied().unwrap_or_default());
            let [u, v] = part.uvs().get(i).copied().unwrap_or_default();
            let [lu, lv] = part.lightmap_uvs().get(i).copied().unwrap_or_default();
            let (tx, ty, tz) = (x + m[0][3], y + m[1][3], z + m[2][3]);
            out.push([tx, ty, tz, nx, ny, nz, u, v, lu, lv]);
        }
    }
    out
}

/// Each part's material ranges as (material, vertices) within `mover_vertices`' output: the
/// parts are walked in the same order, each range shifted by the vertices of the parts before.
pub fn mover_ranges(mesh: &MapMesh) -> Vec<(u32, std::ops::Range<u32>)> {
    let mut out = Vec::new();
    let mut base = 0u32;
    for part in mesh.movers() {
        for range in part.ranges() {
            let start = base.saturating_add(range.first_vertex());
            let end = start.saturating_add(range.vertex_count());
            out.push((range.material(), start..end));
        }
        base = base.saturating_add(u32::try_from(part.positions().len()).unwrap_or(u32::MAX));
    }
    out
}

/// The props a tick shows, as the renderer draws them: each view's model index, placement and skin.
pub fn prop_draws<'a>(views: impl Iterator<Item = PropView<'a>>) -> Vec<PropDraw> {
    views
        .map(|v| PropDraw {
            model: v.model_index(),
            matrix: v.matrix(),
            skin: v.skin(),
        })
        .collect()
}

/// For each asked model path, the index of the loaded model with that path, if any.
pub fn dynamic_slots(asked: &[String], loaded: &[&str]) -> Vec<Option<u32>> {
    asked
        .iter()
        .map(|path| (loaded.iter().position(|l| l == path)).and_then(|i| u32::try_from(i).ok()))
        .collect()
}

/// A pack's (pack model, skin) looks in batch order, with each look's batch, built once per
/// upload so a rewrite of the draws looks each one up without rebuilding either.
#[derive(Debug, Clone, Default)]
pub struct LookBatches {
    looks: Vec<(u32, u8)>,
    batch_of: HashMap<(u32, u8), usize>,
}

impl LookBatches {
    /// The batches of `looks`, one per entry in that order.
    pub fn new(looks: Vec<(u32, u8)>) -> Self {
        let batch_of = (looks.iter().enumerate())
            .map(|(b, &look)| (look, b))
            .collect();
        LookBatches { looks, batch_of }
    }
}

/// The draws as instance records (the matrix rows, `NO_LIGHT`, then zero padding) with each
/// record's origin, one batch per look of `pack` in its order, each holding the draws whose
/// `slots[draw.model]` and skin name it; draws no batch names are dropped.
pub fn dynamic_batches(
    draws: &[PropDraw],
    slots: &[Option<u32>],
    pack: &LookBatches,
) -> (Vec<PropBatch>, Vec<u8>, Vec<[f32; 3]>) {
    // Bucket each draw under the batch its look names, then lay the buckets out in batch order.
    let mut buckets: Vec<Vec<&PropDraw>> = vec![Vec::new(); pack.looks.len()];
    for draw in draws {
        let slot = slots.get(draw.model as usize).copied().flatten();
        if let Some(&b) = slot.and_then(|model| pack.batch_of.get(&(model, draw.skin))) {
            buckets[b].push(draw);
        }
    }
    let count: usize = buckets.iter().map(Vec::len).sum();
    let mut bytes = Vec::with_capacity(count * PROP_INSTANCE_BYTES);
    let mut origins = Vec::with_capacity(count);
    let mut batches = Vec::with_capacity(pack.looks.len());
    for (&(model, skin), bucket) in pack.looks.iter().zip(&buckets) {
        let start = origins.len() as u32;
        for draw in bucket {
            for value in draw.matrix.iter().flatten() {
                bytes.extend_from_slice(&value.to_ne_bytes());
            }
            bytes.extend_from_slice(&NO_LIGHT.to_ne_bytes());
            bytes.extend_from_slice(&[0; 12]);
            origins.push(draw.matrix.map(|row| row[3]));
        }
        let end = origins.len() as u32;
        batches.push(PropBatch {
            model,
            skin,
            instances: start..end,
        });
    }
    (batches, bytes, origins)
}
