use std::path::PathBuf;

use gpui_kit::TestAppContext;
use tf2tools_app::picker::{
    PathPicker, PickKind, ScriptedPicker, case_blind_glob, file_name_for, file_types,
    with_extension,
};

#[gpui_kit::test]
async fn a_scripted_picker_hands_out_its_queue_then_nothing(cx: &mut TestAppContext) {
    let picker = ScriptedPicker::new([PathBuf::from("/a.zip"), PathBuf::from("/b.wav")]);
    let first = cx.update(|cx| picker.pick(PickKind::HudArchive, cx)).await;
    let second = cx.update(|cx| picker.pick(PickKind::SoundFile, cx)).await;
    let third = cx.update(|cx| picker.pick(PickKind::Tf2Folder, cx)).await;
    assert_eq!(first, Some(PathBuf::from("/a.zip")));
    assert_eq!(second, Some(PathBuf::from("/b.wav")));
    assert_eq!(third, None);
    assert_eq!(
        picker.asked(),
        vec![
            PickKind::HudArchive,
            PickKind::SoundFile,
            PickKind::Tf2Folder
        ]
    );
}

#[gpui_kit::test]
async fn a_scripted_save_shares_the_queue_and_records_kind_and_name(cx: &mut TestAppContext) {
    let picker = ScriptedPicker::new([PathBuf::from("/out/a.png"), PathBuf::from("/in/b.png")]);
    let saved = cx
        .update(|cx| picker.save_to(PickKind::ExportPng, "Zebra.png", cx))
        .await;
    let picked = cx.update(|cx| picker.pick(PickKind::MakerPng, cx)).await;
    let none = cx
        .update(|cx| picker.save_to(PickKind::ExportPng, "Yak.png", cx))
        .await;
    assert_eq!(saved, Some(PathBuf::from("/out/a.png")));
    assert_eq!(picked, Some(PathBuf::from("/in/b.png")));
    assert_eq!(none, None);
    assert_eq!(
        picker.asked(),
        vec![PickKind::ExportPng, PickKind::MakerPng, PickKind::ExportPng]
    );
    assert_eq!(picker.suggested(), vec!["Zebra.png", "Yak.png"]);
}

#[test]
fn file_names_keep_plain_characters_only() {
    assert_eq!(file_name_for("Zebra Dot", "png"), "Zebra Dot.png");
    assert_eq!(file_name_for("a/b\\c:d*e?", "png"), "a_b_c_d_e_.png");
    assert_eq!(
        file_name_for("Croix (rouge)-2_x", "png"),
        "Croix (rouge)-2_x.png"
    );
    assert_eq!(file_name_for("Zébra", "png"), "Zébra.png");
    assert_eq!(file_name_for("   ", "png"), "crosshair.png");
}

#[test]
fn file_names_never_use_a_name_windows_reserves() {
    for stem in ["CON", "prn", "Aux", "nul", "COM1", "com9", "LPT1", "lpt9"] {
        assert_eq!(file_name_for(stem, "png"), format!("{stem}_.png"), "{stem}");
    }
    // With an extension typed into the name, or spaces around it, the stem is still reserved.
    assert_eq!(file_name_for("con.txt", "png"), "con_txt.png");
    assert_eq!(file_name_for(" NUL ", "png"), "NUL_.png");
    assert_eq!(file_name_for("nul.", "png"), "nul_.png");
    // Only the exact device names are reserved.
    for plain in ["CONSOLE", "COM10", "LPT0", "Auxiliary", "nul2"] {
        assert_eq!(file_name_for(plain, "png"), format!("{plain}.png"));
    }
}

#[test]
fn file_names_never_end_in_a_dot_or_space() {
    assert_eq!(file_name_for("Zebra . ", "png"), "Zebra _.png");
    assert_eq!(file_name_for("Zebra...", "png"), "Zebra___.png");
}

#[test]
fn with_extension_adds_png_only_when_missing() {
    assert_eq!(
        with_extension(PathBuf::from("/t/a"), "png"),
        PathBuf::from("/t/a.png")
    );
    assert_eq!(
        with_extension(PathBuf::from("/t/a.PNG"), "png"),
        PathBuf::from("/t/a.PNG")
    );
    assert_eq!(
        with_extension(PathBuf::from("/t/a.txt"), "png"),
        PathBuf::from("/t/a.txt.png")
    );
}

// Each open dialog lists the page's own types first and "All files" last; folder and save
// dialogs list none.
#[test]
fn each_open_dialog_offers_its_own_types_then_all_files() {
    let cases: [(PickKind, &[&str]); 8] = [
        (PickKind::HudArchive, &["zip", "7z", "rar", "vpk"]),
        (PickKind::SoundFile, &["wav", "vpk"]),
        (PickKind::CrosshairImage, &["png", "vtf"]),
        (PickKind::MakerPng, &["png"]),
        (PickKind::FontFile, &["ttf", "otf"]),
        (PickKind::Recipe, &["json"]),
        (PickKind::Backdrop, &["png", "jpg", "jpeg", "webp"]),
        (PickKind::HudPicture, &["png", "jpg", "jpeg"]),
    ];
    for (kind, own) in cases {
        let types = file_types(kind);
        assert_eq!(types.len(), 2, "{kind:?}: {types:?}");
        assert_eq!(types[0].extensions, own, "{kind:?}");
        assert!(!types[0].label.is_empty(), "{kind:?}");
        assert_eq!(types[1].label.as_ref(), "All files", "{kind:?}");
        assert!(types[1].extensions.is_empty(), "{kind:?}");
    }
    for kind in [
        PickKind::Tf2Folder,
        PickKind::ExportPng,
        PickKind::RecipeExport,
        PickKind::LogZip,
        PickKind::Demo,
    ] {
        assert!(file_types(kind).is_empty(), "{kind:?}");
    }
}

// The XDG portal matches globs case by case, so `IMAGE.PNG` must still show under PNG.
#[test]
fn a_case_blind_glob_matches_either_case_of_each_letter() {
    assert_eq!(case_blind_glob("zip"), "*.[zZ][iI][pP]");
    assert_eq!(case_blind_glob("7z"), "*.7[zZ]");
}

// A demo is saved where TF2 keeps its own: tf/demos, else the game's tf folder, else the
// player's Downloads, and the home folder only when none of those exist.
#[test]
fn the_demo_save_dialog_starts_in_the_games_demos_folder() {
    use tf2tools_app::picker::demo_save_dir;
    let root = tempfile::tempdir().unwrap();
    let (tf, downloads, home) = (
        root.path().join("tf"),
        root.path().join("Downloads"),
        root.path().join("home"),
    );
    assert_eq!(demo_save_dir(Some(&tf), Some(&downloads), &home), home);
    std::fs::create_dir_all(&downloads).unwrap();
    assert_eq!(demo_save_dir(Some(&tf), Some(&downloads), &home), downloads);
    assert_eq!(demo_save_dir(None, Some(&downloads), &home), downloads);
    std::fs::create_dir_all(&tf).unwrap();
    assert_eq!(demo_save_dir(Some(&tf), Some(&downloads), &home), tf);
    std::fs::create_dir_all(tf.join("demos")).unwrap();
    assert_eq!(
        demo_save_dir(Some(&tf), Some(&downloads), &home),
        tf.join("demos")
    );
}
