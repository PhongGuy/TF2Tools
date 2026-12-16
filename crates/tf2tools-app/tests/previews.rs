use crate::support;
use crate::support::Opened as _;

use std::sync::Arc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, ImageSource, TestAppContext, Window, div, img, px};
use tf2tools_app::previews::{CrosshairPreviews, DECODE_BATCH, Decoder, Preview, to_render_image};
use tf2tools_app::services::Services;
use tf2tools_core::{CrosshairId, CrosshairRef, RgbaImage};

fn previews(cx: &mut TestAppContext, env: &support::Env) -> (Services, Entity<CrosshairPreviews>) {
    support::init(cx);
    let services = support::services(env, support::no_steam());
    support::install_services(cx, services.clone());
    let previews = cx.update(CrosshairPreviews::global);
    (services, previews)
}

fn drain(cx: &mut TestAppContext, previews: &Entity<CrosshairPreviews>) {
    support::wait_real(cx, "the decodes", |cx| {
        cx.update(|cx| previews.read(cx).pending() == 0)
    });
}

fn preview_of(
    cx: &mut TestAppContext,
    previews: &Entity<CrosshairPreviews>,
    crosshair: &CrosshairRef,
) -> Preview {
    cx.update(|cx| previews.read(cx).preview(crosshair, cx))
}

#[test]
fn to_render_image_swaps_red_and_blue() {
    let image = to_render_image(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    assert_eq!(image.as_bytes(0).unwrap(), &[3, 2, 1, 4, 7, 6, 5, 8]);
    let size = image.size(0);
    assert_eq!((i32::from(size.width), i32::from(size.height)), (2, 1));
    assert!(to_render_image(2, 2, vec![0; 8]).is_none());
}

#[gpui_kit::test]
fn the_cache_is_one_entity_per_session(cx: &mut TestAppContext) {
    let env = support::env();
    let (_, first) = previews(cx, &env);
    let second = cx.update(CrosshairPreviews::global);
    assert_eq!(first.entity_id(), second.entity_id());
}

#[gpui_kit::test]
fn a_bundled_builtin_decodes_its_vtf_once(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    let first = CrosshairRef::Builtin(services.builtins.all()[0].name().to_owned());
    assert!(matches!(
        preview_of(cx, &previews, &first),
        Preview::Pending
    ));
    previews.update(cx, |p, cx| p.request([first.clone(), first.clone()], cx));
    drain(cx, &previews);
    assert!(matches!(
        preview_of(cx, &previews, &first),
        Preview::Ready(ImageSource::Render(_))
    ));
    previews.update(cx, |p, cx| p.request([first], cx));
    assert_eq!(cx.update(|cx| previews.read(cx).pending()), 0);
    assert_eq!(cx.update(|cx| previews.read(cx).decodes()), 1);
}

#[gpui_kit::test]
fn warming_decodes_every_bundled_builtin(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    cx.update(CrosshairPreviews::warm_builtins);
    drain(cx, &previews);
    for builtin in services.builtins.all() {
        let crosshair = CrosshairRef::Builtin(builtin.name().to_owned());
        assert!(
            matches!(
                preview_of(cx, &previews, &crosshair),
                Preview::Ready(ImageSource::Render(_))
            ),
            "{}",
            builtin.name()
        );
    }
    assert_eq!(
        cx.update(|cx| previews.read(cx).decodes()),
        services.builtins.len()
    );
}

#[gpui_kit::test]
fn a_library_crosshair_decodes_once(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    let dot = support::seed_crosshair(&services, &env, "Dot");
    let dot = CrosshairRef::Library(dot.id().clone());
    assert!(matches!(preview_of(cx, &previews, &dot), Preview::Pending));
    previews.update(cx, |p, cx| p.request([dot.clone(), dot.clone()], cx));
    drain(cx, &previews);
    match preview_of(cx, &previews, &dot) {
        Preview::Ready(ImageSource::Render(image)) => {
            let size = image.size(0);
            assert_eq!((i32::from(size.width), i32::from(size.height)), (64, 64));
        }
        _ => panic!("the decoded VTF"),
    }
    previews.update(cx, |p, cx| p.request([dot], cx));
    assert_eq!(cx.update(|cx| previews.read(cx).pending()), 0);
    assert_eq!(cx.update(|cx| previews.read(cx).decodes()), 1);
}

#[gpui_kit::test]
fn an_unknown_crosshair_ends_missing(cx: &mut TestAppContext) {
    let env = support::env();
    let (_, previews) = previews(cx, &env);
    let unknown = CrosshairRef::Builtin("nope".into());
    let gone = CrosshairRef::Library(CrosshairId::new("gone-1a2b3c4d"));
    previews.update(cx, |p, cx| p.request([unknown.clone(), gone.clone()], cx));
    drain(cx, &previews);
    assert!(matches!(
        preview_of(cx, &previews, &unknown),
        Preview::Missing
    ));
    assert!(matches!(preview_of(cx, &previews, &gone), Preview::Missing));
}

#[gpui_kit::test]
fn more_than_a_batch_all_decode(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    let count = DECODE_BATCH + 8;
    let refs: Vec<CrosshairRef> = (0..count)
        .map(|i| {
            let entry = support::seed_crosshair(&services, &env, &format!("Dot {i:02}"));
            CrosshairRef::Library(entry.id().clone())
        })
        .collect();
    previews.update(cx, |p, cx| p.request(refs.clone(), cx));
    drain(cx, &previews);
    for r in &refs {
        assert!(
            matches!(preview_of(cx, &previews, r), Preview::Ready(_)),
            "{r:?}"
        );
    }
    assert_eq!(cx.update(|cx| previews.read(cx).decodes()), count);
}

struct Shown(Vec<(&'static str, ImageSource)>);

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.iter().map(|(id, source)| {
            div()
                .id(*id)
                .test_support()
                .size(px(64.))
                .child(img(source.clone()).size(px(64.)))
        }))
    }
}

#[gpui_kit::test]
fn both_kinds_of_preview_render_headlessly(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    let builtin = CrosshairRef::Builtin(services.builtins.all()[0].name().to_owned());
    let dot = support::seed_crosshair(&services, &env, "Dot");
    let dot = CrosshairRef::Library(dot.id().clone());
    previews.update(cx, |p, cx| p.request([builtin.clone(), dot.clone()], cx));
    drain(cx, &previews);
    let (Preview::Ready(bundled), Preview::Ready(decoded)) = (
        preview_of(cx, &previews, &builtin),
        preview_of(cx, &previews, &dot),
    ) else {
        panic!("both previews ready");
    };
    let (win, _) = cx
        .update(|cx| {
            gpui_kit::open_window(support::window_options(), cx, |_, cx| {
                cx.new(|_| Shown(vec![("bundled", bundled), ("decoded", decoded)]))
            })
        })
        .opened(cx)
        .unwrap();
    support::settle(cx, win);
    assert!(support::present(cx, win, "bundled"));
    assert!(support::present(cx, win, "decoded"));
}

#[gpui_kit::test]
fn a_panicking_decode_marks_only_itself_missing(cx: &mut TestAppContext) {
    let env = support::env();
    let (_, previews) = previews(cx, &env);
    let refs: Vec<CrosshairRef> = ["dot-00000001", "boom-00000002", "ring-00000003"]
        .into_iter()
        .map(|id| CrosshairRef::Library(CrosshairId::new(id)))
        .collect();
    let boom = refs[1].clone();
    // The middle crosshair panics as a corrupt VTF would inside the decoder.
    let decoder: Decoder = Arc::new(move |_: &Services, c: &CrosshairRef| {
        assert_ne!(c, &boom, "a corrupt VTF");
        RgbaImage::from_pixels(1, 1, vec![0, 0, 0, 255])
    });
    previews.update(cx, |p, _| p.set_decoder(decoder));
    previews.update(cx, |p, cx| p.request(refs.clone(), cx));
    drain(cx, &previews);
    assert!(matches!(
        preview_of(cx, &previews, &refs[0]),
        Preview::Ready(_)
    ));
    assert!(matches!(
        preview_of(cx, &previews, &refs[1]),
        Preview::Missing
    ));
    assert!(matches!(
        preview_of(cx, &previews, &refs[2]),
        Preview::Ready(_)
    ));
    assert_eq!(cx.update(|cx| previews.read(cx).decodes()), 3);
}

/// A clear `side` px crosshair with a two pixel thick cross whose arms span the middle 40 px.
fn clear_cross(side: u32) -> RgbaImage {
    let mut pixels = vec![0u8; (side * side * 4) as usize];
    let mid = side / 2;
    for t in mid - 20..mid + 20 {
        for k in mid - 1..=mid {
            for (x, y) in [(t, k), (k, t)] {
                let i = ((y * side + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    RgbaImage::from_pixels(side, side, pixels).unwrap()
}

fn size_of(preview: Preview) -> (i32, i32) {
    match preview {
        Preview::Ready(ImageSource::Render(image)) => {
            let size = image.size(0);
            (i32::from(size.width), i32::from(size.height))
        }
        _ => panic!("a decoded preview"),
    }
}

fn tile_of(
    cx: &mut TestAppContext,
    previews: &Entity<CrosshairPreviews>,
    crosshair: &CrosshairRef,
) -> Preview {
    cx.update(|cx| previews.read(cx).tile_preview(crosshair, cx))
}

#[gpui_kit::test]
fn a_large_clear_crosshair_tiles_cropped_and_previews_true_size(cx: &mut TestAppContext) {
    let env = support::env();
    let (_, previews) = previews(cx, &env);
    let big = CrosshairRef::Library(CrosshairId::new("big-00000001"));
    let small = CrosshairRef::Library(CrosshairId::new("small-00000002"));
    let wanted = big.clone();
    let decoder: Decoder = Arc::new(move |_: &Services, c: &CrosshairRef| {
        Some(clear_cross(if *c == wanted { 512 } else { 64 }))
    });
    previews.update(cx, |p, _| p.set_decoder(decoder));
    assert!(matches!(tile_of(cx, &previews, &big), Preview::Pending));
    previews.update(cx, |p, cx| p.request([big.clone(), small.clone()], cx));
    drain(cx, &previews);
    assert_eq!(size_of(preview_of(cx, &previews, &big)), (512, 512));
    assert_eq!(size_of(tile_of(cx, &previews, &big)), (64, 64));
    assert_eq!(size_of(preview_of(cx, &previews, &small)), (64, 64));
    assert_eq!(size_of(tile_of(cx, &previews, &small)), (64, 64));
}

#[gpui_kit::test]
fn tile_preview_matches_preview_for_builtins_and_missing(cx: &mut TestAppContext) {
    let env = support::env();
    let (services, previews) = previews(cx, &env);
    let builtin = CrosshairRef::Builtin(services.builtins.all()[0].name().to_owned());
    let gone = CrosshairRef::Library(CrosshairId::new("gone-1a2b3c4d"));
    previews.update(cx, |p, cx| p.request([builtin.clone(), gone.clone()], cx));
    drain(cx, &previews);
    // A 64 px builtin is never cropped below the tile floor, so its tile is its preview.
    match (
        tile_of(cx, &previews, &builtin),
        preview_of(cx, &previews, &builtin),
    ) {
        (Preview::Ready(ImageSource::Render(tile)), Preview::Ready(ImageSource::Render(full))) => {
            assert!(Arc::ptr_eq(&tile, &full))
        }
        _ => panic!("a decoded builtin"),
    }
    assert!(matches!(tile_of(cx, &previews, &gone), Preview::Missing));
}
