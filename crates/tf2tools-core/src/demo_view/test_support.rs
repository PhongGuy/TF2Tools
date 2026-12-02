//! Synthetic tracks for the camera tests: hand-made rows through the real track builder.

use std::collections::BTreeMap;

use super::snapshot::{TickFrame, TickRow};
use super::tracks::{DemoTracks, MAX_TRACK_SAMPLES, TrackBuilder};
use crate::hud_maker::Team;
use crate::weapons::TfClass;

#[path = "../../tests/common/map_textures.rs"]
#[allow(dead_code, unused_imports)] // the shared fixture also serves integration tests
mod shared;
pub(crate) use shared::{GREEN_565, RED_565, dxt1_vtf};

#[path = "../../tests/common/demo_view.rs"]
#[allow(dead_code, unused_imports)] // the shared writer also serves integration and app tests
mod shared_bsp;
pub(crate) use shared_bsp::{BspOptions, PropSpec, Split, bsp};

/// 66 tick.
pub(crate) const SPT: f32 = 1.0 / 66.0;

/// A drawable BLU soldier standing at `feet`, looking along `yaw`, level, eye 68 up.
pub(crate) fn row(entity: u32, feet: [f32; 3], yaw: f32) -> TickRow {
    TickRow {
        entity,
        team: Some(Team::Blue),
        class: Some(TfClass::Soldier),
        feet,
        yaw,
        pitch: 0.,
        view_offset_z: Some(68.),
        ducked: false,
        has_userinfo: true,
        deleted: false,
        connected: true,
        life_alive: true,
        resource_alive: true,
        in_pvs: true,
        on_ground: true,
        jumping: false,
        taunting: false,
        zoomed: false,
        weapon: None,
    }
}

/// Tracks built from `(tick, rows)` frames at 66 tick, with `names` by entity.
pub(crate) fn tracks_named(
    frames: Vec<(u32, Vec<TickRow>)>,
    names: BTreeMap<u32, String>,
) -> DemoTracks {
    let mut builder = TrackBuilder::new(MAX_TRACK_SAMPLES);
    for (tick, rows) in frames {
        builder.push(
            &TickFrame {
                tick,
                round_state: 4,
                rows,
                ..Default::default()
            },
            SPT,
        );
    }
    builder.set_names(names);
    builder.finish(SPT, 0, false).expect("samples")
}

/// Tracks built from `(tick, rows)` frames at 66 tick, with no names.
pub(crate) fn tracks(frames: Vec<(u32, Vec<TickRow>)>) -> DemoTracks {
    tracks_named(frames, BTreeMap::new())
}

/// Player 1 jumps in place: flag and airborne for ticks 10..60 on a parabola, back down at 60, ticks 0..100.
pub(crate) fn jump_rows() -> Vec<(u32, Vec<TickRow>)> {
    (0..100u32)
        .map(|t| {
            let mut r = row(1, [100., 0., 64.], 0.);
            if (10..60).contains(&t) {
                let u = (t - 10) as f32;
                r.feet[2] = 64. + 4. * u - 0.08 * u * u;
                r.on_ground = false;
                r.jumping = true;
            }
            (t, vec![r])
        })
        .collect()
}

/// A `.vhv`: 40-byte header, 28-byte records, colours from byte 512 on, 4 bytes each.
pub(crate) fn vhv_bytes(
    version: u32,
    checksum: u32,
    vertex_size: u32,
    records: &[(u32, Vec<[u8; 4]>)],
) -> Vec<u8> {
    let mut out = Vec::new();
    let total: usize = records.iter().map(|(_, c)| c.len()).sum();
    for v in [
        version,
        checksum,
        4,
        vertex_size,
        total as u32,
        records.len() as u32,
        0,
        0,
        0,
        0,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let mut offset = 512u32;
    for (lod, colours) in records {
        for v in [*lod, colours.len() as u32, offset, 0, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        offset += 4 * colours.len() as u32;
    }
    out.resize(512, 0);
    for (_, colours) in records {
        for c in colours {
            out.extend_from_slice(c);
        }
    }
    out
}
