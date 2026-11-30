//! SPEC-0009-R17: PNG, JPEG, and WebP decoding never panics.
//!
//! Seeds are raw image bytes, not the selector-plus-payload layout of the
//! format-family targets. This target is not a SPEC-0008 format family, so
//! it declares no formats; the coverage test expects it by name.
// kind: ocr-image-decode
// formats:
#![no_main]

use seeky_extract::{ImageDecodeCaps, decode_image_file};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = decode_image_file(data, &ImageDecodeCaps::provisional());
});
