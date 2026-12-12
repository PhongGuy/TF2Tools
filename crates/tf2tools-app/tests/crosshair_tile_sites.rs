//! Pins which call sites draw the cropped tile image and which keep the true-size preview.

use std::fs;
use std::path::Path;

fn source(relative: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)).unwrap()
}

// Swatches, picker rows and tiles, loadout cells and weapon rows are small, so a large
// clear crosshair must reach them cropped rather than as a speck.
#[test]
fn small_crosshair_sites_draw_the_tile_image() {
    for file in [
        "src/widgets/crosshair_picker.rs",
        "src/widgets/loadout_board.rs",
        "src/widgets/weapon_assigner.rs",
    ] {
        let text = source(file);
        assert!(
            !text.contains(".preview("),
            "{file} draws a true-size preview"
        );
        assert!(
            text.contains(".tile_preview("),
            "{file} draws no tile image"
        );
    }
}

// The Crosshairs page's big preview shows the crosshair at its in-game size, uncropped.
#[test]
fn the_big_preview_keeps_the_true_size_image() {
    assert!(source("src/pages/crosshairs.rs").contains(".read(cx).preview(selected, cx)"));
}
