//! The real wgpu worker on this machine's GPU: lavapipe in CI's Linux jobs, WARP on Windows.
//! No adapter is a failure to fix, never a skip.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::support::demo_view_fixtures::{BspOptions, Split, bsp};
use crate::support::demo_viewer::DynamicLoad;
use crate::support::fake_props::{
    dynamic_prop_loader, no_skins, one_plate, plate, prop_at, prop_loader,
};
use crate::support::fake_rig::{
    Asked, FakeModels, FakeRig, SCATTERGUN, every_skin, fake_loader, items, look, pose_input,
    rig_loader, skin_loader, solid_texture, view_input, view_input_with,
};
use tf2tools_app::viewer::held::{ModelCaps, WEAPON_CACHE_BYTES};
use tf2tools_app::viewer::map_draw::{TextureLoader, core_textures};
use tf2tools_app::viewer::model_cache::MODEL_TEXTURE_POOL;
use tf2tools_app::viewer::prop_draw::{PropLoader, core_props};
use tf2tools_app::viewer::prop_pack::{
    MAX_PROP_INSTANCES, PROP_INSTANCE_BYTES, PROP_LIGHT_BUDGET, PROP_MESH_BUDGET,
    PROP_TEXTURE_BUDGET, PropGroup, PropPlace, PropScene,
};
use tf2tools_app::viewer::renderer::join_render_workers;
use tf2tools_app::viewer::rig::core_models;
use tf2tools_app::viewer::rig::{ModelLoader, RigLoader, core_rigs};
use tf2tools_app::viewer::skin_draw::{ModelSkins, SkinLoader, SkinLook};
use tf2tools_app::viewer::sky_draw::SkyLoader;
use tf2tools_app::viewer::stats::percentiles;
use tf2tools_app::viewer::{DrawRequest, RenderEvent, Renderer, SceneRenderer, math};
use tf2tools_app::viewer::{FrameStats, PlayerBox, PlayerDraw, ProjectileShot, PropDraw};
use tf2tools_core::ItemTables;
use tf2tools_core::SkyBox;
use tf2tools_core::load_map_mesh;
use tf2tools_core::{AnimSlots, MoverPose, Team, Tf2Install, TfClass, ViewInput, read_demo_tracks};
use tf2tools_core::{
    Lightmap, MapMesh, MapTexture, MapTextures, MaterialLook, Surface, TexelFormat, TextureLimits,
};

// The GPU tests take turns: the NVIDIA Vulkan/EGL driver deadlocks when one device is torn
// down while another comes up, and a quit join stops every live worker in the process.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn next_event(events: &async_channel::Receiver<RenderEvent>, what: &str) -> RenderEvent {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match events.try_recv() {
            Ok(event) => return event,
            Err(async_channel::TryRecvError::Closed) => panic!("the worker stopped before {what}"),
            Err(async_channel::TryRecvError::Empty) => {}
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ready_renderer() -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn();
    let events = renderer.events();
    match next_event(&events, "the device") {
        RenderEvent::Ready => {}
        RenderEvent::Failed(error) => panic!("this machine has no usable GPU adapter: {error}"),
        RenderEvent::Frame { .. } => panic!("a frame before Ready"),
        _ => panic!("expected Ready"),
    }
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    (renderer, events)
}

// Above the floors looking straight down, so the grey floors fill part of the view.
fn above(aspect: f32) -> [[f32; 4]; 4] {
    math::view_proj([50., 32., 200.], 0., 89., aspect)
}

#[test]
fn the_worker_renders_the_synthetic_map_and_stops_when_dropped() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq: 7,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    let RenderEvent::Frame { image, seq, .. } = next_event(&events, "the frame") else {
        panic!("expected a frame");
    };
    assert_eq!(seq, 7);
    let bytes = image.as_bytes(0).expect("one frame");
    assert_eq!(bytes.len(), 64 * 48 * 4);
    assert!(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[..] != bytes[..4]),
        "the image is one colour"
    );
    drop(renderer);
    wait_closed(&events);
}

// The worker closes its events only after destroying its device; waiting for that keeps the
// test process from exiting while a driver is still tearing down.
fn wait_closed(events: &async_channel::Receiver<RenderEvent>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !events.is_closed() {
        assert!(
            Instant::now() < deadline,
            "the worker outlived its Renderer"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_burst_of_draws_ends_on_the_newest_at_an_unaligned_width() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    // 30 px is 120 bytes a row, so every row comes back padded to 256.
    for seq in 1..=20 {
        renderer.draw(DrawRequest {
            width: 30,
            height: 20,
            view_proj: above(1.5),
            seq,
            players: Arc::from([]),
            projectiles: Arc::from([]),
            movers: Arc::from([]),
            props: Arc::from([]),
            viewmodel: None,
        });
    }
    let mut seen = Vec::new();
    while seen.last() != Some(&20) {
        let RenderEvent::Frame { image, seq, .. } = next_event(&events, "frame 20") else {
            panic!("expected frames");
        };
        assert_eq!(image.as_bytes(0).map(<[u8]>::len), Some(30 * 20 * 4));
        seen.push(seq);
    }
    assert!(
        seen.windows(2).all(|w| w[0] < w[1]),
        "frames out of order: {seen:?}"
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_dropped_renderer_leaves_no_worker_to_join() {
    let _turn = one_at_a_time();
    drop(Renderer::spawn());
    assert!(
        join_render_workers(Duration::from_secs(10)),
        "a render worker is still running 10 s after its Renderer dropped"
    );
}

// One frame of `view_proj` at 64x48 with a RED box standing at (50, 32, 100); the centre
// pixel as (r, g, b) from the BGRA readback.
fn centre_with_a_red_box(view_proj: [[f32; 4]; 4]) -> (u8, u8, u8) {
    let (renderer, events) = ready_renderer();
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj,
        seq: 1,
        players: Arc::from([PlayerDraw::from(PlayerBox {
            feet: [50., 32., 100.],
            yaw_deg: 0.,
            ducked: false,
            team: Team::Red,
        })]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    let RenderEvent::Frame { image, .. } = next_event(&events, "the frame") else {
        panic!("expected a frame");
    };
    let bytes = image.as_bytes(0).expect("one frame");
    let at = (24 * 64 + 32) * 4;
    let pixel = (bytes[at + 2], bytes[at + 1], bytes[at]);
    drop(renderer);
    wait_closed(&events);
    pixel
}

#[test]
fn a_red_box_under_the_camera_fills_the_centre_in_red() {
    let _turn = one_at_a_time();
    // From 18 units above the box's top (z 182), looking down.
    let (r, g, b) = centre_with_a_red_box(math::view_proj([50., 32., 200.], 0., 89., 64. / 48.));
    assert!(r > g && r > b, "centre pixel {:?}", (r, g, b));
}

#[test]
fn a_camera_inside_a_box_sees_out_of_it() {
    let _turn = one_at_a_time();
    // At a standing eye inside the box, looking down: back faces are culled.
    let (r, g, b) = centre_with_a_red_box(math::view_proj([50., 32., 168.], 0., 89., 64. / 48.));
    assert!(
        !(r > g && r > b),
        "the inside of the box showed: {:?}",
        (r, g, b)
    );
}

// One frame of the top-down view at 64x48 with `boxes`; the centre pixel as (r, g, b).
fn centre_of(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    boxes: Arc<[PlayerBox]>,
    seq: u64,
) -> (u8, u8, u8) {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: math::view_proj([50., 32., 200.], 0., 89., 64. / 48.),
        seq,
        players: boxes.iter().copied().map(PlayerDraw::from).collect(),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    let RenderEvent::Frame { image, .. } = next_event(events, "the frame") else {
        panic!("expected a frame");
    };
    let bytes = image.as_bytes(0).expect("one frame");
    let at = (24 * 64 + 32) * 4;
    (bytes[at + 2], bytes[at + 1], bytes[at])
}

fn standing(team: Team, x: f32) -> PlayerBox {
    PlayerBox {
        feet: [x, 32., 100.],
        yaw_deg: 0.,
        ducked: false,
        team,
    }
}

#[test]
fn the_box_buffer_grows_shrinks_and_clears_between_draws() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    let (r, g, b) = centre_of(&renderer, &events, Arc::from([standing(Team::Red, 50.)]), 1);
    assert!(r > g && r > b, "one red box: {:?}", (r, g, b));
    // 40 boxes outgrow any buffer sized for one; the BLU one under the camera must show.
    let mut many: Vec<PlayerBox> = (0..39)
        .map(|i| standing(Team::Red, 1000. + 60. * i as f32))
        .collect();
    many.push(standing(Team::Blue, 50.));
    let (r, _, b) = centre_of(&renderer, &events, Arc::from(many), 2);
    assert!(b > r, "the BLU box after growing: {:?}", (r, b));
    let (r, g, b) = centre_of(&renderer, &events, Arc::from([]), 3);
    assert!(
        !(r > g && r > b) && !(b > r && b > g),
        "no boxes left a box: {:?}",
        (r, g, b)
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn quit_stops_a_live_renderer_and_joins_it_quickly() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    let started = Instant::now();
    assert!(
        join_render_workers(Duration::from_secs(2)),
        "a worker outlived the quit join"
    );
    let took = started.elapsed();
    assert!(
        took < Duration::from_millis(500),
        "the quit join took {took:?}"
    );
    assert!(events.is_closed(), "the worker's events are still open");
    // A renderer whose worker stopped takes draws without panicking.
    renderer.draw(DrawRequest {
        width: 8,
        height: 8,
        view_proj: above(1.),
        seq: 1,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    drop(renderer);
}

#[test]
fn a_renderer_opened_after_one_closes_waits_for_its_teardown() {
    let _turn = one_at_a_time();
    // This guards the order of teardown and creation; it does not reproduce the driver race.
    for _ in 0..3 {
        let (first, first_events) = ready_renderer();
        drop(first);
        // The second device must not come up while the first is still being destroyed.
        let (second, events) = ready_renderer();
        assert!(
            first_events.is_closed(),
            "the new device came up before the old one was torn down"
        );
        drop(second);
        wait_closed(&events);
    }
}

#[test]
fn a_dropped_renderer_ends_its_worker_without_any_join() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_shot_draws_lighter_than_its_box_and_moves_under_unchanged_boxes() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_renderer();
    let boxed = centre_of(&renderer, &events, Arc::from([standing(Team::Red, 50.)]), 1);
    // One box list for both frames, so only the shots tell them apart.
    let none: Arc<[PlayerDraw]> = Arc::from([]);
    let centre = |seq: u64, x: f32| {
        let shot = ProjectileShot {
            position: [x, 32., 150.],
            heading: Some([1., 0., 0.]),
            long: true,
            team: Team::Red,
            scale: 1.0,
        };
        renderer.draw(DrawRequest {
            width: 64,
            height: 48,
            view_proj: math::view_proj([50., 32., 200.], 0., 89., 64. / 48.),
            seq,
            players: Arc::clone(&none),
            projectiles: Arc::from([shot]),
            movers: Arc::from([]),
            props: Arc::from([]),
            viewmodel: None,
        });
        let RenderEvent::Frame { image, .. } = next_event(&events, "the frame") else {
            panic!("expected a frame");
        };
        let bytes = image.as_bytes(0).expect("one frame");
        let at = (24 * 64 + 32) * 4;
        (bytes[at + 2], bytes[at + 1], bytes[at])
    };
    let (r, g, b) = centre(2, 50.);
    assert!(r > g && r > b, "the rocket is not red: {:?}", (r, g, b));
    assert!(
        g > boxed.1,
        "the rocket {:?} is no lighter than the box {boxed:?}",
        (r, g, b)
    );
    let (r, g, b) = centre(3, 1000.);
    assert!(
        !(r > g && r > b),
        "the moved rocket stayed: {:?}",
        (r, g, b)
    );
    drop(renderer);
    wait_closed(&events);
}

fn ready_with(loader: RigLoader, models: bool) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with(loader);
    let events = renderer.events();
    match next_event(&events, "the device") {
        RenderEvent::Ready => {}
        RenderEvent::Failed(error) => panic!("no usable GPU adapter: {error}"),
        _ => panic!("expected Ready"),
    }
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    if models {
        renderer.load_models(PathBuf::from("fake-tf"));
    }
    (renderer, events)
}

fn posed(team: Team, feet: [f32; 3]) -> PlayerDraw {
    let body = PlayerBox {
        feet,
        yaw_deg: 0.,
        ducked: false,
        team,
    };
    PlayerDraw {
        body,
        anim: Some(pose_input(team, TfClass::Scout, feet)),
    }
}

// One top-down 64x48 frame of `players`, waiting for exactly that frame and keeping rig events
// seen on the way in `rigs`; its centre pixel as (r, g, b) and its stats.
fn frame_of(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    players: Arc<[PlayerDraw]>,
    seq: u64,
    rigs: &mut Vec<(TfClass, bool)>,
) -> ((u8, u8, u8), FrameStats) {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq,
        players,
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    loop {
        match next_event(events, "the frame") {
            RenderEvent::Frame {
                image,
                seq: got,
                stats,
            } if got == seq => {
                let bytes = image.as_bytes(0).expect("one frame");
                let at = (24 * 64 + 32) * 4;
                return ((bytes[at + 2], bytes[at + 1], bytes[at]), stats);
            }
            RenderEvent::RigLoaded { class, loaded } => rigs.push((class, loaded)),
            _ => {}
        }
    }
}

fn next_rig(
    events: &async_channel::Receiver<RenderEvent>,
    rigs: &mut Vec<(TfClass, bool)>,
) -> (TfClass, bool) {
    if !rigs.is_empty() {
        return rigs.remove(0);
    }
    loop {
        if let RenderEvent::RigLoaded { class, loaded } = next_event(events, "a rig") {
            return (class, loaded);
        }
    }
}

fn red_scout() -> Arc<[PlayerDraw]> {
    Arc::from([posed(Team::Red, [50., 32., 100.])])
}

fn is_red((r, g, b): (u8, u8, u8)) -> bool {
    r > g && r > b
}

#[test]
fn a_loaded_rig_replaces_the_box_and_a_new_folder_forgets_it() {
    let _turn = one_at_a_time();
    let (loader, calls) = fake_loader(Some([500., 0., 0.]));
    let (renderer, events) = ready_with(loader, true);
    let mut rigs = Vec::new();
    assert!(
        is_red(frame_of(&renderer, &events, red_scout(), 1, &mut rigs).0),
        "the box while loading"
    );
    assert_eq!(next_rig(&events, &mut rigs), (TfClass::Scout, true));
    let (pixel, stats) = frame_of(&renderer, &events, red_scout(), 2, &mut rigs);
    assert!(
        !is_red(pixel),
        "a box stayed where the model left: {pixel:?}"
    );
    assert!(
        stats.pose > Duration::ZERO,
        "the modelled player was not posed"
    );
    // Another folder: the class is a box again until its rig is read once more.
    renderer.load_models(PathBuf::from("other-tf"));
    assert!(is_red(
        frame_of(&renderer, &events, red_scout(), 3, &mut rigs).0
    ));
    assert_eq!(next_rig(&events, &mut rigs), (TfClass::Scout, true));
    drop(renderer);
    wait_closed(&events);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_class_whose_rig_fails_stays_a_box_and_is_asked_for_once() {
    let _turn = one_at_a_time();
    let (loader, calls) = fake_loader(None);
    let (renderer, events) = ready_with(loader, true);
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, red_scout(), 1, &mut rigs);
    assert_eq!(next_rig(&events, &mut rigs), (TfClass::Scout, false));
    for seq in 2..=3 {
        assert!(
            is_red(frame_of(&renderer, &events, red_scout(), seq, &mut rigs).0),
            "the fallback box"
        );
    }
    drop(renderer);
    wait_closed(&events);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn players_without_pose_input_or_without_models_never_ask_for_a_rig() {
    let _turn = one_at_a_time();
    let unposed: Arc<[PlayerDraw]> = Arc::from([PlayerDraw::from(standing(Team::Red, 50.))]);
    for (models, players) in [(true, unposed), (false, red_scout())] {
        let (loader, calls) = fake_loader(Some([500., 0., 0.]));
        let (renderer, events) = ready_with(loader, models);
        let mut rigs = Vec::new();
        for seq in 1..=2 {
            assert!(
                is_red(frame_of(&renderer, &events, Arc::clone(&players), seq, &mut rigs).0),
                "the box"
            );
        }
        // The worker and any loader request are gone, so a late call cannot slip past the count.
        drop(renderer);
        wait_closed(&events);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(rigs.is_empty());
    }
}

#[test]
fn the_same_players_twice_are_posed_once() {
    let _turn = one_at_a_time();
    let (loader, _) = fake_loader(Some([500., 0., 0.]));
    let (renderer, events) = ready_with(loader, true);
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, red_scout(), 1, &mut rigs);
    next_rig(&events, &mut rigs);
    let players = red_scout();
    assert!(
        frame_of(&renderer, &events, Arc::clone(&players), 2, &mut rigs)
            .1
            .pose
            > Duration::ZERO
    );
    assert_eq!(
        frame_of(&renderer, &events, players, 3, &mut rigs).1.pose,
        Duration::ZERO
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_posed_model_stands_on_its_feet_in_its_team_colour() {
    let _turn = one_at_a_time();
    let (loader, _) = fake_loader(Some([0., 0., 0.]));
    let (renderer, events) = ready_with(loader, true);
    let mut rigs = Vec::new();
    let blu = || -> Arc<[PlayerDraw]> { Arc::from([posed(Team::Blue, [50., 32., 100.])]) };
    frame_of(&renderer, &events, blu(), 1, &mut rigs);
    assert_eq!(next_rig(&events, &mut rigs), (TfClass::Scout, true));
    let ((r, _, b), _) = frame_of(&renderer, &events, blu(), 2, &mut rigs);
    assert!(b > r, "the BLU model: {:?}", (r, b));
    assert!(
        is_red(frame_of(&renderer, &events, red_scout(), 3, &mut rigs).0),
        "the RED model"
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn the_palette_grows_for_many_models_and_each_keeps_its_own_block() {
    let _turn = one_at_a_time();
    let (loader, _) = fake_loader(Some([0., 0., 0.]));
    let (renderer, events) = ready_with(loader, true);
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, red_scout(), 1, &mut rigs);
    next_rig(&events, &mut rigs);
    // 40 models outgrow a palette sized for one; the BLU one, last, stands under the camera.
    let mut many: Vec<PlayerDraw> = (0..39)
        .map(|i| posed(Team::Red, [1000. + 60. * i as f32, 32., 100.]))
        .collect();
    many.push(posed(Team::Blue, [50., 32., 100.]));
    let ((r, _, b), _) = frame_of(&renderer, &events, Arc::from(many), 2, &mut rigs);
    assert!(b > r, "the BLU model after growing: {:?}", (r, b));
    drop(renderer);
    wait_closed(&events);
}

#[test]
#[ignore = "needs a TF2 install and the koth demo; run with --release"]
fn the_worker_poses_the_koth_players_at_p95_within_a_millisecond() {
    let _turn = one_at_a_time();
    let game = std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
    let tf = Tf2Install::from_path(Path::new(&game))
        .expect("a TF2 install")
        .tf_dir();
    let dem = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO names the koth demo");
    let tracks = read_demo_tracks(Path::new(&dem), &AtomicBool::new(false)).expect("tracks");
    let slots = AnimSlots::read(&tf).unwrap_or_default();
    let (renderer, events) = ready_with(tf2tools_app::viewer::rig::core_rigs(), false);
    renderer.load_models(tf);
    let (first, last) = (
        f64::from(tracks.first_tick()),
        f64::from(tracks.last_tick()),
    );
    let draws: Vec<Arc<[PlayerDraw]>> = (0..600)
        .map(|i| {
            math::player_draws(
                &tracks,
                first + (last - first) * f64::from(i) / 600.,
                None,
                &slots,
            )
        })
        .collect();
    let wanted: HashSet<TfClass> = draws
        .iter()
        .flat_map(|d| d.iter().filter_map(|p| p.anim.map(|a| a.class())))
        .collect();
    // The first pass asks for every class shown; the second, with all loaded, is measured.
    let (mut rigs, mut seq) = (Vec::new(), 0);
    for players in &draws {
        seq += 1;
        frame_of(&renderer, &events, Arc::clone(players), seq, &mut rigs);
    }
    let mut loaded = HashSet::new();
    while loaded.len() < wanted.len() {
        let (class, ok) = next_rig(&events, &mut rigs);
        assert!(ok, "{class:?} did not load");
        loaded.insert(class);
    }
    let mut poses: Vec<Duration> = Vec::new();
    for players in &draws {
        seq += 1;
        poses.push(
            frame_of(&renderer, &events, Arc::clone(players), seq, &mut rigs)
                .1
                .pose,
        );
    }
    poses.sort_unstable();
    let rank = |p: usize| poses[(poses.len() * p).div_ceil(100) - 1];
    println!(
        "worker pose: {} classes, p50 {:?} p95 {:?} max {:?}",
        wanted.len(),
        rank(50),
        rank(95),
        rank(100)
    );
    assert!(rank(95) <= Duration::from_millis(1), "p95 {:?}", rank(95));
    drop(renderer);
    wait_closed(&events);
}

// The real-install budget: the textures and lightmap of a full koth map reach the GPU within
// a second and a half of the page asking, timed from the request the page makes.
#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn a_real_map_textures_within_a_second_and_a_half_of_the_request() {
    let _turn = one_at_a_time();
    let tf =
        PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf");
    let map = tf.join("maps/koth_product_final.bsp");
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(matches!(
        next_event(&events, "the device"),
        RenderEvent::Ready
    ));
    renderer.load_scene(Arc::new(tf2tools_core::load_map_file(&map).unwrap()));
    let start = Instant::now();
    renderer.load_textures(tf, map);
    assert!(wait_textures(&events), "the real textures failed");
    let took = start.elapsed().as_secs_f64();
    println!("koth_product_final textured in {took:.3} s");
    assert!(took <= 1.5, "{took:.3} s");
    drop(renderer);
    wait_closed(&events);
}

// The centre pixel of a top-down 64x48 frame over (132, 32), where only the fixture's door
// rests, in DEV/BLUE when `blue`, with `movers` posing it.
fn centre_over_a_door(blue: bool, movers: Arc<[MoverPose]>) -> (u8, u8, u8) {
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions {
            brush: ("100 0 0", "0 0 0"),
            brush_class: "func_door",
            brush_blue: blue,
            ..BspOptions::default()
        }))
        .unwrap(),
    ));
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: math::view_proj([132., 32., 200.], 0., 89., 64. / 48.),
        seq: 1,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers,
        props: Arc::from([]),
        viewmodel: None,
    });
    let RenderEvent::Frame { image, .. } = next_event(&events, "the frame") else {
        panic!("expected a frame");
    };
    let bytes = image.as_bytes(0).expect("one frame");
    let at = (24 * 64 + 32) * 4;
    let pixel = (bytes[at + 2], bytes[at + 1], bytes[at]);
    drop(renderer);
    wait_closed(&events);
    pixel
}

#[test]
fn a_door_draws_at_rest_and_moves_away_with_its_pose() {
    let _turn = one_at_a_time();
    let empty = centre_over_a_door(
        false,
        Arc::from([MoverPose::new(1, [500., 0., 0.], [0.; 3])]),
    );
    let rest = centre_over_a_door(false, Arc::from([]));
    assert!(
        rest.0 > empty.0 + 40,
        "the door at rest {rest:?} against the opened view {empty:?}"
    );
}

#[test]
fn a_door_draws_in_its_own_material() {
    let _turn = one_at_a_time();
    let (r, g, b) = centre_over_a_door(true, Arc::from([]));
    assert!(b > r + 40 && b > g + 20, "{:?}", (r, g, b));
}

#[test]
fn a_translucent_door_blends_over_the_floor_under_it() {
    let _turn = one_at_a_time();
    // The blue door rests 1 unit over the red floor; its glass needs the loaded surfaces, which
    // arrive in their own time, so frames are drawn until the blend shows or time runs out.
    let (renderer, events) = textured(
        two_layer([255, 0, 0, 255], [0, 0, 255, 128], Surface::Translucent),
        BspOptions {
            brush_class: "func_door",
            ..blue_on_top()
        },
    );
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    let blended = |(r, g, b): (u8, u8, u8)| r > 30 && b > 30 && g < 30;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seq = 0;
    let pixel = loop {
        seq += 1;
        let pixel = centre_pixel(&renderer, &events, seq);
        if blended(pixel) || Instant::now() > deadline {
            break pixel;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(blended(pixel), "the door's glass did not blend: {pixel:?}");
    drop(renderer);
    wait_closed(&events);
}

// A renderer showing `opts`'s map, with the camera above (50, 32) looking down.
fn ready_with_map(opts: BspOptions) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&opts)).unwrap()));
    (renderer, events)
}

// The centre pixel of one 64x48 frame looking straight down, as (r, g, b).
fn centre_pixel(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    seq: u64,
) -> (u8, u8, u8) {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    loop {
        if let RenderEvent::Frame {
            image, seq: got, ..
        } = next_event(events, "the frame")
            && got == seq
        {
            let bytes = image.as_bytes(0).expect("one frame");
            let at = (24 * 64 + 32) * 4;
            return (bytes[at + 2], bytes[at + 1], bytes[at]);
        }
    }
}

// The blue brush lifted 1 unit over the world floor, under the camera.
fn blue_on_top() -> BspOptions {
    BspOptions {
        brush: ("0 0 1", "0 0 0"),
        brush_blue: true,
        ..BspOptions::default()
    }
}

#[test]
fn before_textures_each_material_draws_in_its_reflectivity_colour() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_with_map(blue_on_top());
    let (r, g, b) = centre_pixel(&renderer, &events, 1);
    assert!(b > r && b > g, "the blue material drew {:?}", (r, g, b));
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn the_grey_world_still_draws_grey() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_with_map(BspOptions {
        brush: ("200 0 0", "0 0 0"),
        ..BspOptions::default()
    });
    let (r, g, b) = centre_pixel(&renderer, &events, 1);
    assert!(
        r > 40 && r.abs_diff(g) < 8 && g.abs_diff(b) < 8,
        "{:?}",
        (r, g, b)
    );
    drop(renderer);
    wait_closed(&events);
}

// An RGBA8 4x4 texture of one colour with its 2x2 and 1x1 mips.
fn solid(rgba: [u8; 4]) -> MapTexture {
    let level = |side: usize| rgba.repeat(side * side);
    MapTexture::new(
        4,
        4,
        TexelFormat::Rgba8Srgb,
        vec![level(4), level(2), level(1)],
    )
}

// `fake_loader` is taken by the fake rig import, so the texture fake has its own name.
fn texture_loader(
    make: impl Fn(&MapMesh, TextureLimits, &AtomicBool) -> Result<MapTextures, String>
    + Send
    + Sync
    + 'static,
) -> TextureLoader {
    Arc::new(
        move |_tf: &Path,
              _map: &Path,
              mesh: &MapMesh,
              limits: TextureLimits,
              cancel: &AtomicBool| { make(mesh, limits, cancel) },
    )
}

fn textured(
    loader: TextureLoader,
    opts: BspOptions,
) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with_loaders(core_rigs(), loader);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&opts)).unwrap()));
    (renderer, events)
}

fn wait_textures(events: &async_channel::Receiver<RenderEvent>) -> bool {
    loop {
        if let RenderEvent::TexturesLoaded { loaded } = next_event(events, "the textures") {
            return loaded;
        }
    }
}

fn world_only() -> BspOptions {
    BspOptions {
        brush: ("200 0 0", "0 0 0"),
        ..BspOptions::default()
    }
}

#[test]
fn loaded_textures_replace_the_flat_colour() {
    let _turn = one_at_a_time();
    let loader = texture_loader(|mesh, _, _| {
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        Ok(MapTextures::new(
            vec![solid([255, 0, 0, 255])],
            looks,
            None,
            0,
        ))
    });
    let (renderer, events) = textured(loader, world_only());
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    assert!(wait_textures(&events));
    let (r, g, b) = centre_pixel(&renderer, &events, 1);
    assert!(r > 100 && g < 40 && b < 40, "{:?}", (r, g, b));
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_failing_or_panicking_loader_leaves_the_flat_map() {
    let _turn = one_at_a_time();
    for loader in [
        texture_loader(|_, _, _| Err("no textures".into())),
        texture_loader(|_, _, _| panic!("a broken texture")),
    ] {
        let (renderer, events) = textured(loader, world_only());
        renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
        assert!(!wait_textures(&events));
        let (r, g, b) = centre_pixel(&renderer, &events, 1);
        assert!(
            r > 40 && r.abs_diff(g) < 8 && g.abs_diff(b) < 8,
            "{:?}",
            (r, g, b)
        );
        drop(renderer);
        wait_closed(&events);
    }
}

#[test]
fn a_result_for_an_older_scene_is_dropped_and_its_load_cancelled() {
    let _turn = one_at_a_time();
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&saw_cancel);
    let loader = texture_loader(move |mesh, _, cancel| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        Ok(MapTextures::new(
            vec![solid([255, 0, 0, 255])],
            looks,
            None,
            0,
        ))
    });
    let (renderer, events) = textured(loader, world_only());
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&world_only())).unwrap()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !saw_cancel.load(Ordering::Relaxed) {
        assert!(
            Instant::now() < deadline,
            "the old load was never cancelled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    let (r, g, b) = centre_pixel(&renderer, &events, 1);
    assert!(
        r.abs_diff(g) < 8 && g.abs_diff(b) < 8,
        "a stale texture drew: {:?}",
        (r, g, b)
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_bc1_texture_uploads_with_its_sub_block_mips_when_the_device_has_bc() {
    let _turn = one_at_a_time();
    // One solid-red BC1 block per level (colour0 0xF800, indices 0), for 4x4, 2x2 and 1x1.
    let block = vec![0x00, 0xF8, 0, 0, 0, 0, 0, 0];
    let used_bc = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&used_bc);
    let loader = texture_loader(move |mesh, limits, _| {
        let texture = if limits.compressed() {
            seen.store(true, Ordering::Relaxed);
            MapTexture::new(
                4,
                4,
                TexelFormat::Bc1,
                vec![block.clone(), block.clone(), block.clone()],
            )
        } else {
            solid([255, 0, 0, 255])
        };
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        Ok(MapTextures::new(vec![texture], looks, None, 0))
    });
    let (renderer, events) = textured(loader, world_only());
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    assert!(wait_textures(&events));
    let (r, g, b) = centre_pixel(&renderer, &events, 1);
    assert!(r > 100 && g < 40 && b < 40, "{:?}", (r, g, b));
    println!("BC path taken: {}", used_bc.load(Ordering::Relaxed));
    drop(renderer);
    wait_closed(&events);
}

// Rgb9e5 words for a grey of 0.25 and of 1.0: mantissa 256 with exponents 14 and 16.
const GREY_QUARTER: u32 = 256 | 256 << 9 | 256 << 18 | 14 << 27;
const GREY_ONE: u32 = 256 | 256 << 9 | 256 << 18 | 16 << 27;

fn lit_world(word: u32) -> TextureLoader {
    texture_loader(move |mesh, _, _| {
        let side = mesh.lightmap_layout().expect("a lit map").side();
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        let lightmap = Lightmap::new(side, vec![word; (side * side) as usize]);
        Ok(MapTextures::new(
            vec![solid([128, 128, 128, 255])],
            looks,
            Some(lightmap),
            0,
        ))
    })
}

fn lit_opts() -> BspOptions {
    let lighting: Vec<u8> = (0..25).flat_map(|_| [255u8, 255, 255, 0]).collect();
    BspOptions {
        lit: true,
        lighting: Some(lighting),
        ..world_only()
    }
}

fn centre_after_textures(loader: TextureLoader, opts: BspOptions) -> (u8, u8, u8) {
    let (renderer, events) = textured(loader, opts);
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    assert!(wait_textures(&events), "the textures did not load");
    let pixel = centre_pixel(&renderer, &events, 1);
    drop(renderer);
    wait_closed(&events);
    pixel
}

#[test]
fn the_lightmap_darkens_and_brightens_the_texture() {
    let _turn = one_at_a_time();
    let dim = centre_after_textures(lit_world(GREY_QUARTER), lit_opts());
    let bright = centre_after_textures(lit_world(GREY_ONE), lit_opts());
    assert!(dim.0 + 40 < bright.0, "dim {dim:?} bright {bright:?}");
    // Source's 2x overbright doubles a lightmap stored at half its gamma-encoded light, so in
    // linear light a lightmap of 1.0 leaves the 128 grey texel at its own colour.
    assert!(
        bright.0.abs_diff(128) < 12,
        "not the game's brightness: {bright:?}"
    );
}

#[test]
fn a_face_without_a_lightmap_tile_draws_at_its_own_colour() {
    let _turn = one_at_a_time();
    // The core loader fills the real atlas: the lit floor's tile and the neutral tile that the
    // untiled brush on top samples. That brush must come out at its 128 grey texel.
    let dir = tempfile::tempdir().expect("a temp dir");
    let map = dir.path().join("m.bsp");
    let opts = BspOptions {
        brush: ("0 0 1", "0 0 0"),
        ..lit_opts()
    };
    std::fs::write(&map, bsp(&opts)).expect("the map written");
    let (tf, path) = (dir.path().to_path_buf(), map.clone());
    let loader = texture_loader(move |mesh, limits, cancel| {
        let real = tf2tools_core::load_map_textures(&tf, &path, mesh, limits, cancel)
            .map_err(|e| e.to_string())?;
        let lightmap = real.lightmap().expect("a lit map");
        let lightmap = Lightmap::new(lightmap.side(), lightmap.texels().to_vec());
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        Ok(MapTextures::new(
            vec![solid([128, 128, 128, 255])],
            looks,
            Some(lightmap),
            0,
        ))
    });
    let (r, g, b) = centre_after_textures(loader, opts);
    assert!(
        r.abs_diff(128) < 12,
        "the untiled face drew {:?}",
        (r, g, b)
    );
}

fn two_layer(world: [u8; 4], top: [u8; 4], surface: Surface) -> TextureLoader {
    texture_loader(move |mesh, _, _| {
        // Material 0 is the world, material 1 the brush on top.
        let looks = vec![
            MaterialLook::new(Some(0), Surface::Opaque),
            MaterialLook::new(Some(1), surface),
        ];
        assert_eq!(mesh.materials().len(), 2, "the world and the brush");
        Ok(MapTextures::new(
            vec![solid(world), solid(top)],
            looks,
            None,
            0,
        ))
    })
}

#[test]
fn an_alpha_tested_hole_shows_what_is_under_it() {
    let _turn = one_at_a_time();
    // Alpha 100 is under the 0.5 cutoff: discarded outright, not blended in.
    let (r, _, b) = centre_after_textures(
        two_layer([255, 0, 0, 255], [0, 0, 255, 100], Surface::AlphaTest),
        blue_on_top(),
    );
    assert!(r > b && b < 10, "the cut-out blue still drew: {:?}", (r, b));
    // Alpha 160 is over it: drawn solid, nothing of the red below shows.
    let (r, _, b) = centre_after_textures(
        two_layer([255, 0, 0, 255], [0, 0, 255, 160], Surface::AlphaTest),
        blue_on_top(),
    );
    assert!(
        b > 100 && r < 10,
        "the kept blue was not solid: {:?}",
        (r, b)
    );
}

#[test]
fn a_translucent_surface_blends_over_what_is_under_it() {
    let _turn = one_at_a_time();
    let (r, _, b) = centre_after_textures(
        two_layer([255, 0, 0, 255], [0, 0, 255, 128], Surface::Translucent),
        blue_on_top(),
    );
    assert!(r > 30 && b > 30, "not blended: {:?}", (r, b));
}

#[test]
fn water_blends_its_tint_in_place_of_its_texture() {
    let _turn = one_at_a_time();
    // The water's texture is opaque green; only its blue tint at half alpha may show.
    let (r, g, b) = centre_after_textures(
        two_layer(
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            Surface::Water { tint: [0., 0., 1.] },
        ),
        blue_on_top(),
    );
    assert!(r > 30 && b > 30 && g < 30, "not a tint: {:?}", (r, g, b));
    // `$fogcolor` is gamma-encoded: a half blue tint is about 0.21 linear and lands near 85
    // after half-alpha blending and the top shade; used as linear it would land near 129.
    let (_, _, b) = centre_after_textures(
        two_layer(
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            Surface::Water {
                tint: [0., 0., 0.5],
            },
        ),
        blue_on_top(),
    );
    assert!((70..105).contains(&b), "the tint was not decoded: {b}");
}

#[test]
fn a_box_behind_a_translucent_surface_still_shows() {
    let _turn = one_at_a_time();
    // The translucent blue brush at z 150 sits between the camera and a red box standing on a
    // green floor. This pins the draw order: glass drawn before the box with depth writes on
    // would hide it and no red would show.
    let (renderer, events) = textured(
        two_layer([0, 255, 0, 255], [0, 0, 255, 128], Surface::Translucent),
        BspOptions {
            brush: ("0 0 150", "0 0 0"),
            brush_blue: true,
            ..BspOptions::default()
        },
    );
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    assert!(wait_textures(&events));
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq: 1,
        players: Arc::from([PlayerDraw::from(PlayerBox {
            feet: [50., 32., 0.],
            yaw_deg: 0.,
            ducked: false,
            team: Team::Red,
        })]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    // The props' answer to the texture load may still be on its way.
    let image = loop {
        match next_event(&events, "the frame") {
            RenderEvent::Frame { image, .. } => break image,
            RenderEvent::PropsLoaded { .. } | RenderEvent::PropTexturesLoaded { .. } => {}
            _ => panic!("expected a frame"),
        }
    };
    let bytes = image.as_bytes(0).expect("one frame");
    let at = (24 * 64 + 32) * 4;
    let (r, b) = (bytes[at + 2], bytes[at]);
    // Glass over the box tips the pixel to blue; the box drawn over the glass stays red.
    assert!(r > 30 && b > r, "the box behind the glass: {:?}", (r, b));
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn an_unlit_surface_ignores_the_lightmap() {
    let _turn = one_at_a_time();
    let unlit = texture_loader(|mesh, _, _| {
        let side = mesh.lightmap_layout().unwrap().side();
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Unlit))
            .collect();
        let lightmap = Lightmap::new(side, vec![GREY_QUARTER; (side * side) as usize]);
        Ok(MapTextures::new(
            vec![solid([128, 128, 128, 255])],
            looks,
            Some(lightmap),
            0,
        ))
    });
    let unlit_px = centre_after_textures(unlit, lit_opts());
    let dim = centre_after_textures(lit_world(GREY_QUARTER), lit_opts());
    assert!(unlit_px.0 > dim.0 + 20, "unlit {unlit_px:?} dim {dim:?}");
}

// A renderer over `models` and the synthetic map with the folder "fake-tf".
fn ready_with_models(models: ModelLoader) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with_models(models, core_textures());
    let events = renderer.events();
    match next_event(&events, "the device") {
        RenderEvent::Ready => {}
        RenderEvent::Failed(error) => panic!("no usable GPU adapter: {error}"),
        _ => panic!("expected Ready"),
    }
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(PathBuf::from("fake-tf"));
    (renderer, events)
}

fn posed_as(team: Team, class: TfClass, feet: [f32; 3]) -> PlayerDraw {
    let body = PlayerBox {
        feet,
        yaw_deg: 0.,
        ducked: false,
        team,
    };
    PlayerDraw {
        body,
        anim: Some(pose_input(team, class, feet)),
    }
}

#[test]
fn one_source_per_folder_serves_every_class() {
    let _turn = one_at_a_time();
    let (models, asked) = FakeModels {
        rig: Some([500., 0., 0.]),
        ..FakeModels::default()
    }
    .loader();
    let (renderer, events) = ready_with_models(models);
    let players: Arc<[PlayerDraw]> = Arc::from([
        posed_as(Team::Red, TfClass::Scout, [50., 32., 100.]),
        posed_as(Team::Red, TfClass::Soldier, [400., 32., 100.]),
    ]);
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, Arc::clone(&players), 1, &mut rigs);
    let got: HashSet<(TfClass, bool)> =
        [next_rig(&events, &mut rigs), next_rig(&events, &mut rigs)].into();
    assert_eq!(
        got,
        [(TfClass::Scout, true), (TfClass::Soldier, true)].into()
    );
    assert_eq!(asked.opens.load(Ordering::SeqCst), 1);
    renderer.load_models(PathBuf::from("other-tf"));
    frame_of(&renderer, &events, players, 2, &mut rigs);
    next_rig(&events, &mut rigs);
    drop(renderer);
    wait_closed(&events);
    assert_eq!(asked.opens.load(Ordering::SeqCst), 2);
}

#[test]
fn a_folder_that_fails_to_open_leaves_each_class_a_box_asked_once() {
    let _turn = one_at_a_time();
    let (models, asked) = FakeModels {
        open_fails: true,
        ..FakeModels::default()
    }
    .loader();
    let (renderer, events) = ready_with_models(models);
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, red_scout(), 1, &mut rigs);
    assert_eq!(next_rig(&events, &mut rigs), (TfClass::Scout, false));
    for seq in 2..=3 {
        assert!(is_red(
            frame_of(&renderer, &events, red_scout(), seq, &mut rigs).0
        ));
    }
    drop(renderer);
    wait_closed(&events);
    assert_eq!(asked.opens.load(Ordering::SeqCst), 1);
    assert_eq!(asked.rigs.load(Ordering::SeqCst), 0);
    assert!(rigs.is_empty(), "a failed class was asked again");
}

// `ready_with_models`, with the viewport's weapon-model table for "fake-tf" set to `ITEMS`.
fn ready_armed(models: ModelLoader) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let (renderer, events) = ready_with_models(models);
    renderer.load_weapons(PathBuf::from("fake-tf"), items());
    (renderer, events)
}

fn armed(team: Team, feet: [f32; 3], weapon: Option<u32>) -> PlayerDraw {
    let mut draw = posed(team, feet);
    draw.anim = draw.anim.map(|a| a.with_weapon(weapon));
    draw
}

// Rig and weapon load events seen while waiting for frames.
#[derive(Default)]
struct Loads {
    rigs: Vec<(TfClass, bool)>,
    weapons: Vec<(String, bool)>,
}

// One top-down 64x48 frame of `players`; its centre pixel as (r, g, b).
fn frame_loads(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    players: Arc<[PlayerDraw]>,
    seq: u64,
    loads: &mut Loads,
) -> (u8, u8, u8) {
    let view_proj = above(64. / 48.);
    let projectiles = Arc::from([]);
    let movers = Arc::from([]);
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj,
        seq,
        players,
        projectiles,
        movers,
        props: Arc::from([]),
        viewmodel: None,
    });
    loop {
        match next_event(events, "the frame") {
            RenderEvent::Frame {
                image, seq: got, ..
            } if got == seq => {
                let bytes = image.as_bytes(0).expect("one frame");
                let at = (24 * 64 + 32) * 4;
                return (bytes[at + 2], bytes[at + 1], bytes[at]);
            }
            RenderEvent::RigLoaded { class, loaded } => loads.rigs.push((class, loaded)),
            RenderEvent::WeaponLoaded { path, loaded } => loads.weapons.push((path, loaded)),
            _ => {}
        }
    }
}

fn wait_rig(events: &async_channel::Receiver<RenderEvent>, loads: &mut Loads) -> (TfClass, bool) {
    next_rig(events, &mut loads.rigs)
}

fn wait_weapon(events: &async_channel::Receiver<RenderEvent>, loads: &mut Loads) -> (String, bool) {
    if !loads.weapons.is_empty() {
        return loads.weapons.remove(0);
    }
    loop {
        match next_event(events, "a weapon") {
            RenderEvent::WeaponLoaded { path, loaded } => return (path, loaded),
            RenderEvent::RigLoaded { class, loaded } => loads.rigs.push((class, loaded)),
            _ => {}
        }
    }
}

#[test]
fn a_weapon_model_is_asked_for_once_however_many_hold_it() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN],
        ..FakeModels::default()
    };
    let (models, asked) = fake.loader();
    let (renderer, events) = ready_armed(models);
    let players = || -> Arc<[PlayerDraw]> {
        Arc::from([
            armed(Team::Red, [50., 32., 100.], Some(13)),
            armed(Team::Blue, [400., 32., 100.], Some(13)),
            armed(Team::Blue, [600., 32., 100.], Some(999)),
            armed(Team::Red, [800., 32., 100.], None),
        ])
    };
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, players(), 1, &mut loads);
    assert!(
        asked.weapons.lock().unwrap().is_empty(),
        "a weapon asked before its body"
    );
    assert_eq!(wait_rig(&events, &mut loads), (TfClass::Scout, true));
    for seq in 2..=4 {
        frame_loads(&renderer, &events, players(), seq, &mut loads);
    }
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), true)
    );
    frame_loads(&renderer, &events, players(), 5, &mut loads);
    drop(renderer);
    wait_closed(&events);
    assert_eq!(*asked.weapons.lock().unwrap(), [SCATTERGUN]);
}

#[test]
fn a_weapon_two_classes_hold_merges_once_onto_each_class() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN],
        ..FakeModels::default()
    };
    let (models, asked) = fake.loader();
    let (renderer, events) = ready_armed(models);
    // Both classes hold the one scattergun path, so a merge cached per path would serve the
    // soldier the scout's merge. Feet move each frame so every frame poses again.
    let players = |seq: u64| -> Arc<[PlayerDraw]> {
        let x = seq as f32;
        let mut scout = posed_as(Team::Red, TfClass::Scout, [50. + x, 32., 100.]);
        let mut soldier = posed_as(Team::Blue, TfClass::Soldier, [400. + x, 32., 100.]);
        for draw in [&mut scout, &mut soldier] {
            draw.anim = draw.anim.map(|a| a.with_weapon(Some(13)));
        }
        Arc::from([scout, soldier])
    };
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, players(1), 1, &mut loads);
    let mut classes = [wait_rig(&events, &mut loads), wait_rig(&events, &mut loads)];
    classes.sort_by_key(|(class, _)| TfClass::ALL.iter().position(|c| c == class));
    assert_eq!(classes, [(TfClass::Scout, true), (TfClass::Soldier, true)]);
    frame_loads(&renderer, &events, players(2), 2, &mut loads);
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), true)
    );
    for seq in 3..=6 {
        frame_loads(&renderer, &events, players(seq), seq, &mut loads);
    }
    drop(renderer);
    wait_closed(&events);
    assert_eq!(*asked.weapons.lock().unwrap(), [SCATTERGUN]);
    assert_eq!(
        asked.merges.load(Ordering::SeqCst),
        2,
        "one merge per class"
    );
}

#[test]
fn a_weapon_that_fails_is_asked_once_and_a_new_folder_asks_again() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        ..FakeModels::default()
    };
    let (models, asked) = fake.loader();
    let (renderer, events) = ready_armed(models);
    let players =
        || -> Arc<[PlayerDraw]> { Arc::from([armed(Team::Red, [50., 32., 100.], Some(13))]) };
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, players(), 1, &mut loads);
    wait_rig(&events, &mut loads);
    frame_loads(&renderer, &events, players(), 2, &mut loads);
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), false)
    );
    for seq in 3..=4 {
        frame_loads(&renderer, &events, players(), seq, &mut loads);
    }
    assert_eq!(asked.weapons.lock().unwrap().len(), 1);
    renderer.load_models(PathBuf::from("other-tf"));
    renderer.load_weapons(PathBuf::from("other-tf"), items());
    frame_loads(&renderer, &events, players(), 5, &mut loads);
    wait_rig(&events, &mut loads);
    frame_loads(&renderer, &events, players(), 6, &mut loads);
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), false)
    );
    drop(renderer);
    wait_closed(&events);
    assert_eq!(asked.weapons.lock().unwrap().len(), 2);
}

#[test]
fn a_table_for_another_folder_arms_nobody() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN],
        ..FakeModels::default()
    };
    let (models, asked) = fake.loader();
    let (renderer, events) = ready_with_models(models);
    // A slow read for a folder the viewport has since left lands after the new load_models.
    renderer.load_weapons(PathBuf::from("old-tf"), items());
    let players =
        || -> Arc<[PlayerDraw]> { Arc::from([armed(Team::Red, [50., 32., 100.], Some(13))]) };
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, players(), 1, &mut loads);
    wait_rig(&events, &mut loads);
    for seq in 2..=4 {
        frame_loads(&renderer, &events, players(), seq, &mut loads);
    }
    drop(renderer);
    wait_closed(&events);
    assert!(
        asked.weapons.lock().unwrap().is_empty(),
        "a stale table armed a player"
    );
}

fn is_grey((r, g, b): (u8, u8, u8)) -> bool {
    r > 40 && r.abs_diff(g) < 12 && g.abs_diff(b) < 12
}

#[test]
fn a_held_weapon_draws_grey_over_its_body_once_loaded() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN],
        ..FakeModels::default()
    };
    let (renderer, events) = ready_armed(fake.loader().0);
    let players: Arc<[PlayerDraw]> = Arc::from([armed(Team::Red, [50., 32., 100.], Some(13))]);
    let mut loads = Loads::default();
    assert!(is_red(frame_loads(
        &renderer,
        &events,
        Arc::clone(&players),
        1,
        &mut loads
    )));
    wait_rig(&events, &mut loads);
    let body = frame_loads(&renderer, &events, Arc::clone(&players), 2, &mut loads);
    assert!(is_red(body), "the body while the weapon loads: {body:?}");
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), true)
    );
    // The same players `Arc`: the load alone must make the worker pose again.
    let held = frame_loads(&renderer, &events, players, 3, &mut loads);
    assert!(is_grey(held), "no grey weapon over the body: {held:?}");
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_failed_weapon_draws_nothing_over_its_body() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        ..FakeModels::default()
    };
    let (renderer, events) = ready_armed(fake.loader().0);
    let players: Arc<[PlayerDraw]> = Arc::from([armed(Team::Red, [50., 32., 100.], Some(13))]);
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, Arc::clone(&players), 1, &mut loads);
    wait_rig(&events, &mut loads);
    frame_loads(&renderer, &events, Arc::clone(&players), 2, &mut loads);
    assert_eq!(
        wait_weapon(&events, &mut loads),
        (SCATTERGUN.to_owned(), false)
    );
    let pixel = frame_loads(&renderer, &events, players, 3, &mut loads);
    assert!(is_red(pixel), "something drew over the body: {pixel:?}");
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn many_armed_players_keep_their_own_palette_blocks() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN],
        ..FakeModels::default()
    };
    let (renderer, events) = ready_armed(fake.loader().0);
    let crowd = |centre: Option<u32>| -> Arc<[PlayerDraw]> {
        let mut many: Vec<PlayerDraw> = (0..39)
            .map(|i| armed(Team::Red, [1000. + 60. * i as f32, 32., 100.], Some(13)))
            .collect();
        many.push(armed(Team::Blue, [50., 32., 100.], centre));
        Arc::from(many)
    };
    let mut loads = Loads::default();
    frame_loads(&renderer, &events, crowd(None), 1, &mut loads);
    wait_rig(&events, &mut loads);
    frame_loads(&renderer, &events, crowd(None), 2, &mut loads);
    wait_weapon(&events, &mut loads);
    // 39 weapon blocks after 40 bodies: the unarmed BLU body under the camera keeps its colour.
    let (r, _, b) = frame_loads(&renderer, &events, crowd(None), 3, &mut loads);
    assert!(b > r, "the BLU body: {:?}", (r, b));
    let held = frame_loads(&renderer, &events, crowd(Some(13)), 4, &mut loads);
    assert!(is_grey(held), "the last weapon block: {held:?}");
    drop(renderer);
    wait_closed(&events);
}

// Fake class rigs 500 units off, first-person arms from `arms`, and every weapon failing.
fn vm_models(arms: Option<([f32; 3], bool)>) -> FakeModels {
    FakeModels {
        rig: Some([500., 0., 0.]),
        arms,
        ..FakeModels::default()
    }
}

// Plan 3's armed renderer over `models`, with what its sources were asked.
fn ready_vm(models: FakeModels) -> (Renderer, async_channel::Receiver<RenderEvent>, Arc<Asked>) {
    let (loader, asked) = models.loader();
    let (renderer, events) = ready_armed(loader);
    (renderer, events, asked)
}

// One 64x48 frame, waiting for exactly that frame and keeping every other event in `seen`;
// its BGRA bytes and stats.
fn vm_frame(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    (players, view_proj): (Arc<[PlayerDraw]>, [[f32; 4]; 4]),
    viewmodel: Option<ViewInput>,
    seq: u64,
    seen: &mut Vec<RenderEvent>,
) -> (Vec<u8>, FrameStats) {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj,
        seq,
        players,
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel,
    });
    loop {
        match next_event(events, "the frame") {
            RenderEvent::Frame {
                image,
                seq: got,
                stats,
            } if got == seq => {
                return (image.as_bytes(0).expect("one frame").to_vec(), stats);
            }
            other => seen.push(other),
        }
    }
}

// No players, the eye 6 units over the synthetic map's floor at (50, 32), looking straight down.
fn floor_view() -> (Arc<[PlayerDraw]>, [[f32; 4]; 4]) {
    (
        Arc::from([]),
        math::view_proj([50., 32., 6.], 0., 89., 64. / 48.),
    )
}

fn next_arms(
    events: &async_channel::Receiver<RenderEvent>,
    seen: &mut Vec<RenderEvent>,
) -> (TfClass, bool) {
    if let Some(i) = seen
        .iter()
        .position(|e| matches!(e, RenderEvent::ArmsLoaded { .. }))
        && let RenderEvent::ArmsLoaded { class, loaded } = seen.remove(i)
    {
        return (class, loaded);
    }
    loop {
        if let RenderEvent::ArmsLoaded { class, loaded } = next_event(events, "the arms") {
            return (class, loaded);
        }
    }
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn arms_load_once_per_folder_and_only_for_a_draw_with_a_viewmodel() {
    let _turn = one_at_a_time();
    let (renderer, events, asked) = ready_vm(vm_models(Some(([30., 0., -41.], true))));
    let mut seen = Vec::new();
    vm_frame(&renderer, &events, floor_view(), None, 1, &mut seen);
    assert_eq!(
        asked.arms.load(Ordering::SeqCst),
        0,
        "a draw without a viewmodel asked for arms"
    );
    let scout = Some(view_input(Team::Red, TfClass::Scout, false));
    vm_frame(&renderer, &events, floor_view(), scout, 2, &mut seen);
    assert_eq!(next_arms(&events, &mut seen), (TfClass::Scout, true));
    for seq in 3..6 {
        vm_frame(&renderer, &events, floor_view(), scout, seq, &mut seen);
    }
    assert_eq!(asked.arms.load(Ordering::SeqCst), 1);
    // Another folder forgets the arms; they are read once more, from that folder's own source.
    renderer.load_models(PathBuf::from("other-tf"));
    vm_frame(&renderer, &events, floor_view(), scout, 6, &mut seen);
    assert_eq!(next_arms(&events, &mut seen), (TfClass::Scout, true));
    drop(renderer);
    wait_closed(&events);
    assert_eq!(asked.arms.load(Ordering::SeqCst), 2);
    assert_eq!(
        asked.opens.load(Ordering::SeqCst),
        2,
        "one source per folder"
    );
}

#[test]
fn arms_that_fail_are_asked_for_once() {
    let _turn = one_at_a_time();
    let (renderer, events, asked) = ready_vm(vm_models(None));
    let mut seen = Vec::new();
    let scout = Some(view_input(Team::Red, TfClass::Scout, false));
    vm_frame(&renderer, &events, floor_view(), scout, 1, &mut seen);
    assert_eq!(next_arms(&events, &mut seen), (TfClass::Scout, false));
    for seq in 2..6 {
        vm_frame(&renderer, &events, floor_view(), scout, seq, &mut seen);
    }
    drop(renderer);
    wait_closed(&events);
    assert_eq!(asked.arms.load(Ordering::SeqCst), 1);
}

#[test]
fn arms_from_a_folder_left_mid_load_are_dropped_and_the_new_folder_asks_again() {
    let _turn = one_at_a_time();
    let (release, gate) = mpsc::channel();
    let models = FakeModels {
        arms_gate: Some(Arc::new(Mutex::new(gate))),
        ..vm_models(Some(([30., 0., -41.], true)))
    };
    let (renderer, events, asked) = ready_vm(models);
    let mut seen = Vec::new();
    let scout = Some(view_input(Team::Red, TfClass::Scout, false));
    vm_frame(&renderer, &events, floor_view(), scout, 1, &mut seen);
    wait_for("the first folder's arms load to start", || {
        asked.arms.load(Ordering::SeqCst) == 1
    });
    renderer.load_models(PathBuf::from("other-tf"));
    vm_frame(&renderer, &events, floor_view(), scout, 2, &mut seen);
    // The old folder's load fails only now, after the folder changed; the new folder's succeeds.
    release.send(false).unwrap();
    release.send(true).unwrap();
    assert_eq!(
        next_arms(&events, &mut seen),
        (TfClass::Scout, true),
        "the old folder's failure was kept"
    );
    drop(renderer);
    wait_closed(&events);
    assert_eq!(
        asked.arms.load(Ordering::SeqCst),
        2,
        "the new folder did not ask again"
    );
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, RenderEvent::ArmsLoaded { loaded: false, .. })),
        "a stale result reached the viewport"
    );
}

fn centre(bgra: &[u8]) -> (u8, u8, u8) {
    let at = (24 * 64 + 32) * 4;
    (bgra[at + 2], bgra[at + 1], bgra[at])
}

// The floor is neutral grey; the clear colour is bluish (b - r about 14).
fn is_floor((r, g, b): (u8, u8, u8)) -> bool {
    r.abs_diff(g) <= 4 && r.abs_diff(b) <= 4
}

// One renderer, arms that load; frames with `viewmodel` until the arms arrive, then one more.
fn after_arms_load(shown: bool, viewmodel: ViewInput) -> ((u8, u8, u8), (u8, u8, u8)) {
    let (renderer, events, _) = ready_vm(vm_models(Some(([30., 0., -41.], shown))));
    let mut seen = Vec::new();
    let before = centre(&vm_frame(&renderer, &events, floor_view(), None, 1, &mut seen).0);
    vm_frame(
        &renderer,
        &events,
        floor_view(),
        Some(viewmodel),
        2,
        &mut seen,
    );
    assert!(next_arms(&events, &mut seen).1, "the arms failed to load");
    let after = centre(
        &vm_frame(
            &renderer,
            &events,
            floor_view(),
            Some(viewmodel),
            3,
            &mut seen,
        )
        .0,
    );
    drop(renderer);
    wait_closed(&events);
    (before, after)
}

#[test]
fn the_viewmodel_shows_in_front_of_a_floor_nearer_than_it() {
    let _turn = one_at_a_time();
    // The fake arms' face is 6 units ahead in eye space, behind nothing but the floor's depth.
    let (floor, arms) = after_arms_load(true, view_input(Team::Red, TfClass::Scout, false));
    assert!(is_floor(floor), "the floor 6 units below: {floor:?}");
    assert!(is_red(arms), "the world's depth hid the arms: {arms:?}");
}

#[test]
fn a_hidden_view_or_arms_without_an_idle_clip_draw_no_viewmodel() {
    let _turn = one_at_a_time();
    let (_, hidden) = after_arms_load(true, view_input(Team::Red, TfClass::Scout, true));
    assert!(is_floor(hidden), "a hidden viewmodel drew: {hidden:?}");
    let (_, no_idle) = after_arms_load(false, view_input(Team::Red, TfClass::Scout, false));
    assert!(is_floor(no_idle), "the bind pose drew: {no_idle:?}");
}

#[test]
fn a_weapon_that_fails_to_load_leaves_the_arms_drawn_and_is_asked_for_once() {
    let _turn = one_at_a_time();
    let (renderer, events, asked) = ready_vm(vm_models(Some(([30., 0., -41.], true))));
    let mut seen = Vec::new();
    let scattergun = Some(view_input_with(Team::Red, TfClass::Scout, 13));
    vm_frame(&renderer, &events, floor_view(), scattergun, 1, &mut seen);
    assert_eq!(next_arms(&events, &mut seen), (TfClass::Scout, true));
    // Draw until the weapon's one load has been tried.
    let (deadline, mut seq) = (Instant::now() + Duration::from_secs(10), 2);
    while asked.weapons.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the weapon was never asked for");
        vm_frame(&renderer, &events, floor_view(), scattergun, seq, &mut seen);
        seq += 1;
    }
    for _ in 0..3 {
        let pixel =
            centre(&vm_frame(&renderer, &events, floor_view(), scattergun, seq, &mut seen).0);
        assert!(is_red(pixel), "the arms went with the weapon: {pixel:?}");
        seq += 1;
    }
    drop(renderer);
    wait_closed(&events);
    assert_eq!(
        asked.weapons.lock().unwrap().len(),
        1,
        "a failed weapon was asked for again"
    );
}

fn real_tf() -> PathBuf {
    let game = std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
    Tf2Install::from_path(Path::new(&game))
        .expect("a TF2 install")
        .tf_dir()
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME; run with --release"]
fn every_class_arms_load_and_fit_beside_the_weapon_cache() {
    let tf = real_tf();
    let mut source = core_models()(&tf).expect("a model source");
    let mut total = 0usize;
    for class in TfClass::ALL {
        let rig = source
            .arms(class)
            .unwrap_or_else(|e| panic!("{class:?} arms: {e}"));
        let bytes = rig.heap_bytes() + rig.mesh().gpu_bytes();
        println!("{class:?} arms: {bytes} bytes");
        total += bytes;
    }
    println!("all 9 arms: {total} bytes");
    // Arms and weapons share core's 48 MiB mesh gate; the weapon cache holds 32 of it.
    let room = (48 << 20) - WEAPON_CACHE_BYTES;
    assert!(total <= room, "{total} bytes over {room}");
}

// Counts (team red, neutral grey) pixels; the clear colour is bluish and counts as neither.
fn red_and_grey(bgra: &[u8]) -> (usize, usize) {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .fold((0, 0), |(red, grey), p| {
            let (r, g, b) = (p[2], p[1], p[0]);
            let is_grey = r.abs_diff(g) <= 6 && r.abs_diff(b) <= 6 && r > 40;
            (
                red + usize::from(is_red((r, g, b))),
                grey + usize::from(is_grey),
            )
        })
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME; run with --release"]
fn a_real_scout_holds_his_scattergun_in_first_person() {
    let _turn = one_at_a_time();
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(matches!(
        next_event(&events, "the device"),
        RenderEvent::Ready
    ));
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    let tf = real_tf();
    let (_, table) = ItemTables::read(&tf).expect("items_game").into_parts();
    renderer.load_models(tf.clone());
    renderer.load_weapons(tf, Arc::new(table));
    // Looking up from far above the map, so only the viewmodel covers the clear colour.
    let sky = (
        Arc::from([]) as Arc<[PlayerDraw]>,
        math::view_proj([0., 0., 10000.], 0., -89., 64. / 48.),
    );
    let scattergun = Some(view_input_with(Team::Red, TfClass::Scout, 13));
    let mut seen = Vec::new();
    let (deadline, mut seq) = (Instant::now() + Duration::from_secs(10), 1);
    let (red, grey) = loop {
        let counts =
            red_and_grey(&vm_frame(&renderer, &events, sky.clone(), scattergun, seq, &mut seen).0);
        if counts.0 > 0 && counts.1 > 0 {
            break counts;
        }
        assert!(
            Instant::now() < deadline,
            "after 10 s (red, grey) = {counts:?}"
        );
        seq += 1;
    };
    println!("Scout arms {red} px, scattergun {grey} px");
    assert!(
        seen.iter()
            .any(|e| matches!(e, RenderEvent::ArmsLoaded { loaded: true, .. }))
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
#[ignore = "needs a TF2 install and the koth demo; run with --release"]
fn the_worker_poses_the_koth_players_and_a_viewmodel_at_p95_within_1_2_ms() {
    let _turn = one_at_a_time();
    let tf = real_tf();
    let dem = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO names the koth demo");
    let tracks = read_demo_tracks(Path::new(&dem), &AtomicBool::new(false)).expect("tracks");
    let (slots, table) = ItemTables::read(&tf).expect("items_game").into_parts();
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(matches!(
        next_event(&events, "the device"),
        RenderEvent::Ready
    ));
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(tf.clone());
    renderer.load_weapons(tf, Arc::new(table));
    let (first, last) = (
        f64::from(tracks.first_tick()),
        f64::from(tracks.last_tick()),
    );
    // Each frame follows the first player alive and shown at its tick, as first person would.
    let frames: Vec<(Arc<[PlayerDraw]>, Option<ViewInput>)> = (0..600)
        .map(|i| {
            let tick = first + (last - first) * f64::from(i) / 600.;
            let eye = tracks.players().iter().find_map(|p| {
                tracks
                    .view_input(p.id(), tick, &slots)
                    .filter(|v| !v.hidden())
                    .map(|v| (p.id(), v))
            });
            let players = math::player_draws(&tracks, tick, eye.map(|e| e.0), &slots);
            (players, eye.map(|e| e.1))
        })
        .collect();
    let mut seen = Vec::new();
    let mut seq = 0;
    // The first pass asks for every rig, arms and weapon shown; then wait 5 s for their loads.
    for (players, vm) in &frames {
        seq += 1;
        vm_frame(
            &renderer,
            &events,
            (Arc::clone(players), above(64. / 48.)),
            *vm,
            seq,
            &mut seen,
        );
    }
    std::thread::sleep(Duration::from_secs(5));
    let mut poses: Vec<Duration> = frames
        .iter()
        .map(|(players, vm)| {
            seq += 1;
            vm_frame(
                &renderer,
                &events,
                (Arc::clone(players), above(64. / 48.)),
                *vm,
                seq,
                &mut seen,
            )
            .1
            .pose
        })
        .collect();
    poses.sort_unstable();
    let rank = |p: usize| poses[(poses.len() * p).div_ceil(100) - 1];
    println!(
        "worker pose with viewmodel: p50 {:?} p95 {:?} max {:?}",
        rank(50),
        rank(95),
        rank(100)
    );
    let failed = |e: &RenderEvent| {
        matches!(
            e,
            RenderEvent::RigLoaded { loaded: false, .. }
                | RenderEvent::ArmsLoaded { loaded: false, .. }
        )
    };
    assert!(
        !seen.iter().any(failed),
        "a rig or arms failed, so the timing is light"
    );
    assert!(
        seen.iter()
            .any(|e| matches!(e, RenderEvent::ArmsLoaded { loaded: true, .. }))
    );
    assert!(
        rank(95) <= Duration::from_micros(1200),
        "p95 {:?}",
        rank(95)
    );
    drop(renderer);
    wait_closed(&events);
}

fn up_plate() -> FakeRig {
    FakeRig::plate([0., 0., 0.], true)
}

// A renderer whose every class is `rig`, skins from `skins`. `wait_textures` returns at the
// first `TexturesLoaded`; no map textures are asked for here, so that event is the skins'.
fn ready_with_skins(
    rig: fn() -> FakeRig,
    skins: SkinLoader,
) -> (Renderer, async_channel::Receiver<RenderEvent>, bool) {
    let renderer = Renderer::spawn_with_skins(rig_loader(rig), skins);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(PathBuf::from("fake-tf"));
    let loaded = wait_textures(&events);
    (renderer, events, loaded)
}

// The skin bytes an empty frame reports.
fn skin_bytes(renderer: &Renderer, events: &async_channel::Receiver<RenderEvent>, seq: u64) -> u64 {
    frame_of(renderer, events, Arc::from([]), seq, &mut Vec::new())
        .1
        .skin_bytes
}

fn green_skins(_: TextureLimits) -> Result<ModelSkins, String> {
    Ok(every_skin(
        vec![solid_texture([0, 255, 0, 255])],
        look(Some(0), Surface::Opaque, false),
    ))
}

#[test]
fn player_skins_load_once_at_1024_within_forty_mib() {
    let _turn = one_at_a_time();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let skins = skin_loader(move |limits| {
        record
            .lock()
            .unwrap()
            .push((limits.max_side(), limits.budget_bytes()));
        green_skins(limits)
    });
    let (renderer, events, loaded) = ready_with_skins(up_plate, skins);
    assert!(loaded);
    assert_eq!(skin_bytes(&renderer, &events, 1), 84);
    drop(renderer);
    wait_closed(&events);
    assert_eq!(*seen.lock().unwrap(), [(1024, 40 << 20)]);
}

#[test]
fn failing_or_panicking_skins_upload_nothing() {
    let _turn = one_at_a_time();
    for skins in [
        skin_loader(|_| Err("no skins".into())),
        skin_loader(|_| panic!("a broken skin")),
    ] {
        let (renderer, events, loaded) = ready_with_skins(up_plate, skins);
        assert!(!loaded);
        assert_eq!(skin_bytes(&renderer, &events, 1), 0);
        drop(renderer);
        wait_closed(&events);
    }
}

#[test]
fn a_skin_result_for_an_older_folder_is_dropped_and_its_load_cancelled() {
    let _turn = one_at_a_time();
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&saw_cancel);
    // The old folder's load waits for its cancel and then answers 84 bytes; the new one answers
    // none. Keyed on the folder, since the two skin threads may reach the loader in either order.
    let skins: SkinLoader = Arc::new(
        move |dir: &Path, limits: TextureLimits, cancel: &AtomicBool| {
            if dir == Path::new("old-tf") {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
                return green_skins(limits);
            }
            Ok(every_skin(vec![], look(None, Surface::Opaque, false)))
        },
    );
    let renderer = Renderer::spawn_with_skins(rig_loader(up_plate), skins);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(PathBuf::from("old-tf"));
    renderer.load_models(PathBuf::from("new-tf"));
    // The stale load sends no event, so the first `TexturesLoaded` is the new folder's.
    assert!(wait_textures(&events));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !saw_cancel.load(Ordering::Relaxed) {
        assert!(
            Instant::now() < deadline,
            "the old skin load was never cancelled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        skin_bytes(&renderer, &events, 1),
        0,
        "a stale skin was uploaded"
    );
    drop(renderer);
    wait_closed(&events);
}

// Whether the skins loaded, and the centre pixel under a RED, then a BLU, modelled Scout.
fn scout_centres(rig: fn() -> FakeRig, skins: SkinLoader) -> (bool, (u8, u8, u8), (u8, u8, u8)) {
    let (renderer, events, loaded) = ready_with_skins(rig, skins);
    let scout = |team| -> Arc<[PlayerDraw]> { Arc::from([posed(team, [50., 32., 100.])]) };
    let mut rigs = Vec::new();
    frame_of(&renderer, &events, scout(Team::Red), 1, &mut rigs);
    assert_eq!(
        next_rig(&events, &mut rigs),
        (TfClass::Scout, true),
        "the Scout rig loads"
    );
    let red = frame_of(&renderer, &events, scout(Team::Red), 2, &mut rigs).0;
    let blu = frame_of(&renderer, &events, scout(Team::Blue), 3, &mut rigs).0;
    drop(renderer);
    wait_closed(&events);
    (loaded, red, blu)
}

fn green(alpha: u8, surface: Surface, two_sided: bool) -> SkinLoader {
    skin_loader(move |_| {
        Ok(every_skin(
            vec![solid_texture([0, 255, 0, alpha])],
            look(Some(0), surface, two_sided),
        ))
    })
}

fn is_green((r, g, b): (u8, u8, u8)) -> bool {
    g > r.saturating_add(40) && g > b.saturating_add(40)
}

fn is_blue((r, _, b): (u8, u8, u8)) -> bool {
    b > r
}

#[test]
fn a_textured_model_shows_its_texture_in_both_teams() {
    let _turn = one_at_a_time();
    let (loaded, red, blu) = scout_centres(up_plate, green(255, Surface::Opaque, false));
    assert!(loaded);
    assert!(is_green(red) && is_green(blu), "red {red:?} blu {blu:?}");
}

#[test]
fn a_material_without_a_texture_keeps_its_team_colour() {
    let _turn = one_at_a_time();
    let untextured = skin_loader(|_| Ok(every_skin(vec![], look(None, Surface::Opaque, false))));
    let out_of_range =
        skin_loader(|_| Ok(every_skin(vec![], look(Some(7), Surface::Opaque, false))));
    let no_slots = skin_loader(|_| {
        Ok(ModelSkins {
            textures: vec![],
            looks: vec![vec![]; 18],
        })
    });
    for skins in [untextured, out_of_range, no_slots] {
        let (loaded, red, blu) = scout_centres(up_plate, skins);
        assert!(loaded);
        assert!(is_red(red) && is_blue(blu), "red {red:?} blu {blu:?}");
    }
}

#[test]
fn failing_skins_leave_the_team_colours() {
    let _turn = one_at_a_time();
    let (loaded, red, blu) = scout_centres(up_plate, skin_loader(|_| Err("no skins".into())));
    assert!(!loaded);
    assert!(is_red(red) && is_blue(blu), "red {red:?} blu {blu:?}");
}

fn down_plate() -> FakeRig {
    FakeRig::plate([0., 0., 0.], false)
}

// The lit grey floor under a model, not the clear colour.
fn is_lit_floor((r, g, b): (u8, u8, u8)) -> bool {
    r > 40 && r.abs_diff(g) < 12 && g.abs_diff(b) < 12
}

#[test]
fn an_alpha_tested_cut_out_shows_the_floor_and_an_opaque_one_ignores_alpha() {
    let _turn = one_at_a_time();
    let (_, cut, _) = scout_centres(up_plate, green(0, Surface::AlphaTest, false));
    assert!(is_lit_floor(cut), "the cut-out drew: {cut:?}");
    let (_, opaque, _) = scout_centres(up_plate, green(0, Surface::Opaque, false));
    assert!(
        is_green(opaque),
        "an opaque texture's alpha was used: {opaque:?}"
    );
}

#[test]
fn a_translucent_material_blends_over_the_floor() {
    let _turn = one_at_a_time();
    let (_, (r, g, b), _) = scout_centres(up_plate, green(128, Surface::Translucent, false));
    assert!(
        g > r.saturating_add(20) && r > 20 && b > 20,
        "not blended: {:?}",
        (r, g, b)
    );
}

#[test]
fn back_faces_draw_only_for_nocull_materials() {
    let _turn = one_at_a_time();
    let (_, culled, _) = scout_centres(down_plate, green(255, Surface::Opaque, false));
    assert!(is_lit_floor(culled), "a back face drew: {culled:?}");
    let (_, two_sided, _) = scout_centres(down_plate, green(255, Surface::Opaque, true));
    assert!(
        is_green(two_sided),
        "a $nocull back face was culled: {two_sided:?}"
    );
}

#[test]
fn a_flat_model_still_draws_both_sides() {
    let _turn = one_at_a_time();
    let (_, red, _) = scout_centres(down_plate, skin_loader(|_| Err("none".into())));
    assert!(is_red(red), "{red:?}");
}

const DOUBLE_BARREL: &str = "models/weapons/c_models/c_double_barrel.mdl";

fn textured_fake() -> FakeModels {
    FakeModels {
        rig: Some([0.; 3]),
        weapons: vec![SCATTERGUN, DOUBLE_BARREL],
        textures: Some([0, 255, 0, 255]),
        ..FakeModels::default()
    }
}

// Plan 3's armed renderer over `models` with cache caps `caps`.
fn ready_capped(
    models: FakeModels,
    caps: ModelCaps,
) -> (Renderer, async_channel::Receiver<RenderEvent>, Arc<Asked>) {
    let (loader, asked) = models.loader();
    let renderer = Renderer::spawn_with_caps(loader, caps);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(PathBuf::from("fake-tf"));
    renderer.load_weapons(PathBuf::from("fake-tf"), items());
    (renderer, events, asked)
}

// One top-down frame of `players`; its centre pixel and stats.
fn stats_frame(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    players: Arc<[PlayerDraw]>,
    seq: &mut u64,
) -> ((u8, u8, u8), FrameStats) {
    *seq += 1;
    let view_proj = above(64. / 48.);
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj,
        seq: *seq,
        players,
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    loop {
        if let RenderEvent::Frame {
            image,
            seq: got,
            stats,
        } = next_event(events, "the frame")
            && got == *seq
        {
            let bytes = image.as_bytes(0).expect("one frame");
            let at = (24 * 64 + 32) * 4;
            return ((bytes[at + 2], bytes[at + 1], bytes[at]), stats);
        }
    }
}

// Draws `players` until `done` holds, at most 10 s; the last centre pixel and stats.
fn draw_until(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    players: impl Fn() -> Arc<[PlayerDraw]>,
    seq: &mut u64,
    done: impl Fn(&FrameStats) -> bool,
) -> ((u8, u8, u8), FrameStats) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, stats) = stats_frame(renderer, events, players(), seq);
        if done(&stats) {
            return stats_frame(renderer, events, players(), seq);
        }
        assert!(Instant::now() < deadline, "timed out at {stats:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn holding(defindex: u32) -> Arc<[PlayerDraw]> {
    Arc::from([armed(Team::Red, [50., 32., 100.], Some(defindex))])
}

fn asked_paths(asked: &Asked) -> Vec<String> {
    (asked.textures.lock().unwrap())
        .iter()
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn a_held_weapon_asks_for_its_textures_once_and_draws_them() {
    let _turn = one_at_a_time();
    let (renderer, events, asked) = ready_capped(textured_fake(), ModelCaps::default());
    let both = || -> Arc<[PlayerDraw]> {
        Arc::from([
            armed(Team::Red, [50., 32., 100.], Some(13)),
            armed(Team::Blue, [400., 32., 100.], Some(13)),
        ])
    };
    let mut seq = 0;
    let (pixel, stats) = draw_until(&renderer, &events, both, &mut seq, |s| {
        s.model_texture_bytes > 0
    });
    for _ in 0..5 {
        stats_frame(&renderer, &events, both(), &mut seq);
    }
    assert!(is_green(pixel), "the weapon's texture: {pixel:?}");
    assert_eq!(stats.model_texture_bytes, 84);
    let textures = asked.textures.lock().unwrap().clone();
    assert_eq!(textures.len(), 1, "{textures:?}");
    assert_eq!(textures[0].0, SCATTERGUN);
    assert!(
        matches!(textures[0].1, 256 | 512),
        "a third-person side: {}",
        textures[0].1
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_texture_result_for_an_older_folder_is_dropped() {
    let _turn = one_at_a_time();
    let (release, gate) = mpsc::channel::<()>();
    let fake = FakeModels {
        texture_gate: Some(Arc::new(Mutex::new(gate))),
        ..textured_fake()
    };
    let (renderer, events, asked) = ready_capped(fake, ModelCaps::default());
    let mut seq = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while asked_paths(&asked).is_empty() {
        assert!(
            Instant::now() < deadline,
            "the weapon never asked for textures"
        );
        stats_frame(&renderer, &events, holding(13), &mut seq);
    }
    // The old folder's load is waiting at the gate; a new folder caches the same weapon and
    // asks for its own set, which queues behind the gate. Only the generation check can then
    // keep the old set out, since the path is cached again when it lands.
    renderer.load_models(PathBuf::from("other-tf"));
    renderer.load_weapons(PathBuf::from("other-tf"), items());
    let deadline = Instant::now() + Duration::from_secs(10);
    while asked_paths(&asked).len() < 2 {
        assert!(
            Instant::now() < deadline,
            "the new folder never asked for textures"
        );
        stats_frame(&renderer, &events, holding(13), &mut seq);
    }
    release.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let (_, stats) = stats_frame(&renderer, &events, holding(13), &mut seq);
    assert_eq!(stats.model_texture_bytes, 0, "a stale set landed");
    assert!(
        stats.model_cache_bytes > 0,
        "the new folder's weapon is cached"
    );
    drop(release);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_set_refused_for_room_is_not_asked_again() {
    let _turn = one_at_a_time();
    let caps = ModelCaps {
        cache: u64::MAX,
        textures: 100,
    };
    let (renderer, events, asked) = ready_capped(textured_fake(), caps);
    let both = || -> Arc<[PlayerDraw]> {
        Arc::from([
            armed(Team::Red, [50., 32., 100.], Some(13)),
            armed(Team::Blue, [400., 32., 100.], Some(45)),
        ])
    };
    let mut seq = 0;
    draw_until(&renderer, &events, both, &mut seq, |s| {
        s.model_texture_bytes > 0
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while asked_paths(&asked).len() < 2 {
        assert!(Instant::now() < deadline, "the second weapon never asked");
        stats_frame(&renderer, &events, both(), &mut seq);
    }
    let mut last = FrameStats::default();
    for _ in 0..20 {
        last = stats_frame(&renderer, &events, both(), &mut seq).1;
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        asked_paths(&asked).len(),
        2,
        "a refused set was asked again"
    );
    assert_eq!(last.model_texture_bytes, 84, "both sets in a 100-byte pool");
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_set_whose_load_failed_is_not_asked_again() {
    let _turn = one_at_a_time();
    let fake = FakeModels {
        texture_fails: true,
        ..textured_fake()
    };
    let (renderer, events, asked) = ready_capped(fake, ModelCaps::default());
    let mut seq = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while asked_paths(&asked).is_empty() {
        assert!(Instant::now() < deadline, "the weapon never asked");
        stats_frame(&renderer, &events, holding(13), &mut seq);
    }
    let mut last = FrameStats::default();
    for _ in 0..20 {
        last = stats_frame(&renderer, &events, holding(13), &mut seq).1;
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(asked_paths(&asked).len(), 1, "a failed set was asked again");
    assert_eq!(last.model_texture_bytes, 0);
    assert!(last.model_cache_bytes > 0, "the weapon stays cached");
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn eviction_drops_a_weapons_textures_and_drawing_it_again_reloads_both() {
    let _turn = one_at_a_time();
    let caps = ModelCaps {
        cache: u64::MAX,
        textures: 100,
    };
    let (renderer, events, asked) = ready_capped(textured_fake(), caps);
    let mut seq = 0;
    let (first, _) = draw_until(
        &renderer,
        &events,
        || holding(13),
        &mut seq,
        |s| s.model_texture_bytes > 0,
    );
    assert!(is_green(first), "{first:?}");
    // Only the Force-A-Nature is drawn now; its set needs the Scattergun's room.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !asked_paths(&asked).contains(&DOUBLE_BARREL.to_owned()) {
        assert!(Instant::now() < deadline, "the second weapon never asked");
        stats_frame(&renderer, &events, holding(45), &mut seq);
    }
    let (second, stats) = draw_until(
        &renderer,
        &events,
        || holding(45),
        &mut seq,
        |s| s.model_texture_bytes > 0,
    );
    assert!(
        is_green(second) && stats.model_texture_bytes == 84,
        "{second:?} {stats:?}"
    );
    // The Scattergun left with its textures, so it is read and textured again.
    draw_until(
        &renderer,
        &events,
        || holding(13),
        &mut seq,
        |s| s.model_texture_bytes > 0,
    );
    let scatterguns = (asked.weapons.lock().unwrap())
        .iter()
        .filter(|p| *p == SCATTERGUN)
        .count();
    assert_eq!(scatterguns, 2, "the evicted model was not reloaded");
    assert_eq!(
        asked_paths(&asked)
            .iter()
            .filter(|p| *p == SCATTERGUN)
            .count(),
        2
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn first_person_arms_ask_for_their_textures_once_at_the_first_person_side() {
    let _turn = one_at_a_time();
    let models = FakeModels {
        rig: Some([500., 0., 0.]),
        arms: Some(([30., 0., -41.], true)),
        textures: Some([0, 255, 0, 255]),
        ..FakeModels::default()
    };
    let (renderer, events, asked) = ready_vm(models);
    let scout = Some(view_input(Team::Red, TfClass::Scout, false));
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seq = 0;
    loop {
        seq += 1;
        let (_, stats) = vm_frame(&renderer, &events, floor_view(), scout, seq, &mut seen);
        if stats.model_texture_bytes > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the arms never textured");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut pixel = (0, 0, 0);
    for _ in 0..5 {
        seq += 1;
        pixel = centre(&vm_frame(&renderer, &events, floor_view(), scout, seq, &mut seen).0);
    }
    assert!(
        is_green(pixel),
        "the arms drew without their texture: {pixel:?}"
    );
    let textures = asked.textures.lock().unwrap().clone();
    assert_eq!(textures.len(), 1, "{textures:?}");
    assert!(
        textures[0].0.starts_with("arms/"),
        "arms are keyed apart from weapon paths: {}",
        textures[0].0
    );
    assert!(
        matches!(textures[0].1, 512 | 1024),
        "a first-person side: {}",
        textures[0].1
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_first_person_weapon_asks_for_its_textures_at_the_first_person_side() {
    let _turn = one_at_a_time();
    let models = FakeModels {
        rig: Some([500., 0., 0.]),
        arms: Some(([30., 0., -41.], true)),
        weapons: vec![SCATTERGUN],
        textures: Some([0, 255, 0, 255]),
        ..FakeModels::default()
    };
    let (renderer, events, asked) = ready_vm(models);
    let scattergun = Some(view_input_with(Team::Red, TfClass::Scout, 13));
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seq = 0;
    // The arms' set and the weapon's, 84 bytes each.
    loop {
        seq += 1;
        let (_, stats) = vm_frame(&renderer, &events, floor_view(), scattergun, seq, &mut seen);
        if stats.model_texture_bytes == 168 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the viewmodel never textured: {stats:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(renderer);
    wait_closed(&events);
    let textures = asked.textures.lock().unwrap().clone();
    let weapon: Vec<_> = textures.iter().filter(|(p, _)| p == SCATTERGUN).collect();
    assert_eq!(weapon.len(), 1, "{textures:?}");
    assert!(
        matches!(weapon[0].1, 512 | 1024),
        "a first-person side: {}",
        weapon[0].1
    );
}

#[test]
fn a_first_person_weapon_stays_cached_while_it_shows() {
    let _turn = one_at_a_time();
    // A one-byte cache keeps only what was drawn last frame, so an untouched first-person
    // weapon would leave when the third-person one loads, and be asked for again.
    let caps = ModelCaps {
        cache: 1,
        textures: 1,
    };
    let models = FakeModels {
        rig: Some([500., 0., 0.]),
        arms: Some(([30., 0., -41.], true)),
        weapons: vec![SCATTERGUN, DOUBLE_BARREL],
        ..FakeModels::default()
    };
    let (renderer, events, asked) = ready_capped(models, caps);
    let scattergun = Some(view_input_with(Team::Red, TfClass::Scout, 13));
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seq = 0;
    // The first-person weapon loads first, alone; then a player holding another one appears.
    let loaded = |seen: &[RenderEvent], want: &str| {
        seen.iter()
            .any(|e| matches!(e, RenderEvent::WeaponLoaded { path, loaded: true } if path == want))
    };
    while !loaded(&seen, SCATTERGUN) {
        assert!(
            Instant::now() < deadline,
            "the first-person weapon never loaded"
        );
        seq += 1;
        vm_frame(&renderer, &events, floor_view(), scattergun, seq, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    while !loaded(&seen, DOUBLE_BARREL) {
        assert!(
            Instant::now() < deadline,
            "the third-person weapon never loaded"
        );
        seq += 1;
        let view = (holding(45), floor_view().1);
        vm_frame(&renderer, &events, view, scattergun, seq, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..20 {
        seq += 1;
        let view = (holding(45), floor_view().1);
        vm_frame(&renderer, &events, view, scattergun, seq, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(renderer);
    wait_closed(&events);
    let weapons = asked.weapons.lock().unwrap().clone();
    let scatterguns = weapons.iter().filter(|p| *p == SCATTERGUN).count();
    assert_eq!(scatterguns, 1, "the shown weapon was evicted: {weapons:?}");
}

// One top-down frame of `players` with `viewmodel`, waiting for exactly that frame's stats.
fn frame_stats(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    players: Arc<[PlayerDraw]>,
    viewmodel: Option<ViewInput>,
    seq: u64,
) -> FrameStats {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq,
        players,
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel,
    });
    loop {
        if let RenderEvent::Frame {
            seq: got, stats, ..
        } = next_event(events, "the frame")
            && got == seq
        {
            return stats;
        }
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and TF2TOOLS_DEMO (the koth demo); run with --release"]
fn the_koth_demo_keeps_model_textures_within_their_gates() {
    let _turn = one_at_a_time();
    let tf = real_tf();
    let dem = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO names the koth demo");
    let tracks = read_demo_tracks(Path::new(&dem), &AtomicBool::new(false)).expect("tracks");
    let (slots, table) = ItemTables::read(&tf).expect("items_game").into_parts();
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(matches!(
        next_event(&events, "the device"),
        RenderEvent::Ready
    ));
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    renderer.load_models(tf.clone());
    renderer.load_weapons(tf, Arc::new(table));
    let ids: Vec<_> = tracks.players().iter().map(|p| p.id()).collect();
    let (first, last) = (
        f64::from(tracks.first_tick()),
        f64::from(tracks.last_tick()),
    );
    let (mut peak, mut seq) = (FrameStats::default(), 0);
    // The first pass asks for every model and texture; the second, with them landed, is measured.
    for pass in 0..2 {
        for i in 0..600usize {
            let tick = first + (last - first) * i as f64 / 600.;
            let players = math::player_draws(&tracks, tick, None, &slots);
            let viewmodel = tracks.view_input(ids[i % ids.len()], tick, &slots);
            seq += 1;
            let stats = frame_stats(&renderer, &events, players, viewmodel, seq);
            if pass == 1 {
                peak.skin_bytes = peak.skin_bytes.max(stats.skin_bytes);
                peak.model_cache_bytes = peak.model_cache_bytes.max(stats.model_cache_bytes);
                peak.model_texture_bytes = peak.model_texture_bytes.max(stats.model_texture_bytes);
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    println!(
        "skins {} B, weapon cache {} B, arms and weapon textures {} B",
        peak.skin_bytes, peak.model_cache_bytes, peak.model_texture_bytes
    );
    // Arms meshes are not in the ledger; their own gate holds them within 48 MiB less the
    // weapon cache, so this cap plus that gate is the mesh gate plus 24 MiB.
    let cache_cap = WEAPON_CACHE_BYTES as u64 + MODEL_TEXTURE_POOL;
    assert!(
        peak.skin_bytes > 0 && peak.skin_bytes <= 40 << 20,
        "skins {}",
        peak.skin_bytes
    );
    assert!(
        peak.model_texture_bytes > 0,
        "no arms or weapon textures landed"
    );
    assert!(
        peak.model_texture_bytes <= MODEL_TEXTURE_POOL,
        "textures {}",
        peak.model_texture_bytes
    );
    assert!(
        peak.model_cache_bytes <= cache_cap,
        "cache {}",
        peak.model_cache_bytes
    );
    assert!(
        peak.skin_bytes + peak.model_texture_bytes <= 64 << 20,
        "model textures over 64 MiB"
    );
    drop(renderer);
    wait_closed(&events);
}

fn no_map_textures() -> TextureLoader {
    texture_loader(|_, _, _| Err("no map textures".into()))
}

// A renderer showing `opts`'s map, its textures from `textures` and props from `props`, asked for.
fn with_props(
    textures: TextureLoader,
    props: PropLoader,
    opts: BspOptions,
) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with_props(textures, props);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&opts)).unwrap()));
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    (renderer, events)
}

#[derive(Debug, Clone, PartialEq)]
enum Stage {
    Props(bool),
    PropTextures(bool),
}

// The prop events in arrival order, up to the prop textures' answer (or a props failure).
// `TexturesLoaded` is skipped: map textures, weapon textures and player skins all send it.
fn prop_stages(events: &async_channel::Receiver<RenderEvent>) -> Vec<Stage> {
    let mut seen = Vec::new();
    loop {
        match next_event(events, "the prop stages") {
            RenderEvent::PropsLoaded { loaded } => {
                seen.push(Stage::Props(loaded));
                if !loaded {
                    return seen;
                }
            }
            RenderEvent::PropTexturesLoaded { loaded } => {
                seen.push(Stage::PropTextures(loaded));
                return seen;
            }
            _ => {}
        }
    }
}

fn empty_frame_stats(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    seq: u64,
) -> FrameStats {
    frame_of(renderer, events, Arc::from([]), seq, &mut Vec::new()).1
}

#[test]
fn props_load_after_the_map_textures_then_their_textures_at_their_limits() {
    let _turn = one_at_a_time();
    // Both loaders note when they run, so the order is read from them, not from events.
    let order = Arc::new(Mutex::new(Vec::new()));
    let (by_textures, by_props) = (Arc::clone(&order), Arc::clone(&order));
    let textures = texture_loader(move |_, _, _| {
        by_textures.lock().unwrap().push("textures");
        Err("no map textures".into())
    });
    let (props, asks) = prop_loader(
        move |_| {
            by_props.lock().unwrap().push("props");
            Ok(one_plate([50., 32., 50.], [1.; 3]))
        },
        no_skins,
    );
    let (renderer, events) = with_props(textures, props, world_only());
    assert_eq!(
        prop_stages(&events),
        [Stage::Props(true), Stage::PropTextures(false)]
    );
    assert_eq!(*order.lock().unwrap(), ["textures", "props"]);
    // One plate: 4 vertices of 32 B, 6 u16 indices (12 B), one 64 B instance, no lights.
    assert_eq!(
        empty_frame_stats(&renderer, &events, 1).prop_bytes,
        4 * 32 + 12 + 64
    );
    drop(renderer);
    wait_closed(&events);
    let asks = asks.lock().unwrap();
    assert_eq!(asks.props, 1);
    let (batch, side, budget, compressed) = asks.textures[0].clone();
    assert_eq!(batch, [(0, 0)]);
    assert_eq!(budget, 48 << 20);
    assert_eq!(side, if compressed { 1024 } else { 512 });
}

#[test]
fn failing_or_panicking_props_send_one_failure_and_upload_nothing() {
    let _turn = one_at_a_time();
    let failing = prop_loader(|_| Err("no props".into()), no_skins).0;
    let panicking = prop_loader(
        |_: &AtomicBool| -> Result<PropScene, String> { panic!("a broken prop") },
        no_skins,
    )
    .0;
    for props in [failing, panicking] {
        let (renderer, events) = with_props(no_map_textures(), props, world_only());
        assert_eq!(prop_stages(&events), [Stage::Props(false)]);
        assert_eq!(empty_frame_stats(&renderer, &events, 1).prop_bytes, 0);
        drop(renderer);
        wait_closed(&events);
    }
}

// A reload of the same scene whose props fail drops the props the first load uploaded.
#[test]
fn a_failed_reload_of_the_same_scene_clears_its_props() {
    let _turn = one_at_a_time();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (props, _) = prop_loader(
        move |_| {
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(one_plate([50., 32., 50.], [1.; 3]))
            } else {
                Err("no props".into())
            }
        },
        no_skins,
    );
    let (renderer, events) = with_props(no_map_textures(), props, world_only());
    assert_eq!(
        prop_stages(&events),
        [Stage::Props(true), Stage::PropTextures(false)]
    );
    assert!(empty_frame_stats(&renderer, &events, 1).prop_bytes > 0);
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    assert_eq!(prop_stages(&events), [Stage::Props(false)]);
    assert_eq!(empty_frame_stats(&renderer, &events, 2).prop_bytes, 0);
    drop(renderer);
    wait_closed(&events);
}

// The real loader on a map path that does not exist still ends in one `PropsLoaded`, so a
// waiter on that event (the sky tests) never hangs.
#[test]
fn the_real_loader_on_a_missing_map_still_reports_its_props_failed() {
    let _turn = one_at_a_time();
    let (renderer, events) = with_props(no_map_textures(), core_props(), world_only());
    assert_eq!(prop_stages(&events), [Stage::Props(false)]);
    assert_eq!(empty_frame_stats(&renderer, &events, 1).prop_bytes, 0);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn props_for_an_older_scene_are_dropped_and_their_load_cancelled() {
    let _turn = one_at_a_time();
    let (calls, saw_cancel) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (counted, seen) = (Arc::clone(&calls), Arc::clone(&saw_cancel));
    // The first load waits for its cancel and then answers a plate; the second answers nothing.
    let (props, _) = prop_loader(
        move |cancel| {
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
                return Ok(one_plate([50., 32., 50.], [1.; 3]));
            }
            Ok(PropScene::default())
        },
        no_skins,
    );
    let (renderer, events) = with_props(no_map_textures(), props, world_only());
    let deadline = Instant::now() + Duration::from_secs(10);
    while calls.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "the first props load never started"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&world_only())).unwrap()));
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
    // The stale load sends no props event; the new one answers an empty scene.
    assert_eq!(
        prop_stages(&events),
        [Stage::Props(true), Stage::PropTextures(false)]
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !saw_cancel.load(Ordering::Relaxed) {
        assert!(
            Instant::now() < deadline,
            "the old props load was never cancelled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        empty_frame_stats(&renderer, &events, 1).prop_bytes,
        0,
        "stale props were uploaded"
    );
    drop(renderer);
    wait_closed(&events);
}

fn bgra(b: u8, g: u8, r: u8) -> u32 {
    u32::from_le_bytes([b, g, r, 255])
}

// Whether `channel` (0 r, 1 g, 2 b) is lit and the other two stay dark.
fn only(channel: usize, (r, g, b): (u8, u8, u8)) -> bool {
    let c = [r, g, b];
    c[channel] > 100 && (0..3).filter(|&i| i != channel).all(|i| c[i] < 30)
}

// The centre pixel and stats over the plain floor once `scene`'s props loaded without textures.
fn flat_prop_centre(scene: PropScene) -> ((u8, u8, u8), FrameStats) {
    let (props, _) = prop_loader(move |_| Ok(scene.clone()), no_skins);
    let (renderer, events) = with_props(no_map_textures(), props, world_only());
    assert_eq!(
        prop_stages(&events),
        [Stage::Props(true), Stage::PropTextures(false)],
        "the props load, then their textures fail"
    );
    let frame = frame_of(&renderer, &events, Arc::from([]), 1, &mut Vec::new());
    drop(renderer);
    wait_closed(&events);
    frame
}

#[test]
fn a_prop_draws_over_the_floor_in_the_ambient_light() {
    let _turn = one_at_a_time();
    let (centre, stats) = flat_prop_centre(one_plate([50., 32., 50.], [0., 0., 1.]));
    assert!(only(2, centre), "{centre:?}");
    assert_eq!(stats.prop_draws, 1);
}

#[test]
fn each_instance_reads_its_own_vertex_light() {
    let _turn = one_at_a_time();
    // Model 1 sits second in the shared vertex buffer, under the camera, lit green from light 0;
    // model 0 stands off the view, lit red from light 4. Reading model 1's light at its buffer
    // position instead of its own vertex index would show red.
    let scene = PropScene {
        models: vec![plate(true), plate(true)],
        instances: vec![
            prop_at(0, [5000., 0., 0.], Some(4)),
            prop_at(1, [50., 32., 50.], Some(0)),
        ],
        lights: [vec![bgra(0, 255, 0); 4], vec![bgra(0, 0, 255); 4]].concat(),
        ..PropScene::default()
    };
    let (centre, stats) = flat_prop_centre(scene);
    assert!(only(1, centre), "{centre:?}");
    assert_eq!(stats.prop_draws, 2);
}

#[test]
fn a_prop_in_the_3d_sky_is_not_drawn_at_its_own_spot() {
    let _turn = one_at_a_time();
    let mut scene = one_plate([50., 32., 50.], [0., 0., 1.]);
    scene.instances[0].in_sky = true;
    let (centre, stats) = flat_prop_centre(scene);
    assert!(is_floor(centre), "{centre:?}");
    assert_eq!(stats.prop_draws, 0);
}

#[test]
fn the_floor_hides_a_prop_under_it() {
    let _turn = one_at_a_time();
    let (centre, _) = flat_prop_centre(one_plate([50., 32., -50.], [0., 0., 1.]));
    assert!(is_floor(centre), "{centre:?}");
}

#[test]
fn a_frame_draws_once_per_model_skin_and_group() {
    let _turn = one_at_a_time();
    let mut split = plate(true);
    split.groups = vec![
        PropGroup {
            first: 0,
            count: 3,
            material: 0,
        },
        PropGroup {
            first: 3,
            count: 3,
            material: 1,
        },
    ];
    let mut other_skin = prop_at(0, [5000., 0., 0.], None);
    other_skin.skin = 1;
    let scene = PropScene {
        models: vec![split, plate(true)],
        instances: vec![
            prop_at(0, [5000., 0., 0.], None),
            prop_at(0, [6000., 0., 0.], None),
            other_skin,
            prop_at(1, [7000., 0., 0.], None),
        ],
        ambient: [1.; 3],
        ..PropScene::default()
    };
    // (model 0, skin 0) and (model 0, skin 1) draw two groups each, model 1 one.
    assert_eq!(flat_prop_centre(scene).1.prop_draws, 5);
}

// A lit world whose every material is white and whose lightmap holds `word` everywhere.
fn white_world(word: u32) -> TextureLoader {
    texture_loader(move |mesh, _, _| {
        let side = mesh.lightmap_layout().expect("a lit map").side();
        let looks = mesh
            .materials()
            .iter()
            .map(|_| MaterialLook::new(Some(0), Surface::Opaque))
            .collect();
        let lightmap = Lightmap::new(side, vec![word; (side * side) as usize]);
        Ok(MapTextures::new(
            vec![solid([255; 4])],
            looks,
            Some(lightmap),
            0,
        ))
    })
}

// Prop textures of `textures` with `look` for every batch entry.
fn skins_of(
    textures: Vec<MapTexture>,
    look: SkinLook,
) -> impl Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static {
    move |batch, _| {
        Ok(ModelSkins {
            textures: textures.clone(),
            looks: vec![vec![look]; batch.len()],
        })
    }
}

// The centre pixel, stats and stages once `scene`'s props and their textures from `skins` have
// answered, over `opts`'s map textured by `textures`.
fn textured_prop_centre(
    textures: TextureLoader,
    opts: BspOptions,
    scene: PropScene,
    skins: impl Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static,
) -> ((u8, u8, u8), FrameStats, Vec<Stage>) {
    let (props, _) = prop_loader(move |_| Ok(scene.clone()), skins);
    let (renderer, events) = with_props(textures, props, opts);
    let stages = prop_stages(&events);
    let (centre, stats) = frame_of(&renderer, &events, Arc::from([]), 1, &mut Vec::new());
    drop(renderer);
    wait_closed(&events);
    (centre, stats, stages)
}

fn close((a, b, c): (u8, u8, u8), (x, y, z): (u8, u8, u8), within: u8) -> bool {
    a.abs_diff(x) <= within && b.abs_diff(y) <= within && c.abs_diff(z) <= within
}

#[test]
fn a_textured_prop_matches_the_world_under_the_same_light() {
    let _turn = one_at_a_time();
    let white = || skins_of(vec![solid([255; 4])], look(Some(0), Surface::Opaque, false));
    let (floor, _, _) = textured_prop_centre(
        white_world(GREY_QUARTER),
        lit_opts(),
        PropScene::default(),
        white(),
    );
    let (prop, stats, stages) = textured_prop_centre(
        white_world(GREY_QUARTER),
        lit_opts(),
        one_plate([50., 32., 50.], [0.25; 3]),
        white(),
    );
    assert_eq!(stages.last(), Some(&Stage::PropTextures(true)));
    assert!(close(floor, prop, 4), "floor {floor:?} prop {prop:?}");
    assert_eq!(stats.prop_texture_bytes, 84);
}

#[test]
fn vertex_light_decodes_as_core_reads_it() {
    let _turn = one_at_a_time();
    let raw = bgra(40, 90, 200);
    let white = || skins_of(vec![solid([255; 4])], look(Some(0), Surface::Opaque, false));
    let mut lit = one_plate([50., 32., 50.], [0.; 3]);
    lit.instances[0].light = Some(0);
    lit.lights = vec![raw; 4];
    let (by_vertex, _, _) = textured_prop_centre(no_map_textures(), world_only(), lit, white());
    let ambient = one_plate([50., 32., 50.], tf2tools_core::vhv_light(raw));
    let (by_ambient, _, _) =
        textured_prop_centre(no_map_textures(), world_only(), ambient, white());
    assert!(by_vertex.0 > 60, "no light: {by_vertex:?}");
    assert!(
        close(by_vertex, by_ambient, 3),
        "vertex {by_vertex:?} ambient {by_ambient:?}"
    );
}

#[test]
fn alpha_test_cuts_out_and_back_faces_cull_unless_two_sided() {
    let _turn = one_at_a_time();
    let up = one_plate([50., 32., 50.], [1.; 3]);
    let mut down = up.clone();
    down.models[0] = plate(false);
    let green = |alpha, surface, two_sided| {
        skins_of(
            vec![solid([0, 255, 0, alpha])],
            look(Some(0), surface, two_sided),
        )
    };
    let centre = |scene: &PropScene, skins| {
        textured_prop_centre(no_map_textures(), world_only(), scene.clone(), skins).0
    };
    assert!(
        is_floor(centre(&up, green(0, Surface::AlphaTest, false))),
        "the cut-out drew"
    );
    assert!(
        only(1, centre(&up, green(255, Surface::Opaque, false))),
        "the front face did not draw"
    );
    assert!(
        is_floor(centre(&down, green(255, Surface::Opaque, false))),
        "a back face drew"
    );
    assert!(
        only(1, centre(&down, green(255, Surface::Opaque, true))),
        "a two-sided back face was culled"
    );
}

#[test]
fn a_group_without_a_texture_draws_flat_and_a_textured_one_shows_its_texture() {
    let _turn = one_at_a_time();
    let untextured = skins_of(vec![], look(None, Surface::Opaque, false));
    let green_light = one_plate([50., 32., 50.], [0., 1., 0.]);
    assert!(only(
        1,
        textured_prop_centre(no_map_textures(), world_only(), green_light, untextured).0
    ));
    let red = skins_of(
        vec![solid([255, 0, 0, 255])],
        look(Some(0), Surface::Opaque, false),
    );
    let white_light = one_plate([50., 32., 50.], [1.; 3]);
    assert!(only(
        0,
        textured_prop_centre(no_map_textures(), world_only(), white_light, red).0
    ));
}

#[test]
fn failing_or_panicking_prop_textures_keep_the_flat_props() {
    let _turn = one_at_a_time();
    let blue = || one_plate([50., 32., 50.], [0., 0., 1.]);
    let (centre, stats, stages) =
        textured_prop_centre(no_map_textures(), world_only(), blue(), no_skins);
    assert_eq!(stages.last(), Some(&Stage::PropTextures(false)));
    assert!(only(2, centre), "{centre:?}");
    assert_eq!(stats.prop_texture_bytes, 0);
    let panicking = |_: &[(u32, u8)], _: TextureLimits| -> Result<ModelSkins, String> {
        panic!("a broken prop texture")
    };
    let (centre, _, stages) =
        textured_prop_centre(no_map_textures(), world_only(), blue(), panicking);
    assert_eq!(stages.last(), Some(&Stage::PropTextures(false)));
    assert!(only(2, centre), "{centre:?}");
}

#[test]
fn a_translucent_prop_draws_over_the_maps_glass() {
    let _turn = one_at_a_time();
    // Grey floor, red glass at z 1, a half-green prop at z 50: drawn after the glass, green lies
    // on top; drawn before it, the glass would tint the prop red.
    let glass = two_layer([128, 128, 128, 255], [255, 0, 0, 128], Surface::Translucent);
    let skins = skins_of(
        vec![solid([0, 255, 0, 128])],
        look(Some(0), Surface::Translucent, false),
    );
    let ((r, g, b), stats, _) = textured_prop_centre(
        glass,
        blue_on_top(),
        one_plate([50., 32., 50.], [1.; 3]),
        skins,
    );
    assert!(g > r && r > b, "{:?}", (r, g, b));
    assert_eq!(stats.prop_draws, 1);
}

#[test]
fn translucent_props_draw_far_to_near() {
    let _turn = one_at_a_time();
    // The near blue plate (skin 0) comes first in batch order; only sorting draws the far green
    // one (skin 1) first, leaving blue on top.
    let near = prop_at(0, [50., 32., 80.], None);
    let far = PropPlace {
        skin: 1,
        ..prop_at(0, [50., 32., 50.], None)
    };
    let scene = PropScene {
        models: vec![plate(true)],
        instances: vec![near, far],
        ambient: [1.; 3],
        ..PropScene::default()
    };
    let skins = |batch: &[(u32, u8)], _: TextureLimits| -> Result<ModelSkins, String> {
        let looks = batch
            .iter()
            .map(|&(_, skin)| vec![look(Some(u32::from(skin)), Surface::Translucent, false)])
            .collect();
        Ok(ModelSkins {
            textures: vec![solid([0, 0, 255, 128]), solid([0, 255, 0, 128])],
            looks,
        })
    };
    let ((_, g, b), _, _) = textured_prop_centre(no_map_textures(), world_only(), scene, skins);
    assert!(b > g.saturating_add(20), "{:?}", (g, b));
}

// A real map's props through the real renderer, gating byte budgets and frame times.
fn real_props_gate(name: &str) {
    let _turn = one_at_a_time();
    let tf =
        PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf");
    let map = tf.join(format!("maps/{name}.bsp"));
    let mesh = Arc::new(tf2tools_core::load_map_file(&map).unwrap());
    let renderer = Renderer::spawn();
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::clone(&mesh));
    let start = Instant::now();
    renderer.load_textures(tf, map);
    // Only the prop events are read: `TexturesLoaded` has three senders.
    let mut props_at = None;
    loop {
        match next_event(&events, "the props") {
            RenderEvent::PropsLoaded { loaded } => {
                assert!(loaded, "{name}: the props failed");
                props_at = Some(start.elapsed());
            }
            RenderEvent::PropTexturesLoaded { loaded } => {
                assert!(loaded, "{name}: the prop textures failed");
                break;
            }
            _ => {}
        }
    }
    let props_at = props_at.expect("the props answered before their textures");
    let prop_textures_took = start.elapsed() - props_at;
    let (eye, _, _) = math::start_camera(&mesh, None);
    let (mut renders, mut totals, mut last) = (Vec::new(), Vec::new(), FrameStats::default());
    for i in 0..600u64 {
        renderer.draw(DrawRequest {
            width: 1920,
            height: 1080,
            view_proj: math::view_proj(eye, i as f32 * 0.6, 10., 1920. / 1080.),
            seq: i + 1,
            players: Arc::from([]),
            projectiles: Arc::from([]),
            movers: Arc::from([]),
            props: Arc::from([]),
            viewmodel: None,
        });
        let stats = loop {
            if let RenderEvent::Frame { seq, stats, .. } = next_event(&events, "a frame")
                && seq == i + 1
            {
                break stats;
            }
        };
        renders.push(stats.render);
        totals.push(stats.render + stats.readback);
        last = stats;
    }
    let (render, total) = (
        percentiles(&mut renders).unwrap(),
        percentiles(&mut totals).unwrap(),
    );
    println!(
        "{name}: props at {props_at:?} after the load, their textures {prop_textures_took:?} later; {} draws, {} B props, {} B prop textures; \
         render p50 {:?} p99 {:?}; render+readback p50 {:?} p99 {:?} max {:?} (gate 6.9 ms p99)",
        last.prop_draws,
        last.prop_bytes,
        last.prop_texture_bytes,
        render.p50,
        render.p99,
        total.p50,
        total.p99,
        total.max
    );
    let instances = (MAX_PROP_INSTANCES * PROP_INSTANCE_BYTES) as u64;
    assert!(
        last.prop_bytes <= PROP_MESH_BUDGET + PROP_LIGHT_BUDGET + instances,
        "{} B",
        last.prop_bytes
    );
    assert!(
        last.prop_texture_bytes <= PROP_TEXTURE_BUDGET,
        "{} B",
        last.prop_texture_bytes
    );
    assert!(last.prop_draws > 0, "{name}: no prop was drawn");
    assert!(
        total.p99 <= Duration::from_micros(6900),
        "render+readback p99 {:?}",
        total.p99
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn cp_sunshine_props_fit_their_budgets_and_the_frame_gate() {
    real_props_gate("cp_sunshine");
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn koth_product_final_props_fit_their_budgets_and_the_frame_gate() {
    real_props_gate("koth_product_final");
}

// Plane x = 90 makes blue brush *1 (true spot x 36..100, y 0..64, z 0) the 3D skybox and the
// grey floor (x 0..64) the world. From the sky camera at (98, 0, 1), scale 16, the brush shows
// at x -992..32, y 0..1024, z -16.
fn skybox_map(camera: bool) -> BspOptions {
    let sky = "\"classname\" \"sky_camera\"\n\"origin\" \"98 0 1\"\n\"scale\" \"16\"";
    BspOptions {
        split: Some(Split { back_solid: false }),
        split_dist: 90.0,
        brush_blue: true,
        entities: if camera {
            vec![sky.to_owned()]
        } else {
            Vec::new()
        },
        ..BspOptions::default()
    }
}

// The centre pixel of one 64x48 frame from `eye` at `yaw`, `pitch`, as (r, g, b).
fn centre_from(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    seq: u64,
    eye: [f32; 3],
    (yaw, pitch): (f32, f32),
) -> (u8, u8, u8) {
    renderer.draw(DrawRequest {
        width: 64,
        height: 48,
        view_proj: math::view_proj(eye, yaw, pitch, 64. / 48.),
        seq,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props: Arc::from([]),
        viewmodel: None,
    });
    loop {
        if let RenderEvent::Frame {
            image, seq: got, ..
        } = next_event(events, "the frame")
            && got == seq
        {
            let bytes = image.as_bytes(0).expect("one frame");
            let at = (24 * 64 + 32) * 4;
            return (bytes[at + 2], bytes[at + 1], bytes[at]);
        }
    }
}

const DOWN: (f32, f32) = (0., 89.);

// `is_blue` (b > r) already exists in this file; the sky checks need clear blue.
fn is_sky_blue((r, g, b): (u8, u8, u8)) -> bool {
    b > r.saturating_add(40) && b > g.saturating_add(40)
}

// `is_grey` already exists in this file for another check; this one is the lit floor.
fn is_floor_grey((r, g, b): (u8, u8, u8)) -> bool {
    r > 120 && r.abs_diff(g) < 8 && g.abs_diff(b) < 8
}

#[test]
fn the_3d_skybox_draws_scaled_from_the_sky_camera_behind_the_world() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_with_map(skybox_map(true));
    let true_spot = centre_from(&renderer, &events, 1, [80., 30., 300.], DOWN);
    assert!(
        !is_sky_blue(true_spot),
        "the brush still stands at its true spot: {true_spot:?}"
    );
    let scaled = centre_from(&renderer, &events, 2, [-512., 512., 3000.], DOWN);
    assert!(is_sky_blue(scaled), "no scaled skybox: {scaled:?}");
    // The scaled brush lies under the floor here but is nearer in sky depth; the world wins
    // only because depth is cleared after the sky.
    let over_floor = centre_from(&renderer, &events, 3, [0., 32., 1000.], DOWN);
    assert!(is_floor_grey(over_floor), "{over_floor:?}");
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn without_a_sky_camera_the_brush_draws_where_it_stands() {
    let _turn = one_at_a_time();
    let (renderer, events) = ready_with_map(skybox_map(false));
    assert!(is_sky_blue(centre_from(
        &renderer,
        &events,
        1,
        [80., 30., 300.],
        DOWN
    )));
    assert!(!is_sky_blue(centre_from(
        &renderer,
        &events,
        2,
        [-512., 512., 3000.],
        DOWN
    )));
    drop(renderer);
    wait_closed(&events);
}

fn sky_loader(make: impl Fn(&str) -> Result<SkyBox, String> + Send + Sync + 'static) -> SkyLoader {
    Arc::new(
        move |_tf: &Path, _map: &Path, name: &str, _l: TextureLimits, _c: &AtomicBool| make(name),
    )
}

// rt red, lf green, bk blue, ft yellow, up magenta, dn cyan.
fn six_colours() -> SkyBox {
    let c = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [255, 0, 255],
        [0, 255, 255],
    ];
    SkyBox::new(c.map(|[r, g, b]| Some(solid([r, g, b, 255]))))
}

fn with_sky(
    loader: SkyLoader,
    opts: BspOptions,
) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with_sky(core_textures(), core_props(), loader);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&opts)).unwrap()));
    (renderer, events)
}

// Skips the texture and prop events the core loaders send for the fake paths.
fn wait_sky(events: &async_channel::Receiver<RenderEvent>) -> bool {
    loop {
        if let RenderEvent::SkyLoaded { loaded } = next_event(events, "the sky") {
            return loaded;
        }
    }
}

fn named_sky() -> BspOptions {
    BspOptions {
        sky_name: Some("sky_test"),
        ..BspOptions::default()
    }
}

fn ask_textures(renderer: &Renderer) {
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
}

#[test]
fn a_named_map_asks_for_its_sky_and_reports_it() {
    let _turn = one_at_a_time();
    let names = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&names);
    let loader = sky_loader(move |name| {
        seen.lock().unwrap().push(name.to_owned());
        Ok(six_colours())
    });
    let (renderer, events) = with_sky(loader, named_sky());
    ask_textures(&renderer);
    assert!(wait_sky(&events));
    assert_eq!(*names.lock().unwrap(), ["sky_test"]);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_failing_or_panicking_sky_loader_reports_failure() {
    let _turn = one_at_a_time();
    for loader in [
        sky_loader(|_| Err("no sky".into())),
        sky_loader(|_| panic!("a broken sky")),
    ] {
        let (renderer, events) = with_sky(loader, named_sky());
        ask_textures(&renderer);
        assert!(!wait_sky(&events));
        drop(renderer);
        wait_closed(&events);
    }
}

#[test]
fn a_map_without_a_sky_name_never_asks() {
    let _turn = one_at_a_time();
    let calls = Arc::new(Mutex::new(0usize));
    let counted = Arc::clone(&calls);
    let loader = sky_loader(move |_| {
        *counted.lock().unwrap() += 1;
        Ok(six_colours())
    });
    let (renderer, events) = with_sky(loader, BspOptions::default());
    ask_textures(&renderer);
    // `TexturesLoaded` has three senders; `PropsLoaded` is the last word of the textures thread.
    loop {
        match next_event(&events, "the props") {
            RenderEvent::PropsLoaded { .. } => break,
            RenderEvent::SkyLoaded { .. } => panic!("an unnamed map reported a sky"),
            _ => {}
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(*calls.lock().unwrap(), 0);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_sky_that_arrives_after_a_new_scene_is_dropped() {
    let _turn = one_at_a_time();
    let loader = sky_loader(|_| {
        std::thread::sleep(Duration::from_millis(300));
        Ok(six_colours())
    });
    let (renderer, events) = with_sky(loader, named_sky());
    ask_textures(&renderer);
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&named_sky())).unwrap()));
    std::thread::sleep(Duration::from_millis(600));
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, RenderEvent::SkyLoaded { .. }),
            "a stale sky was reported"
        );
    }
    drop(renderer);
    wait_closed(&events);
}

const OPEN_AIR: [f32; 3] = [500., 500., 200.];

fn near_colour((r, g, b): (u8, u8, u8), want: [u8; 3]) -> bool {
    r.abs_diff(want[0]) < 30 && g.abs_diff(want[1]) < 30 && b.abs_diff(want[2]) < 30
}

#[test]
fn each_direction_shows_its_sky_face_without_a_sky_camera() {
    let _turn = one_at_a_time();
    // `named_sky` has no sky camera: the 2D sky draws all the same.
    let (renderer, events) = with_sky(sky_loader(|_| Ok(six_colours())), named_sky());
    let before = centre_from(&renderer, &events, 1, OPEN_AIR, (0., 0.));
    assert!(
        !near_colour(before, [255, 0, 0]),
        "a sky before any load: {before:?}"
    );
    ask_textures(&renderer);
    assert!(wait_sky(&events));
    let views = [
        ((0., 0.), [255, 0, 0]),
        ((180., 0.), [0, 255, 0]),
        ((90., 0.), [0, 0, 255]),
        ((270., 0.), [255, 255, 0]),
        ((0., -89.), [255, 0, 255]),
        ((0., 89.), [0, 255, 255]),
    ];
    for (seq, (view, want)) in (2..).zip(views) {
        let got = centre_from(&renderer, &events, seq, OPEN_AIR, view);
        assert!(near_colour(got, want), "{view:?}: {got:?}, want {want:?}");
    }
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_missing_face_is_grey_and_a_failed_sky_keeps_the_clear_colour() {
    let _turn = one_at_a_time();
    let mut faces = six_colours().faces().clone();
    faces[0] = None;
    let (renderer, events) = with_sky(
        sky_loader(move |_| Ok(SkyBox::new(faces.clone()))),
        named_sky(),
    );
    ask_textures(&renderer);
    assert!(wait_sky(&events));
    assert!(near_colour(
        centre_from(&renderer, &events, 1, OPEN_AIR, (0., 0.)),
        [128, 128, 128]
    ));
    drop(renderer);
    wait_closed(&events);
    let (renderer, events) = with_sky(sky_loader(|_| Err("no sky".into())), named_sky());
    let clear = centre_from(&renderer, &events, 1, OPEN_AIR, (0., 0.));
    ask_textures(&renderer);
    assert!(!wait_sky(&events));
    assert_eq!(
        centre_from(&renderer, &events, 2, OPEN_AIR, (0., 0.)),
        clear
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_new_scene_drops_the_cube() {
    let _turn = one_at_a_time();
    let (renderer, events) = with_sky(sky_loader(|_| Ok(six_colours())), named_sky());
    let clear = centre_from(&renderer, &events, 1, OPEN_AIR, (0., 0.));
    ask_textures(&renderer);
    assert!(wait_sky(&events));
    renderer.load_scene(Arc::new(
        load_map_mesh(&bsp(&BspOptions::default())).unwrap(),
    ));
    assert_eq!(
        centre_from(&renderer, &events, 2, OPEN_AIR, (0., 0.)),
        clear
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn a_reload_whose_sky_fails_leaves_no_sky_drawn() {
    let _turn = one_at_a_time();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = sky_loader(move |_| match counted.fetch_add(1, Ordering::SeqCst) {
        0 => Ok(six_colours()),
        _ => Err("no sky".into()),
    });
    let (renderer, events) = with_sky(loader, named_sky());
    let clear = centre_from(&renderer, &events, 1, OPEN_AIR, (0., 0.));
    ask_textures(&renderer);
    assert!(wait_sky(&events));
    let red = centre_from(&renderer, &events, 2, OPEN_AIR, (0., 0.));
    assert!(near_colour(red, [255, 0, 0]), "{red:?}");
    ask_textures(&renderer);
    assert!(!wait_sky(&events));
    assert_eq!(
        centre_from(&renderer, &events, 3, OPEN_AIR, (0., 0.)),
        clear
    );
    drop(renderer);
    wait_closed(&events);
}

// A red 48x48 plate at (60, 30, 2), in or out of the 3D sky, on `opts`'s map, loaded flat.
fn plate_on(in_sky: bool, opts: BspOptions) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let mut scene = one_plate([60., 30., 2.], [1., 0., 0.]);
    scene.instances[0].in_sky = in_sky;
    let (props, _) = prop_loader(move |_| Ok(scene.clone()), no_skins);
    let (renderer, events) = with_props(no_map_textures(), props, opts);
    assert_eq!(
        prop_stages(&events),
        [Stage::Props(true), Stage::PropTextures(false)],
        "the plate loads, then its textures fail"
    );
    (renderer, events)
}

// In the sky (camera (98, 0, 1), scale 16) the plate shows at
// 16 * ((60, 30, 2) - (98, 0, 1)) = (-608, 480, 16), 768 units wide, above the scaled blue
// brush. At pitch 89 the centre ray lands about 0.0175 x height ahead in x.
fn plate_renderer(in_sky: bool) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    plate_on(in_sky, skybox_map(true))
}

const PLATE_SPOT: [f32; 3] = [55., 30., 300.];
const PLATE_SCALED: [f32; 3] = [-660., 480., 3000.];

#[test]
fn a_skybox_prop_draws_scaled_with_the_skybox_and_not_where_it_stands() {
    let _turn = one_at_a_time();
    let (renderer, events) = plate_renderer(true);
    let sky_at_spot = centre_from(&renderer, &events, 1, PLATE_SPOT, DOWN);
    let sky_scaled = centre_from(&renderer, &events, 2, PLATE_SCALED, DOWN);
    drop(renderer);
    wait_closed(&events);
    let (renderer, events) = plate_renderer(false);
    let world_at_spot = centre_from(&renderer, &events, 1, PLATE_SPOT, DOWN);
    let world_scaled = centre_from(&renderer, &events, 2, PLATE_SCALED, DOWN);
    drop(renderer);
    wait_closed(&events);
    assert!(
        only(0, world_at_spot) && !only(0, sky_at_spot),
        "{world_at_spot:?} {sky_at_spot:?}"
    );
    assert!(
        only(0, sky_scaled) && !only(0, world_scaled),
        "{sky_scaled:?} {world_scaled:?}"
    );
}

// Core keeps a sky camera whose area would take every face from the mesh, yet still flags the
// props there as in the sky; with no camera to draw them from, they draw nowhere.
#[test]
fn a_skybox_prop_draws_nothing_when_the_mesh_has_no_sky_camera() {
    let _turn = one_at_a_time();
    let every_face_in_the_sky = BspOptions {
        split_dist: -10.0,
        ..skybox_map(true)
    };
    let mesh = load_map_mesh(&bsp(&every_face_in_the_sky)).unwrap();
    assert!(mesh.sky_camera().is_none(), "the guard kept the sky camera");
    let (renderer, events) = plate_on(true, every_face_in_the_sky);
    let at_spot = centre_from(&renderer, &events, 1, PLATE_SPOT, DOWN);
    let scaled = centre_from(&renderer, &events, 2, PLATE_SCALED, DOWN);
    let stats = empty_frame_stats(&renderer, &events, 3);
    drop(renderer);
    wait_closed(&events);
    assert!(
        !only(0, at_spot) && !only(0, scaled),
        "{at_spot:?} {scaled:?}"
    );
    assert_eq!(stats.prop_draws, 0);
}

// A skybox drawn only by props, with no brush face of its own, still gets its sky pass. The
// camera at (120, 0, 1) stands alone past the split at x 110, so the plate shows scaled at
// 16 * ((60, 30, 2) - (120, 0, 1)) = (-960, 480, 16).
#[test]
fn a_skybox_of_props_alone_still_draws() {
    let _turn = one_at_a_time();
    let props_only = BspOptions {
        split_dist: 110.0,
        entities: vec![
            "\"classname\" \"sky_camera\"\n\"origin\" \"120 0 1\"\n\"scale\" \"16\"".to_owned(),
        ],
        ..skybox_map(false)
    };
    let mesh = load_map_mesh(&bsp(&props_only)).unwrap();
    assert!(
        mesh.sky_camera().is_some() && mesh.sky_ranges().is_empty(),
        "the fixture needs a camera with no sky faces"
    );
    let (renderer, events) = plate_on(true, props_only);
    let scaled = centre_from(&renderer, &events, 1, [-1012., 480., 3000.], DOWN);
    drop(renderer);
    wait_closed(&events);
    assert!(only(0, scaled), "{scaled:?}");
}

// One 64x48 top-down request carrying `props`.
fn prop_request(seq: u64, props: Arc<[PropDraw]>) -> DrawRequest {
    DrawRequest {
        width: 64,
        height: 48,
        view_proj: above(64. / 48.),
        seq,
        players: Arc::from([]),
        projectiles: Arc::from([]),
        movers: Arc::from([]),
        props,
        viewmodel: None,
    }
}

#[test]
fn props_whose_models_never_loaded_draw_nothing() {
    let _turn = one_at_a_time();
    let matrix = [[1., 0., 0., 50.], [0., 1., 0., 32.], [0., 0., 1., 0.]];
    let (renderer, events) = ready_renderer();
    let centre = |seq, props| {
        renderer.draw(prop_request(seq, props));
        loop {
            if let RenderEvent::Frame {
                image, seq: got, ..
            } = next_event(&events, "the frame")
                && got == seq
            {
                let bytes = image.as_bytes(0).expect("one frame");
                let at = (24 * 64 + 32) * 4;
                return (bytes[at + 2], bytes[at + 1], bytes[at]);
            }
        }
    };
    let with = centre(
        1,
        Arc::from([PropDraw {
            model: 0,
            matrix,
            skin: 0,
        }]),
    );
    let without = centre(2, Arc::from([]));
    assert_eq!(with, without);
    drop(renderer);
    wait_closed(&events);
}

// A renderer showing the synthetic floors with props from `props`; its map files not yet given.
fn scene_only(props: PropLoader) -> (Renderer, async_channel::Receiver<RenderEvent>) {
    let renderer = Renderer::spawn_with_props(no_map_textures(), props);
    let events = renderer.events();
    assert!(
        matches!(next_event(&events, "the device"), RenderEvent::Ready),
        "this machine has no usable GPU adapter"
    );
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&world_only())).unwrap()));
    (renderer, events)
}

fn give_map_files(renderer: &Renderer) {
    renderer.load_textures(PathBuf::from("/tf"), PathBuf::from("/tf/maps/m.bsp"));
}

fn plate_looks() -> DynamicLoad {
    (
        Arc::from(vec!["models/plate.mdl".to_owned()]),
        Arc::from(vec![(0, 0)]),
    )
}

// The dynamic props' answer, skipping every other event.
fn dynamic_loaded(events: &async_channel::Receiver<RenderEvent>) -> bool {
    loop {
        if let RenderEvent::DynamicPropsLoaded { loaded } = next_event(events, "the dynamic props")
        {
            return loaded;
        }
    }
}

// Every dynamic answer that arrives before frame `seq`, which this asks for.
fn dynamic_answers_before_frame(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    seq: u64,
) -> Vec<bool> {
    renderer.draw(prop_request(seq, Arc::from([])));
    let mut seen = Vec::new();
    loop {
        match next_event(events, "the frame") {
            RenderEvent::Frame { seq: got, .. } if got == seq => return seen,
            RenderEvent::DynamicPropsLoaded { loaded } => seen.push(loaded),
            _ => {}
        }
    }
}

// The stats of frame `seq`, which this asks for after every command already sent.
fn stats_of_frame(
    renderer: &Renderer,
    events: &async_channel::Receiver<RenderEvent>,
    seq: u64,
) -> FrameStats {
    renderer.draw(prop_request(seq, Arc::from([])));
    loop {
        if let RenderEvent::Frame {
            seq: got, stats, ..
        } = next_event(events, "the frame")
            && got == seq
        {
            return stats;
        }
    }
}

// Polls `done` every 5 ms for at most ten seconds.
fn within_ten_seconds(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn dynamic_props_load_once_both_the_map_files_and_the_looks_are_in() {
    let _turn = one_at_a_time();
    let plate_ask = vec![("models/plate.mdl".to_owned(), 0)];
    // Looks first: held until the map files arrive.
    let (props, asks) = dynamic_prop_loader(|_, _| Ok(one_plate([0.; 3], [1.; 3])), no_skins);
    let (renderer, events) = scene_only(props);
    let (models, looks) = plate_looks();
    renderer.load_dynamic_props(models, looks);
    assert!(dynamic_answers_before_frame(&renderer, &events, 1).is_empty());
    assert!(asks.lock().unwrap().dynamic.is_empty(), "no map files yet");
    give_map_files(&renderer);
    assert!(dynamic_loaded(&events));
    assert_eq!(
        asks.lock().unwrap().dynamic,
        std::slice::from_ref(&plate_ask)
    );
    drop(renderer);
    wait_closed(&events);
    // Map files first: the looks start the load.
    let (props, asks) = dynamic_prop_loader(|_, _| Ok(one_plate([0.; 3], [1.; 3])), no_skins);
    let (renderer, events) = scene_only(props);
    give_map_files(&renderer);
    let (models, looks) = plate_looks();
    renderer.load_dynamic_props(models, looks);
    assert!(dynamic_loaded(&events));
    assert_eq!(asks.lock().unwrap().dynamic, [plate_ask]);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn an_over_cap_look_list_is_cut_before_its_paths_are_copied() {
    let _turn = one_at_a_time();
    let (props, asks) = dynamic_prop_loader(|_, _| Ok(one_plate([0.; 3], [1.; 3])), no_skins);
    let (renderer, events) = scene_only(props);
    give_map_files(&renderer);
    let models: Arc<[String]> = Arc::from(vec!["models/plate.mdl".to_owned()]);
    let looks: Arc<[(u32, u8)]> = vec![(0, 0); MAX_PROP_INSTANCES + 5].into();
    renderer.load_dynamic_props(models, looks);
    assert!(dynamic_loaded(&events));
    let asked: Vec<usize> = asks.lock().unwrap().dynamic.iter().map(Vec::len).collect();
    assert_eq!(asked, [MAX_PROP_INSTANCES]);
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn failing_or_panicking_dynamic_props_answer_not_loaded() {
    let _turn = one_at_a_time();
    let failing = dynamic_prop_loader(|_, _| Err("no models".into()), no_skins).0;
    let panicking = dynamic_prop_loader(
        |_, _| -> Result<PropScene, String> { panic!("a broken prop") },
        no_skins,
    )
    .0;
    for props in [failing, panicking] {
        let (renderer, events) = scene_only(props);
        give_map_files(&renderer);
        let (models, looks) = plate_looks();
        renderer.load_dynamic_props(models, looks);
        assert!(!dynamic_loaded(&events));
        drop(renderer);
        wait_closed(&events);
    }
}

#[test]
fn a_new_scene_cancels_the_dynamic_load_and_drops_its_answer() {
    let _turn = one_at_a_time();
    let cancelled = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&cancelled);
    let (props, asks) = dynamic_prop_loader(
        move |_, cancel| {
            // Hold the load until the renderer cancels it, for at most ten seconds.
            let until = Instant::now() + Duration::from_secs(10);
            while !cancel.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
            Ok(one_plate([0.; 3], [1.; 3]))
        },
        no_skins,
    );
    let (renderer, events) = scene_only(props);
    give_map_files(&renderer);
    let (models, looks) = plate_looks();
    renderer.load_dynamic_props(models, looks);
    within_ten_seconds("the dynamic load never started", || {
        !asks.lock().unwrap().dynamic.is_empty()
    });
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&world_only())).unwrap()));
    within_ten_seconds("load_scene never cancelled the dynamic load", || {
        cancelled.load(Ordering::Relaxed)
    });
    assert!(
        dynamic_answers_before_frame(&renderer, &events, 1).is_empty(),
        "the old scene's answer is dropped"
    );
    drop(renderer);
    wait_closed(&events);
}

#[test]
fn looks_held_for_the_old_scene_are_dropped_by_a_new_one() {
    let _turn = one_at_a_time();
    let (props, asks) = dynamic_prop_loader(|_, _| Ok(one_plate([0.; 3], [1.; 3])), no_skins);
    let (renderer, events) = scene_only(props);
    let (models, looks) = plate_looks();
    renderer.load_dynamic_props(models, looks);
    renderer.load_scene(Arc::new(load_map_mesh(&bsp(&world_only())).unwrap()));
    give_map_files(&renderer);
    // Loads start on the render thread, so a frame drawn after the map files reflects whether
    // one started.
    prop_stages(&events);
    assert_eq!(
        stats_of_frame(&renderer, &events, 1).dynamic_loads,
        0,
        "looks held for the old scene must not start a load"
    );
    assert!(asks.lock().unwrap().dynamic.is_empty());
    drop(renderer);
    wait_closed(&events);
}

// A plate draw at `x`, over the centre at x 50, y 32, z 50.
fn plate_at(x: f32) -> PropDraw {
    PropDraw {
        model: 0,
        matrix: [[1., 0., 0., x], [0., 1., 0., 32.], [0., 0., 1., 50.]],
        skin: 0,
    }
}

// A frame's centre pixel as (r, g, b), with its stats.
type Shot = ((u8, u8, u8), FrameStats);

// The stats of a frame once the static props have settled, then the centre pixel and stats of each
// frame in `frames`, once one dynamic plate textured by `skins` has loaded over `opts`'s map.
fn dynamic_centres(
    textures: TextureLoader,
    opts: BspOptions,
    skins: impl Fn(&[(u32, u8)], TextureLimits) -> Result<ModelSkins, String> + Send + Sync + 'static,
    frames: &[Arc<[PropDraw]>],
) -> (FrameStats, Vec<Shot>) {
    let (props, _) = dynamic_prop_loader(|_, _| Ok(one_plate([0.; 3], [1.; 3])), skins);
    let (renderer, events) = with_props(textures, props, opts);
    // The static off-screen plate settles first, so later frames differ from this one only by
    // the dynamic pack.
    prop_stages(&events);
    let baseline = stats_of_frame(&renderer, &events, 1);
    let (models, looks) = plate_looks();
    renderer.load_dynamic_props(models, looks);
    assert!(dynamic_loaded(&events), "the dynamic plate uploads");
    let mut centres = Vec::new();
    for (seq, props) in (2..).zip(frames) {
        renderer.draw(prop_request(seq, Arc::clone(props)));
        loop {
            if let RenderEvent::Frame {
                image,
                seq: got,
                stats,
            } = next_event(&events, "the frame")
                && got == seq
            {
                let bytes = image.as_bytes(0).expect("one frame");
                let at = (24 * 64 + 32) * 4;
                centres.push(((bytes[at + 2], bytes[at + 1], bytes[at]), stats));
                break;
            }
        }
    }
    drop(renderer);
    wait_closed(&events);
    (baseline, centres)
}

#[test]
fn a_dynamic_prop_draws_where_the_demo_has_it_and_more_props_grow_the_buffer() {
    let _turn = one_at_a_time();
    let blue = skins_of(
        vec![solid([0, 0, 255, 255])],
        look(Some(0), Surface::Opaque, false),
    );
    let four: Arc<[PropDraw]> = Arc::from([
        plate_at(-900.),
        plate_at(-700.),
        plate_at(-500.),
        plate_at(50.),
    ]);
    let frames: Vec<Arc<[PropDraw]>> = vec![
        Arc::from([]),
        Arc::from([plate_at(50.)]),
        Arc::from([plate_at(-900.)]),
        Arc::clone(&four),
        Arc::clone(&four),
    ];
    let (baseline, shots) = dynamic_centres(no_map_textures(), world_only(), blue, &frames);
    let c: Vec<(u8, u8, u8)> = shots.iter().map(|(centre, _)| *centre).collect();
    let (r, g, b) = c[1];
    assert!(
        b > r.saturating_add(40) && b > g.saturating_add(40),
        "the plate covers the centre: {:?}",
        c[1]
    );
    assert_eq!(c[2], c[0], "moved away, the centre shows the floor again");
    assert_eq!(
        c[3], c[1],
        "the fourth instance, past the first buffer, draws"
    );
    // A paused frame hands the same `Arc` again: it draws the same and rewrites nothing.
    assert!(Arc::ptr_eq(&frames[3], &frames[4]));
    assert_eq!(c[4], c[3]);
    assert_eq!((shots[3].1.prop_rewrites, shots[4].1.prop_rewrites), (1, 0));
    // Against the static props alone, the dynamic pack's one batch adds no draw while empty
    // (frame 0) and one draw when shown, and its upload adds to the prop bytes.
    let draws: Vec<u32> = (shots.iter())
        .map(|(_, s)| s.prop_draws - baseline.prop_draws)
        .collect();
    assert_eq!(
        draws,
        [0, 1, 1, 1, 1],
        "an empty dynamic batch issues no draw"
    );
    assert!(
        shots[0].1.prop_bytes > baseline.prop_bytes,
        "the dynamic pack counts in prop_bytes"
    );
    assert!(
        shots[3].1.prop_bytes >= shots[0].1.prop_bytes,
        "a grown instance buffer never shrinks the count"
    );
}

#[test]
fn a_translucent_dynamic_prop_draws_over_the_maps_glass() {
    let _turn = one_at_a_time();
    // Grey floor, red glass at z 1, a half-green plate at z 50: drawn after the glass, green lies
    // on top; left out of the translucent list, the centre shows only the red glass over grey.
    // The centre plate is the second instance, so the upload's list cannot draw it by chance.
    let glass = two_layer([128, 128, 128, 255], [255, 0, 0, 128], Surface::Translucent);
    let green = skins_of(
        vec![solid([0, 255, 0, 128])],
        look(Some(0), Surface::Translucent, false),
    );
    let (_, shots) = dynamic_centres(
        glass,
        blue_on_top(),
        green,
        &[Arc::from([plate_at(-900.), plate_at(50.)])],
    );
    let (r, g, b) = shots[0].0;
    assert!(g > r && r > b, "{:?}", (r, g, b));
}
