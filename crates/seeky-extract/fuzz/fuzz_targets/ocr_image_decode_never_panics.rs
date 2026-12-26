//! SPEC-0009-R17 and R39: decoding an image file never panics, also the later
//! pages of a TIFF.
//!
//! Seeds are raw image bytes, not the selector-plus-payload layout of the
//! format-family targets. This target is not a SPEC-0008 format family, so
//! it declares no formats; the coverage test expects it by name.
// kind: ocr-image-decode
// formats:
#![no_main]

use seeky_extract::{ImageDecodeCaps, decode_image_file, decode_image_for_recognition};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let caps = ImageDecodeCaps::provisional();
    let _ = decode_image_file(data, &caps);
    for page in 2..=3 {
        let _ = decode_image_for_recognition(data, page, &caps, caps.max_pixels);
    }
});
