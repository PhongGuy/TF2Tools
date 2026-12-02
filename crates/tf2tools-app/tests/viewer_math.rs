//! The viewer's camera math and readback unpadding, with no GPU.

use crate::support::demo_view_fixtures::{BspOptions, bsp};
use tf2tools_app::viewer::PlayerBox;
use tf2tools_app::viewer::ProjectileShot;
use tf2tools_app::viewer::PropDraw;
use tf2tools_app::viewer::math::{
    self, BLU, BoxVertex, EYE_HEIGHT, FAR, NEAR, RED, VIEWMODEL_FAR, VIEWMODEL_NEAR,
    VIEWMODEL_TAN_HALF_VFOV,
};
use tf2tools_app::viewer::math::{
    LookBatches, SKY_CUBE_HALF, SKY_FACE_CORNERS, centred_view_proj, sky_cube_vertices,
    sky_view_proj, translated,
};
use tf2tools_app::viewer::math::{
    MIN_SHOT_PX, PROJECTILE_HIDE_NEAR, SHOT_ROUND, ShotSight, projectile_shots, projectile_vertices,
};
use tf2tools_app::viewer::prop_pack::{NO_LIGHT, PROP_INSTANCE_BYTES, PropBatch};
use tf2tools_core::{
    AnimSlots, DemoSnapshot, DemoTestShot, DemoTracks, MoverPose, ProjectileKind, SnapshotPlayer,
    Team, TfClass, load_map_mesh,
};

// `p` through `m`, divided by w: [x, y, depth].
fn project(m: [[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    let v = [p[0], p[1], p[2], 1.0];
    let clip: Vec<f32> = (0..4)
        .map(|row| (0..4).map(|col| m[col][row] * v[col]).sum())
        .collect();
    [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]]
}

fn on_screen_at(m: [[f32; 4]; 4], p: [f32; 3], want: [f32; 2]) {
    let got = project(m, p);
    assert!(
        (got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3,
        "{p:?} projected to {got:?}, want {want:?}"
    );
}

#[test]
fn a_point_straight_ahead_is_mid_screen_between_near_and_far() {
    let m = math::view_proj([0., 0., 0.], 0., 0., 16. / 9.);
    on_screen_at(m, [100., 0., 0.], [0., 0.]);
    let depth = project(m, [100., 0., 0.])[2];
    assert!(depth > 0. && depth < 1., "{depth}");
    assert!(project(m, [NEAR, 0., 0.])[2].abs() < 1e-4);
    assert!((project(m, [FAR, 0., 0.])[2] - 1.).abs() < 1e-4);
}

#[test]
fn the_vertical_fov_is_the_same_at_every_aspect() {
    for aspect in [4. / 3., 16. / 9., 1.] {
        let m = math::view_proj([0., 0., 0.], 0., 0., aspect);
        // tan(73.74 / 2) = 0.75: 75 up at 100 ahead touches the top edge.
        on_screen_at(m, [100., 0., 75.], [0., 1.]);
    }
}

#[test]
fn ninety_degrees_across_at_4_3_and_wider_at_16_9() {
    // -Y is right of a camera facing +X.
    on_screen_at(
        math::view_proj([0.; 3], 0., 0., 4. / 3.),
        [100., -100., 0.],
        [1., 0.],
    );
    let wide = 100. * 0.75 * 16. / 9.;
    on_screen_at(
        math::view_proj([0.; 3], 0., 0., 16. / 9.),
        [100., -wide, 0.],
        [1., 0.],
    );
}

#[test]
fn yaw_pitch_and_eye_follow_source_angles() {
    on_screen_at(
        math::view_proj([0.; 3], 90., 0., 1.),
        [0., 100., 0.],
        [0., 0.],
    );
    // Positive pitch looks down.
    on_screen_at(
        math::view_proj([0.; 3], 0., 45., 1.),
        [100., 0., -100.],
        [0., 0.],
    );
    on_screen_at(
        math::view_proj([10., 20., 30.], 0., 0., 1.),
        [110., 20., 30.],
        [0., 0.],
    );
}

#[test]
fn dragging_right_turns_right_and_dragging_down_looks_down() {
    assert_eq!(math::drag_look(100., 0., 1.), (-22., 0.));
    assert_eq!(math::drag_look(0., 50., 1.), (0., 11.));
}

#[test]
fn a_look_scale_of_two_doubles_both_turns() {
    assert_eq!(math::drag_look(100., 50., 2.), (-44., 22.));
}

#[test]
fn rows_pad_to_256_bytes_and_unpad_back() {
    assert_eq!(math::padded_row_bytes(3), 256);
    assert_eq!(math::padded_row_bytes(64), 256);
    assert_eq!(math::padded_row_bytes(65), 512);
    // Two rows of three BGRA pixels, each row padded with 0xEE to 256 bytes.
    let mut padded = vec![0xEE; 512];
    for row in 0..2 {
        for i in 0..12 {
            padded[row * 256 + i] = (row * 16 + i) as u8;
        }
    }
    let rows = math::unpad_rows(&padded, 3, 2);
    let want: Vec<u8> = (0..2)
        .flat_map(|row| (0..12).map(move |i| (row * 16 + i) as u8))
        .collect();
    assert_eq!(rows, want);
}

// Three rows of five pixels in a 256-byte stride, every byte distinct; a short buffer keeps
// only the rows it holds, the last one possibly cut.
#[test]
fn unpad_rows_keeps_each_rows_pixels_across_a_padded_stride() {
    let stride = math::padded_row_bytes(5) as usize;
    assert_eq!(stride, 256);
    let mut padded = vec![0xEE; stride * 3];
    for row in 0..3 {
        for i in 0..20 {
            padded[row * stride + i] = (row * 20 + i) as u8;
        }
    }
    let want: Vec<u8> = (0..60).collect();
    assert_eq!(math::unpad_rows(&padded, 5, 3), want);

    let short = &padded[..stride + 12];
    let want_short: Vec<u8> = (0..20).chain(20..32).collect();
    assert_eq!(math::unpad_rows(short, 5, 3), want_short);
}

#[test]
fn the_camera_starts_at_the_spawn_at_eye_height() {
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    let (eye, yaw, pitch) = math::start_camera(&mesh, None);
    assert!(
        (eye[0] - 10.).abs() < 1e-3 && (eye[1] - 20.).abs() < 1e-3,
        "{eye:?}"
    );
    assert!((eye[2] - (30. + EYE_HEIGHT)).abs() < 1e-3, "{eye:?}");
    assert!((yaw - 45.).abs() < 1e-3);
    assert_eq!(pitch, 0.);
}

#[test]
fn a_map_without_spawns_starts_mid_bounds_looking_along_x() {
    let mesh = load_map_mesh(&bsp(&BspOptions {
        spawns: vec![],
        ..BspOptions::default()
    }))
    .unwrap();
    let (eye, yaw, pitch) = math::start_camera(&mesh, None);
    assert!(
        (eye[0] - 50.).abs() < 1e-3 && (eye[1] - 32.).abs() < 1e-3 && eye[2].abs() < 1e-3,
        "{eye:?}"
    );
    assert_eq!(yaw, 0.);
    assert_eq!(pitch, 0.);
}

fn player(team: Team, feet: [f32; 3], yaw: f32, pitch: f32, eye: f32) -> SnapshotPlayer {
    SnapshotPlayer::new(team, TfClass::Soldier, feet, yaw, pitch, eye, false)
}

#[test]
fn the_camera_starts_at_the_first_red_players_eye() {
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    let snapshot = DemoSnapshot::new(
        1668,
        vec![
            player(Team::Blue, [0., 0., 64.], 90., 0., 75.),
            player(Team::Red, [100., 200., 64.], 270., 12., 68.),
            player(Team::Red, [300., 300., 64.], 0., 0., 65.),
        ],
    );
    let (eye, yaw, pitch) = math::start_camera(&mesh, Some(&snapshot));
    assert_eq!((eye, yaw, pitch), ([100., 200., 132.], 270., 12.));
}

#[test]
fn with_no_red_player_the_camera_takes_the_first_and_clamps_its_pitch() {
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    for (pitch, want) in [(120., 89.), (-120., -89.)] {
        let snapshot = DemoSnapshot::new(
            9,
            vec![
                player(Team::Blue, [10., 20., 30.], 45., pitch, 45.),
                player(Team::Blue, [0., 0., 0.], 0., 0., 68.),
            ],
        );
        let (eye, yaw, got) = math::start_camera(&mesh, Some(&snapshot));
        assert_eq!((eye, yaw, got), ([10., 20., 75.], 45., want));
    }
}

#[test]
fn a_snapshot_without_players_starts_at_the_spawn() {
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    let empty = DemoSnapshot::new(9, vec![]);
    let (eye, yaw, pitch) = math::start_camera(&mesh, Some(&empty));
    assert_eq!((eye, yaw, pitch), ([10., 20., 30. + EYE_HEIGHT], 45., 0.));
}

#[test]
fn player_boxes_keep_the_snapshots_order_and_fields() {
    assert!(math::player_boxes(None).is_empty());
    let ducked = SnapshotPlayer::new(Team::Blue, TfClass::Spy, [1., 2., 3.], 30., 5., 45., true);
    let snapshot = DemoSnapshot::new(
        9,
        vec![ducked, player(Team::Red, [4., 5., 6.], 60., 0., 68.)],
    );
    let boxes = math::player_boxes(Some(&snapshot));
    assert_eq!(
        &boxes[..],
        [
            PlayerBox {
                feet: [1., 2., 3.],
                yaw_deg: 30.,
                ducked: true,
                team: Team::Blue
            },
            PlayerBox {
                feet: [4., 5., 6.],
                yaw_deg: 60.,
                ducked: false,
                team: Team::Red
            },
        ]
    );
}

fn a_box(team: Team, yaw_deg: f32, ducked: bool) -> PlayerBox {
    PlayerBox {
        feet: [100., 200., 64.],
        yaw_deg,
        ducked,
        team,
    }
}

fn lighter(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v + (1. - v) * 0.25)
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
}

fn extent(vertices: &[BoxVertex]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for v in vertices {
        for i in 0..3 {
            min[i] = min[i].min(v.position[i]);
            max[i] = max[i].max(v.position[i]);
        }
    }
    (min, max)
}

#[test]
fn a_standing_box_is_48_wide_and_82_tall_on_the_feet() {
    let vertices = math::player_box_vertices(&a_box(Team::Red, 0., false));
    let (min, max) = extent(&vertices);
    assert!(
        near(min, [76., 176., 64.]) && near(max, [124., 224., 146.]),
        "{min:?} {max:?}"
    );
}

#[test]
fn a_ducked_box_is_62_tall() {
    let (min, max) = extent(&math::player_box_vertices(&a_box(Team::Red, 0., true)));
    assert!(
        (min[2] - 64.).abs() < 1e-3 && (max[2] - 126.).abs() < 1e-3,
        "{min:?} {max:?}"
    );
}

#[test]
fn a_box_turns_with_its_yaw() {
    // At 45 degrees a corner points along +X: half the diagonal, 24 * sqrt(2).
    let (min, max) = extent(&math::player_box_vertices(&a_box(Team::Red, 45., false)));
    let half = 24. * 2f32.sqrt();
    assert!((max[0] - (100. + half)).abs() < 1e-2, "{max:?}");
    assert!((min[1] - (200. - half)).abs() < 1e-2, "{min:?}");
}

#[test]
fn the_lighter_face_looks_along_the_yaw() {
    for (yaw, dir) in [
        (0., [1., 0.]),
        (90., [0., 1.]),
        (180., [-1., 0.]),
        (270., [0., -1.]),
    ] {
        let vertices = math::player_box_vertices(&a_box(Team::Red, yaw, false));
        let front: Vec<&BoxVertex> = vertices
            .iter()
            .filter(|v| near(v.color, lighter(RED)))
            .collect();
        assert_eq!(front.len(), 6, "yaw {yaw}");
        assert_eq!(
            vertices.iter().filter(|v| v.color == RED).count(),
            30,
            "yaw {yaw}"
        );
        let mid = [0, 1, 2].map(|i| front.iter().map(|v| v.position[i]).sum::<f32>() / 6.);
        let want = [100. + 24. * dir[0], 200. + 24. * dir[1], 64. + 41.];
        assert!(near(mid, want), "yaw {yaw}: {mid:?} want {want:?}");
    }
}

#[test]
fn blu_boxes_are_blu() {
    let vertices = math::player_box_vertices(&a_box(Team::Blue, 0., false));
    assert_eq!(vertices.iter().filter(|v| v.color == BLU).count(), 30);
    assert_eq!(
        vertices
            .iter()
            .filter(|v| near(v.color, lighter(BLU)))
            .count(),
        6
    );
}

#[test]
fn every_triangle_faces_out_of_the_box() {
    for (yaw, ducked) in [(0., false), (37., false), (200., true)] {
        let vertices = math::player_box_vertices(&a_box(Team::Red, yaw, ducked));
        let height = if ducked { 62. } else { 82. };
        let centre = [100., 200., 64. + height / 2.];
        for tri in vertices.chunks(3) {
            let [a, b, c] = [tri[0].position, tri[1].position, tri[2].position];
            let (u, v) = (
                [0, 1, 2].map(|i| b[i] - a[i]),
                [0, 1, 2].map(|i| c[i] - a[i]),
            );
            let normal = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let out = [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3. - centre[i]);
            let facing: f32 = (0..3).map(|i| normal[i] * out[i]).sum();
            assert!(facing > 0., "yaw {yaw} ducked {ducked}: {tri:?}");
        }
    }
}

#[test]
fn a_hidden_player_has_no_box() {
    use tf2tools_core::DemoTracks;
    let at = |tick| {
        DemoSnapshot::new(
            tick,
            vec![
                SnapshotPlayer::new(Team::Blue, TfClass::Scout, [0., 0., 0.], 0., 0., 65., false),
                SnapshotPlayer::new(
                    Team::Red,
                    TfClass::Medic,
                    [100., 0., 0.],
                    0.,
                    0.,
                    75.,
                    false,
                ),
            ],
        )
    };
    let tracks = DemoTracks::from_keyframes(1. / 66., &[at(0), at(10)], vec![], None).unwrap();
    let snapshot = tracks.at(5.);
    let red = snapshot.players()[1].id();
    let boxes = math::player_boxes_except(Some(&snapshot), Some(red));
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].team, Team::Blue);
    assert_eq!(math::player_boxes_except(Some(&snapshot), None).len(), 2);
    assert_eq!(
        &*math::player_boxes(Some(&snapshot)),
        &*math::player_boxes_except(Some(&snapshot), None)
    );
}

// One RED soldier standing at (500, 0, 64) over ticks 100..=110, with `shots` through the
// real projectile builder.
fn shot_tracks(shots: &[DemoTestShot]) -> DemoTracks {
    let soldier = SnapshotPlayer::new(
        Team::Red,
        TfClass::Soldier,
        [500., 0., 64.],
        0.,
        0.,
        68.,
        false,
    );
    let frames: Vec<(u32, Vec<(u32, SnapshotPlayer)>)> = (100..=110u32)
        .map(|t| (t, vec![(1, soldier.clone())]))
        .collect();
    let tracks = DemoTracks::from_entity_frames(1. / 66., &frames, &[]).expect("tracks");
    tracks.with_test_projectiles(shots)
}

fn close(a: [f32; 3], b: [f32; 3], within: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < within)
}
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] - b[i])
}
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
// The (min, max) of `f` over a shot's corners.
fn shot_extent(shot: &ProjectileShot, f: impl Fn([f32; 3]) -> f32) -> (f32, f32) {
    let values = projectile_vertices(shot).map(|v| f(sub3(v.position, shot.position)));
    let min = values.iter().copied().fold(f32::MAX, f32::min);
    (min, values.iter().copied().fold(f32::MIN, f32::max))
}

#[test]
fn a_flying_rocket_lies_long_and_everything_else_is_round() {
    let mut rows = vec![
        (
            100,
            1,
            ProjectileKind::Rocket,
            Team::Red,
            false,
            [100., 50., 80.],
        ),
        (
            101,
            1,
            ProjectileKind::Rocket,
            Team::Red,
            false,
            [120., 50., 80.],
        ),
        // A rocket seen once never moved, so it has no heading to lie along.
        (
            100,
            2,
            ProjectileKind::Rocket,
            Team::Blue,
            false,
            [10., 600., 80.],
        ),
    ];
    let round = [
        ProjectileKind::Pipe,
        ProjectileKind::Sticky,
        ProjectileKind::Thrown,
        ProjectileKind::Other,
    ];
    for (serial, kind) in (3..).zip(round) {
        let y = 100. * serial as f32;
        rows.push((100, serial, kind, Team::Blue, false, [10., y, 80.]));
        rows.push((101, serial, kind, Team::Blue, false, [30., y, 80.]));
    }
    let shots = projectile_shots(&shot_tracks(&rows).projectiles_at(100.5), None, None);
    assert_eq!(shots.len(), 6, "{shots:?}");
    let rocket = *shots
        .iter()
        .find(|s| s.team == Team::Red)
        .expect("the RED rocket");
    assert!(rocket.long, "{rocket:?}");
    assert!(
        close(rocket.heading.expect("a heading"), [1., 0., 0.], 1e-3),
        "{rocket:?}"
    );
    assert!(close(rocket.position, [110., 50., 80.], 1.), "{rocket:?}");
    assert!(
        shots
            .iter()
            .filter(|s| s.team == Team::Blue)
            .all(|s| !s.long),
        "{shots:?}"
    );
}

#[test]
fn the_first_person_eye_hides_the_shots_beside_it() {
    let near = [100., 50., 80.];
    let far = [100. + PROJECTILE_HIDE_NEAR + 1., 50., 80.];
    let tracks = shot_tracks(&[
        (100, 1, ProjectileKind::Sticky, Team::Red, false, near),
        (100, 2, ProjectileKind::Sticky, Team::Red, false, far),
    ]);
    let views = tracks.projectiles_at(100.);
    assert_eq!(projectile_shots(&views, None, None).len(), 2);
    let shown = projectile_shots(&views, Some(near), None);
    assert_eq!(shown.len(), 1);
    assert!(close(shown[0].position, far, 1e-3), "{shown:?}");
}

#[test]
fn a_long_shot_spans_24_by_6_and_a_round_one_8() {
    let h = [0.6, 0.8, 0.];
    let long = ProjectileShot {
        position: [10., 20., 30.],
        heading: Some(h),
        long: true,
        team: Team::Red,
        scale: 1.0,
    };
    let (min, max) = shot_extent(&long, |d| dot3(d, h));
    assert!(
        (max - 12.).abs() < 1e-3 && (min + 12.).abs() < 1e-3,
        "{min} {max}"
    );
    let (_, across) = shot_extent(&long, |d| {
        let t = dot3(d, h);
        let off = sub3(d, h.map(|c| c * t));
        dot3(off, off).sqrt()
    });
    assert!((across - 3.).abs() < 1e-3, "{across}");
    let round = ProjectileShot {
        heading: None,
        long: false,
        ..long
    };
    for axis in 0..3 {
        let (min, max) = shot_extent(&round, |d| d[axis]);
        assert!(
            (max - 4.).abs() < 1e-3 && (min + 4.).abs() < 1e-3,
            "axis {axis}: {min} {max}"
        );
    }
}

#[test]
fn every_shot_face_points_outward_in_a_lighter_team_colour() {
    let at = [5., 6., 7.];
    let shots = [
        ProjectileShot {
            position: at,
            heading: Some([0., 0., 1.]),
            long: true,
            team: Team::Red,
            scale: 1.0,
        },
        ProjectileShot {
            position: at,
            heading: Some([0.6, 0., 0.8]),
            long: true,
            team: Team::Blue,
            scale: 1.0,
        },
        ProjectileShot {
            position: at,
            heading: None,
            long: false,
            team: Team::Red,
            scale: 1.0,
        },
    ];
    for shot in shots {
        let vertices = projectile_vertices(&shot);
        for tri in vertices.chunks(3) {
            let (a, b, c) = (tri[0].position, tri[1].position, tri[2].position);
            let normal = cross3(sub3(b, a), sub3(c, a));
            let centroid = [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.);
            assert!(dot3(normal, sub3(centroid, at)) > 0., "{shot:?} {tri:?}");
        }
        let base = if shot.team == Team::Red { RED } else { BLU };
        assert!(
            vertices
                .iter()
                .all(|v| (0..3).all(|i| v.color[i] > base[i])),
            "{shot:?}"
        );
    }
}

// The on-screen size in pixels of `shot`'s smaller side, seen from `eye` facing +X at the real
// field of view in a 1280 x `height` viewport.
fn shot_pixels(shot: &ProjectileShot, eye: [f32; 3], height: f32) -> f32 {
    let m = math::view_proj(eye, 0., 0., 1280. / height);
    let points = projectile_vertices(shot).map(|v| project(m, v.position));
    let span = |axis: usize| {
        let min = points.iter().map(|p| p[axis]).fold(f32::MAX, f32::min);
        let max = points.iter().map(|p| p[axis]).fold(f32::MIN, f32::max);
        max - min
    };
    (span(0) * 1280. / 2.).min(span(1) * height / 2.)
}

#[test]
fn far_shots_grow_to_stay_six_pixels_on_screen() {
    let eye = [0., 0., 0.];
    let far = [1500., 0., 0.];
    let tracks = shot_tracks(&[
        (100, 1, ProjectileKind::Sticky, Team::Red, false, far),
        (
            100,
            2,
            ProjectileKind::Rocket,
            Team::Blue,
            false,
            [1500., -12., 0.],
        ),
        (
            101,
            2,
            ProjectileKind::Rocket,
            Team::Blue,
            false,
            [1500., 12., 0.],
        ),
    ]);
    let sight = ShotSight {
        eye,
        height_px: 800,
    };
    let shots = projectile_shots(&tracks.projectiles_at(100.5), None, Some(sight));
    assert_eq!(shots.len(), 2, "{shots:?}");
    for shot in shots.iter() {
        // 6 px, give or take float rounding in the projection.
        let pixels = shot_pixels(shot, eye, 800.);
        assert!(pixels >= MIN_SHOT_PX - 0.01, "{shot:?} covers {pixels} px");
    }
    let long = shots.iter().find(|s| s.long).expect("the rocket");
    let h = long.heading.expect("a heading");
    let (min, max) = shot_extent(long, |d| dot3(d, h));
    assert!(
        max > 12. && (max + min).abs() < 1e-3,
        "it still lies along {h:?}: {min} {max}"
    );
}

#[test]
fn a_near_shot_keeps_its_base_size() {
    let tracks = shot_tracks(&[(
        100,
        1,
        ProjectileKind::Sticky,
        Team::Red,
        false,
        [200., 0., 0.],
    )]);
    let sight = ShotSight {
        eye: [0., 0., 0.],
        height_px: 800,
    };
    let shots = projectile_shots(&tracks.projectiles_at(100.), None, Some(sight));
    assert_eq!(shots[0].scale, 1.0, "{shots:?}");
    for axis in 0..3 {
        let (min, max) = shot_extent(&shots[0], |d| d[axis]);
        assert!(
            (max - SHOT_ROUND / 2.).abs() < 1e-3 && (min + SHOT_ROUND / 2.).abs() < 1e-3,
            "axis {axis}: {min} {max}"
        );
    }
}

#[test]
fn player_draws_pair_each_box_with_its_pose_input_and_leave_out_the_hidden_one() {
    let frames: Vec<(u32, Vec<(u32, SnapshotPlayer)>)> = (1000..=1010u32)
        .map(|t| {
            let blue = SnapshotPlayer::new(
                Team::Blue,
                TfClass::Scout,
                [50., 32., 64.],
                0.,
                0.,
                65.,
                false,
            );
            let red = SnapshotPlayer::new(
                Team::Red,
                TfClass::Medic,
                [300., 32., 64.],
                180.,
                0.,
                75.,
                false,
            );
            (t, vec![(1, blue), (2, red)])
        })
        .collect();
    let tracks = DemoTracks::from_entity_frames(1. / 66., &frames, &[(1, "A"), (2, "B")]).unwrap();
    let slots = AnimSlots::default();
    let draws = math::player_draws(&tracks, 1005., None, &slots);
    let boxes = math::player_boxes(Some(&tracks.at(1005.)));
    assert_eq!(draws.len(), 2);
    for (draw, body) in draws.iter().zip(boxes.iter()) {
        assert_eq!(draw.body, *body);
        let anim = draw.anim.expect("a living player has a pose input");
        assert_eq!(anim.team(), body.team);
        assert!((0..3).all(|i| (anim.feet()[i] - body.feet[i]).abs() < 1e-3));
    }
    let red = tracks.at(1005.).players()[1].id();
    let hidden = math::player_draws(&tracks, 1005., Some(red), &slots);
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].body.team, Team::Blue);
}

// The fixture's model `*1` as a door resting at x 100, so it is a moving part in local coords.
fn door_mesh() -> tf2tools_core::MapMesh {
    load_map_mesh(&bsp(&BspOptions {
        brush: ("100 0 0", "0 0 0"),
        brush_class: "func_door",
        ..BspOptions::default()
    }))
    .unwrap()
}

#[test]
fn a_door_without_a_pose_draws_where_the_map_rests_it() {
    let mesh = door_mesh();
    let part = mesh.mover(1).expect("the door is a moving part");
    let vertices = math::mover_vertices(&mesh, &[]);
    assert_eq!(vertices.len(), part.positions().len());
    for (v, local) in vertices.iter().zip(part.positions()) {
        let want = [local[0] + 100., local[1], local[2]];
        assert!((0..3).all(|i| (v[i] - want[i]).abs() < 1e-3), "{v:?}");
    }
}

#[test]
fn a_posed_door_moves_its_vertices_and_turns_its_normals_only() {
    let mesh = door_mesh();
    let part = mesh.mover(1).unwrap();
    // A quarter roll sends local (x, y, z) to (x, -z, y), then the origin adds on.
    let pose = MoverPose::new(1, [10., 20., 30.], [0., 0., 90.]);
    let vertices = math::mover_vertices(&mesh, &[pose]);
    assert_eq!(vertices.len(), part.positions().len());
    for ((v, p), n) in vertices.iter().zip(part.positions()).zip(part.normals()) {
        let want = [p[0] + 10., -p[2] + 20., p[1] + 30., n[0], -n[2], n[1]];
        assert!(
            (0..6).all(|i| (v[i] - want[i]).abs() < 1e-3),
            "{v:?} want {want:?}"
        );
    }
}

#[test]
fn a_posed_door_carries_its_uvs_and_lightmap_uvs_unchanged() {
    let mesh = door_mesh();
    let part = mesh.mover(1).unwrap();
    let pose = MoverPose::new(1, [10., 20., 30.], [0., 0., 90.]);
    let vertices = math::mover_vertices(&mesh, &[pose]);
    assert_eq!(vertices.len(), part.uvs().len());
    for ((v, uv), luv) in vertices.iter().zip(part.uvs()).zip(part.lightmap_uvs()) {
        assert_eq!([v[6], v[7], v[8], v[9]], [uv[0], uv[1], luv[0], luv[1]]);
    }
}

#[test]
fn mover_ranges_cover_the_posed_vertices_in_material_order() {
    let mesh = load_map_mesh(&bsp(&BspOptions {
        brush: ("100 0 0", "0 0 0"),
        brush_class: "func_door",
        brush_blue: true,
        ..BspOptions::default()
    }))
    .unwrap();
    let ranges = math::mover_ranges(&mesh);
    assert_eq!(ranges, [(1, 0..6)]);
    let total: u32 = ranges.iter().map(|(_, r)| r.end - r.start).sum();
    assert_eq!(total as usize, math::mover_vertices(&mesh, &[]).len());
    let plain = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    assert!(math::mover_ranges(&plain).is_empty());
}

#[test]
fn a_pose_for_a_model_with_no_part_changes_nothing() {
    let mesh = door_mesh();
    let stray = MoverPose::new(7, [500., 0., 0.], [0., 45., 0.]);
    assert_eq!(
        math::mover_vertices(&mesh, &[stray]),
        math::mover_vertices(&mesh, &[])
    );
}

#[test]
fn a_map_without_moving_parts_has_no_mover_vertices() {
    let mesh = load_map_mesh(&bsp(&BspOptions::default())).unwrap();
    let pose = MoverPose::new(1, [0., 0., 50.], [0., 0., 0.]);
    assert!(math::mover_vertices(&mesh, &[pose]).is_empty());
}

#[test]
fn the_eye_comes_back_out_of_its_view_projection() {
    for (eye, yaw, pitch) in [
        ([50., 32., 200.], 0., 89.),
        ([-1200., 340., 64.], 135., -20.),
    ] {
        let got = math::eye_of(math::view_proj(eye, yaw, pitch, 16. / 9.));
        for axis in 0..3 {
            assert!(
                (got[axis] - eye[axis]).abs() < 0.5,
                "{got:?} against {eye:?}"
            );
        }
    }
}

#[test]
fn the_viewmodel_projection_spans_its_own_short_depth_range() {
    let m = math::viewmodel_proj(4. / 3.);
    assert!(project(m, [VIEWMODEL_NEAR, 0., 0.])[2].abs() < 1e-4);
    assert!((project(m, [VIEWMODEL_FAR, 0., 0.])[2] - 1.).abs() < 1e-4);
    on_screen_at(m, [20., 0., 0.], [0., 0.]);
}

#[test]
fn the_viewmodel_fov_is_54_degrees_across_at_4_3() {
    assert!((VIEWMODEL_TAN_HALF_VFOV - 27f32.to_radians().tan() * 0.75).abs() < 1e-3);
    // -Y is right of the eye.
    let across = 100. * VIEWMODEL_TAN_HALF_VFOV * 4. / 3.;
    on_screen_at(math::viewmodel_proj(4. / 3.), [100., -across, 0.], [1., 0.]);
}

#[test]
fn the_viewmodel_keeps_its_vertical_fov_at_every_aspect() {
    for aspect in [4. / 3., 16. / 9., 21. / 9.] {
        let m = math::viewmodel_proj(aspect);
        on_screen_at(m, [100., 0., 100. * VIEWMODEL_TAN_HALF_VFOV], [0., 1.]);
        on_screen_at(
            m,
            [100., -100. * VIEWMODEL_TAN_HALF_VFOV * aspect, 0.],
            [1., 0.],
        );
    }
}

fn clip(m: [[f32; 4]; 4], p: [f32; 3]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (row, slot) in out.iter_mut().enumerate() {
        *slot = m[0][row] * p[0] + m[1][row] * p[1] + m[2][row] * p[2] + m[3][row];
    }
    out
}

fn ndc(m: [[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    let c = clip(m, p);
    [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
}

#[test]
fn translated_draws_a_point_as_its_shifted_self() {
    let m = math::view_proj([10., 20., 30.], 40., 10., 1.5);
    let (t, p) = ([5., -7., 3.], [300., 100., 50.]);
    let a = clip(translated(m, t), p);
    let b = clip(m, [p[0] + t[0], p[1] + t[1], p[2] + t[2]]);
    assert!((0..4).all(|i| (a[i] - b[i]).abs() < 1e-2), "{a:?} {b:?}");
}

#[test]
fn a_sky_point_lands_on_screen_where_its_scaled_world_twin_does() {
    let eye = [100., 200., 300.];
    let m = math::view_proj(eye, 30., 5., 1.5);
    let (origin, scale) = ([-1376., 6840., 138.], 16.);
    let cam = [0, 1, 2].map(|i| origin[i] + eye[i] / scale);
    let d = [200., 100., -5.];
    let s = [0, 1, 2].map(|i| cam[i] + d[i]);
    let twin = [0, 1, 2].map(|i| scale * (s[i] - origin[i]));
    let (a, b) = (ndc(sky_view_proj(m, origin, scale), s), ndc(m, twin));
    assert!(
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4,
        "{a:?} {b:?}"
    );
    assert!(
        a[2] < b[2],
        "the sky is drawn in sky units, nearer than its twin"
    );
}

#[test]
fn the_cube_sits_around_the_eye_between_near_and_far() {
    let eye = [500., -40., 90.];
    let m = math::view_proj(eye, 120., -20., 1.5);
    let corner = [SKY_CUBE_HALF; 3];
    let a = clip(centred_view_proj(m), corner);
    let b = clip(m, [0, 1, 2].map(|i| eye[i] + corner[i]));
    assert!((0..4).all(|i| (a[i] - b[i]).abs() < 1e-2), "{a:?} {b:?}");
    assert!(SKY_CUBE_HALF > NEAR && SKY_CUBE_HALF * 3f32.sqrt() < FAR);
}

#[test]
fn each_sky_face_lies_on_its_side_and_shows_upright_and_unmirrored() {
    // rt +X, lf -X, bk +Y, ft -Y faced at yaw 0, 180, 90, 270; up and dn from yaw 0.
    let sides = [(0, 1.), (0, -1.), (1, 1.), (1, -1.), (2, 1.), (2, -1.)];
    let views = [
        (0., 0.),
        (180., 0.),
        (90., 0.),
        (270., 0.),
        (0., -89.),
        (0., 89.),
    ];
    for (k, face) in SKY_FACE_CORNERS.iter().enumerate() {
        let (axis, sign) = sides[k];
        assert!(face.iter().all(|c| c[axis] == sign), "face {k}");
        let (yaw, pitch) = views[k];
        let m = centred_view_proj(math::view_proj([0.; 3], yaw, pitch, 1.0));
        let [tl, tr, br, bl] = face.map(|c| ndc(m, c.map(|v| v * SKY_CUBE_HALF)));
        assert!(tl[0] < tr[0] && bl[0] < br[0], "face {k} is mirrored");
        assert!(tl[1] > bl[1] && tr[1] > br[1], "face {k} is upside down");
    }
}

#[test]
fn the_cube_has_two_triangles_a_face() {
    assert_eq!(sky_cube_vertices().len(), 36);
}

#[test]
fn prop_draws_carry_each_views_model_index_matrix_and_skin() {
    let at = |tick| {
        let scout = SnapshotPlayer::new(
            Team::Blue,
            TfClass::Scout,
            [0., 0., 64.],
            0.,
            0.,
            65.,
            false,
        );
        DemoSnapshot::new(tick, vec![scout])
    };
    let tracks = DemoTracks::from_keyframes(1. / 66., &[at(1000), at(1200)], vec![], None)
        .unwrap()
        .with_test_props(&[
            (1000, 70, "models/a.mdl", [1., 2., 3.], [0., 90., 0.], 2),
            (1000, 71, "models/b.mdl", [4., 5., 6.], [0.; 3], 0),
        ]);
    let draws: Vec<PropDraw> = math::prop_draws(tracks.props_at(1100.));
    let views: Vec<_> = tracks.props_at(1100.).collect();
    assert_eq!(draws.len(), 2);
    for (d, v) in draws.iter().zip(&views) {
        assert_eq!(
            (d.model, d.matrix, d.skin),
            (v.model_index(), v.matrix(), v.skin())
        );
    }
    assert_eq!((draws[0].model, draws[1].model), (0, 1));
}

#[test]
fn dynamic_slots_find_each_asked_model_by_path() {
    let asked = ["models/a.mdl", "models/b.mdl", "models/c.mdl"].map(String::from);
    assert_eq!(
        math::dynamic_slots(&asked, &["models/c.mdl", "models/a.mdl"]),
        [Some(1), None, Some(0)]
    );
    assert_eq!(math::dynamic_slots(&asked, &[]), [None, None, None]);
}

#[test]
fn dynamic_batches_follow_the_packs_looks_and_drop_the_rest() {
    let m = |x: f32| [[1., 0., 0., x], [0., 1., 0., 0.], [0., 0., 1., 0.]];
    let draws = [
        PropDraw {
            model: 2,
            matrix: m(1.),
            skin: 0,
        },
        PropDraw {
            model: 0,
            matrix: m(2.),
            skin: 1,
        },
        PropDraw {
            model: 1,
            matrix: m(3.),
            skin: 0,
        },
        PropDraw {
            model: 0,
            matrix: m(4.),
            skin: 1,
        },
        PropDraw {
            model: 0,
            matrix: m(5.),
            skin: 7,
        },
        PropDraw {
            model: 9,
            matrix: m(6.),
            skin: 0,
        },
    ];
    // Tracks model 0 is pack model 5, model 1 never loaded, model 2 is pack model 3.
    let slots = [Some(5), None, Some(3)];
    let (batches, bytes, origins) = math::dynamic_batches(
        &draws,
        &slots,
        &LookBatches::new(vec![(3, 0), (5, 1), (5, 2)]),
    );
    assert_eq!(
        batches,
        [
            PropBatch {
                model: 3,
                skin: 0,
                instances: 0..1
            },
            PropBatch {
                model: 5,
                skin: 1,
                instances: 1..3
            },
            PropBatch {
                model: 5,
                skin: 2,
                instances: 3..3
            },
        ]
    );
    assert_eq!(origins, [[1., 0., 0.], [2., 0., 0.], [4., 0., 0.]]);
    assert_eq!(bytes.len(), 3 * PROP_INSTANCE_BYTES);
    let float = |at: usize| f32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap());
    let base = |k: usize| u32::from_ne_bytes(bytes[k * 64 + 48..k * 64 + 52].try_into().unwrap());
    assert_eq!((float(12), float(64 + 12), float(128 + 12)), (1., 2., 4.));
    assert_eq!([base(0), base(1), base(2)], [NO_LIGHT; 3]);
    assert!((0..3).all(|k| bytes[k * 64 + 52..k * 64 + 64].iter().all(|b| *b == 0)));
}
