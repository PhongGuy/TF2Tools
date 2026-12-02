//! The viewport's class models: pose inputs in every draw, the TF2 folder handed to the
//! renderer, and a fresh frame when a rig arrives.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::TestAppContext;
use tf2tools_app::viewer::RenderEvent;
use tf2tools_core::{DemoTracks, SnapshotPlayer, Team, TfClass};

use crate::support;
use crate::support::demo_viewer::{StubAnswer, viewport_window};
use crate::support::fake_rig::ITEMS;

// One BLU Soldier walking +x from x 10 at z 64 over ticks 1000..=1100.
fn walker() -> Arc<DemoTracks> {
    let frames: Vec<(u32, Vec<(u32, SnapshotPlayer)>)> = (1000..=1100u32)
        .map(|t| {
            let x = 10. + (t - 1000) as f32;
            (
                t,
                vec![(
                    1,
                    SnapshotPlayer::new(
                        Team::Blue,
                        TfClass::Soldier,
                        [x, 0., 64.],
                        0.,
                        0.,
                        68.,
                        false,
                    ),
                )],
            )
        })
        .collect();
    Arc::new(DemoTracks::from_entity_frames(1. / 66., &frames, &[(1, "Walker")]).expect("tracks"))
}

#[gpui_kit::test]
fn every_draw_with_tracks_carries_the_players_pose_input(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let last = stub.draws().last().cloned().expect("a draw");
    assert_eq!(last.players.len(), 1);
    let anim = last.players[0].anim.expect("a pose input");
    assert_eq!((anim.class(), anim.team()), (TfClass::Soldier, Team::Blue));
}

#[gpui_kit::test]
fn set_models_hands_the_folder_over_and_redraws_once_the_slots_are_read(cx: &mut TestAppContext) {
    let env = support::env();
    let tf = env.game.join("tf");
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_models(tf.clone(), cx)));
    support::settle(cx, win);
    assert_eq!(stub.models(), [tf]);
    assert!(
        stub.draws().len() > before,
        "no frame after the slots were read"
    );
    assert!(stub.draws().last().unwrap().players[0].anim.is_some());
}

#[gpui_kit::test]
fn a_rig_that_loads_asks_for_a_fresh_frame_and_one_that_fails_does_not(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    stub.events
        .try_send(RenderEvent::RigLoaded {
            class: TfClass::Soldier,
            loaded: true,
        })
        .unwrap();
    support::settle(cx, win);
    let after = stub.draws().len();
    assert!(after > before, "no frame after a rig loaded");
    stub.events
        .try_send(RenderEvent::RigLoaded {
            class: TfClass::Soldier,
            loaded: false,
        })
        .unwrap();
    support::settle(cx, win);
    assert_eq!(stub.draws().len(), after, "a failed rig asked for a frame");
}

#[gpui_kit::test]
fn set_textures_hands_the_folder_and_map_to_the_renderer(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    let (tf, map) = (
        PathBuf::from("/game/tf"),
        PathBuf::from("/game/tf/maps/m.bsp"),
    );
    cx.update(|cx| viewport.update(cx, |v, _| v.set_textures(tf.clone(), map.clone())));
    support::settle(cx, win);
    assert_eq!(stub.textures(), [(tf, map)]);
}

#[gpui_kit::test]
fn loaded_textures_ask_for_a_fresh_frame_and_failed_ones_do_not(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    stub.events
        .try_send(RenderEvent::TexturesLoaded { loaded: false })
        .unwrap();
    support::settle(cx, win);
    assert_eq!(stub.draws().len(), before);
    stub.events
        .try_send(RenderEvent::TexturesLoaded { loaded: true })
        .unwrap();
    support::settle(cx, win);
    assert!(
        stub.draws().len() > before,
        "no frame after textures loaded"
    );
}

#[gpui_kit::test]
fn a_weapon_that_loads_asks_for_a_fresh_frame_and_one_that_fails_does_not(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    let path = "models/weapons/c_models/c_rocketlauncher.mdl".to_owned();
    stub.events
        .try_send(RenderEvent::WeaponLoaded {
            path: path.clone(),
            loaded: true,
        })
        .unwrap();
    support::settle(cx, win);
    let after = stub.draws().len();
    assert!(after > before, "no frame after a weapon loaded");
    stub.events
        .try_send(RenderEvent::WeaponLoaded {
            path,
            loaded: false,
        })
        .unwrap();
    support::settle(cx, win);
    assert_eq!(
        stub.draws().len(),
        after,
        "a failed weapon asked for a frame"
    );
}

#[gpui_kit::test]
fn set_models_hands_over_the_weapon_table_it_read(cx: &mut TestAppContext) {
    let env = support::env();
    let tf = env.game.join("tf");
    let items = tf.join("scripts/items");
    std::fs::create_dir_all(&items).unwrap();
    std::fs::write(items.join("items_game.txt"), ITEMS).unwrap();
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_models(tf.clone(), cx)));
    support::settle(cx, win);
    assert_eq!(
        (stub.models(), stub.weapons()),
        (vec![tf.clone()], vec![tf])
    );
}

#[gpui_kit::test]
fn a_folder_without_items_game_sends_no_weapon_table(cx: &mut TestAppContext) {
    let missing = support::env().game.join("no-such-tf");
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_models(missing.clone(), cx)));
    support::settle(cx, win);
    assert_eq!(stub.models(), [missing]);
    assert!(stub.weapons().is_empty());
}

#[gpui_kit::test]
fn arms_that_load_ask_for_a_fresh_frame_and_failed_ones_do_not(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    stub.events
        .try_send(RenderEvent::ArmsLoaded {
            class: TfClass::Soldier,
            loaded: true,
        })
        .unwrap();
    support::settle(cx, win);
    let after = stub.draws().len();
    assert!(after > before, "no frame after the arms loaded");
    stub.events
        .try_send(RenderEvent::ArmsLoaded {
            class: TfClass::Soldier,
            loaded: false,
        })
        .unwrap();
    support::settle(cx, win);
    assert_eq!(stub.draws().len(), after, "failed arms asked for a frame");
}

#[gpui_kit::test]
fn loaded_props_and_their_textures_ask_for_a_fresh_frame_and_failures_do_not(
    cx: &mut TestAppContext,
) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    for failed in [
        RenderEvent::PropsLoaded { loaded: false },
        RenderEvent::PropTexturesLoaded { loaded: false },
    ] {
        let before = stub.draws().len();
        stub.events.try_send(failed).unwrap();
        support::settle(cx, win);
        assert_eq!(stub.draws().len(), before);
    }
    for loaded in [
        RenderEvent::PropsLoaded { loaded: true },
        RenderEvent::PropTexturesLoaded { loaded: true },
    ] {
        let before = stub.draws().len();
        stub.events.try_send(loaded).unwrap();
        support::settle(cx, win);
        assert!(
            stub.draws().len() > before,
            "no frame after a prop stage loaded"
        );
    }
}

#[gpui_kit::test]
fn a_loaded_sky_asks_for_a_fresh_frame_and_a_failed_one_does_not(cx: &mut TestAppContext) {
    let (win, viewport, stub) = viewport_window(cx, StubAnswer::Frames);
    cx.update(|cx| viewport.update(cx, |v, cx| v.set_tracks(walker(), cx)));
    support::settle(cx, win);
    let before = stub.draws().len();
    stub.events
        .try_send(RenderEvent::SkyLoaded { loaded: false })
        .unwrap();
    support::settle(cx, win);
    assert_eq!(stub.draws().len(), before, "a failed sky asked for a frame");
    stub.events
        .try_send(RenderEvent::SkyLoaded { loaded: true })
        .unwrap();
    support::settle(cx, win);
    assert!(stub.draws().len() > before, "no frame after the sky loaded");
}
