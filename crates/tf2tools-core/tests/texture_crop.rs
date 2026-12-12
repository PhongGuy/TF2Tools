//! Cropping a large, mostly clear crosshair down to what it draws.

use tf2tools_core::{RgbaImage, crop_to_visible};

fn clear(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_pixels(w, h, vec![0; (w * h * 4) as usize]).unwrap()
}

fn set(image: &mut RgbaImage, x: u32, y: u32, alpha: u8) {
    let i = ((y * image.width() + x) * 4) as usize;
    image.pixels_mut()[i..i + 4].copy_from_slice(&[255, 255, 255, alpha]);
}

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.pixels()[((y * image.width() + x) * 4 + 3) as usize]
}

/// A clear 512 px image with an opaque cross two pixels thick (rows and columns 255 and 256)
/// whose arms run from `lo` to `hi` inclusive.
fn cross_512(lo: u32, hi: u32) -> RgbaImage {
    let mut image = clear(512, 512);
    for t in lo..=hi {
        for k in 255..=256 {
            set(&mut image, t, k, 255);
            set(&mut image, k, t, 255);
        }
    }
    image
}

fn solid(image: &RgbaImage) -> usize {
    image.pixels().chunks(4).filter(|p| p[3] == 255).count()
}

fn visible(image: &RgbaImage) -> usize {
    image.pixels().chunks(4).filter(|p| p[3] > 0).count()
}

#[test]
fn a_small_cross_in_a_large_texture_crops_to_the_floor_centred() {
    let image = cross_512(236, 275);
    let crop = crop_to_visible(&image, 64);
    assert_eq!((crop.width(), crop.height()), (64, 64));
    // The crop starts at (512 - 64) / 2 = 224 on both axes.
    assert_eq!(alpha(&crop, 12, 31), 255);
    assert_eq!(alpha(&crop, 51, 32), 255);
    assert_eq!(alpha(&crop, 31, 12), 255);
    assert_eq!(alpha(&crop, 32, 51), 255);
    assert_eq!(alpha(&crop, 0, 0), 0);
    assert_eq!(solid(&crop), solid(&image));
}

#[test]
fn a_wider_cross_gets_its_margin() {
    // Arms 206..=305: e = |2*206+1-512| = 99, side = ceil(99*1.1/2)*2 + 4 = 114.
    let image = cross_512(206, 305);
    let crop = crop_to_visible(&image, 64);
    assert_eq!((crop.width(), crop.height()), (114, 114));
    // The crop starts at (512 - 114) / 2 = 199.
    assert_eq!(alpha(&crop, 7, 56), 255);
    assert_eq!(alpha(&crop, 106, 57), 255);
    assert_eq!(alpha(&crop, 56, 7), 255);
    assert_eq!(alpha(&crop, 57, 106), 255);
    assert_eq!(solid(&crop), solid(&image));
}

#[test]
fn images_at_or_under_the_floor_come_back_identical() {
    for side in [64, 32] {
        let mut image = clear(side, side);
        set(&mut image, side / 2, side / 2, 255);
        set(&mut image, 1, 0, 200);
        assert_eq!(crop_to_visible(&image, 64), image, "{side} px");
    }
}

#[test]
fn a_fully_clear_image_comes_back_unchanged() {
    let image = clear(512, 512);
    assert_eq!(crop_to_visible(&image, 64), image);
}

#[test]
fn faint_corner_noise_does_not_widen_the_crop() {
    let mut image = cross_512(236, 275);
    for (x, y) in [(0, 0), (511, 0), (0, 511), (511, 511)] {
        set(&mut image, x, y, 16);
    }
    let crop = crop_to_visible(&image, 64);
    assert_eq!((crop.width(), crop.height()), (64, 64));
}

#[test]
fn alpha_32_counts_as_visible() {
    let mut image = cross_512(236, 275);
    set(&mut image, 0, 0, 32);
    // The corner reaches the edge, so nothing is cut.
    assert_eq!(crop_to_visible(&image, 64), image);
}

#[test]
fn an_off_centre_dot_keeps_the_image_centre() {
    // 511x300, dot at (355, 149): e = max(|711-511|, |299-300|) = 200, side = 224.
    let mut wide = clear(511, 300);
    set(&mut wide, 355, 149, 255);
    let crop = crop_to_visible(&wide, 64);
    assert_eq!((crop.width(), crop.height()), (224, 224));
    // Offsets floor((511-224)/2) = 143 and (300-224)/2 = 38.
    assert_eq!(alpha(&crop, 212, 111), 255);
    assert_eq!(visible(&crop), 1);

    // 511x100: the square is taller than the image, so it pads with clear rows above.
    let mut short = clear(511, 100);
    set(&mut short, 355, 50, 255);
    let crop = crop_to_visible(&short, 64);
    assert_eq!((crop.width(), crop.height()), (224, 224));
    // Vertical offset floor((100-224)/2) = -62.
    assert_eq!(alpha(&crop, 212, 112), 255);
    assert_eq!(visible(&crop), 1);
}

#[test]
fn a_non_square_image_with_nothing_to_cut_keeps_its_shape() {
    let mut image = clear(300, 40);
    set(&mut image, 290, 20, 255);
    assert_eq!(crop_to_visible(&image, 64), image);
}
