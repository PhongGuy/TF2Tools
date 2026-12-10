//! A VTF whose header claims more than VTF_MAX_PIXELS is refused before any pixel work.

use tf2tools_core::{RgbaImage, VTF_MAX_PIXELS, VtfError, decode_vtf, rgba_to_vtf};

/// A real 2x2 VTF with its header's width and height rewritten and its pixel data cut off.
fn forged(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = rgba_to_vtf(&RgbaImage::from_pixels(2, 2, vec![255; 16]).unwrap()).unwrap();
    bytes[16..18].copy_from_slice(&width.to_le_bytes());
    bytes[18..20].copy_from_slice(&height.to_le_bytes());
    bytes.truncate(80);
    bytes
}

#[test]
fn a_header_over_the_pixel_limit_is_refused_by_size() {
    assert_eq!(VTF_MAX_PIXELS, 4096 * 4096);
    let err = decode_vtf(&forged(65535, 65535)).unwrap_err();
    assert!(
        matches!(
            err,
            VtfError::TooLarge {
                width: 65535,
                height: 65535
            }
        ),
        "{err:?}"
    );
    let wide = decode_vtf(&forged(8192, 2049)).unwrap_err();
    assert!(
        matches!(
            wide,
            VtfError::TooLarge {
                width: 8192,
                height: 2049
            }
        ),
        "{wide:?}"
    );
}

#[test]
fn a_header_at_the_limit_is_not_refused_by_size() {
    // 8192x2048 is exactly the cap, so it reaches the parser, which finds no pixel data.
    let err = decode_vtf(&forged(8192, 2048)).unwrap_err();
    assert!(matches!(err, VtfError::Malformed { .. }), "{err:?}");
    let line = RgbaImage::from_pixels(1024, 1, vec![7; 1024 * 4]).unwrap();
    let decoded = decode_vtf(&rgba_to_vtf(&line).unwrap()).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (1024, 1));
}
