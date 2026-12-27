//! Bounded standalone image preview with EXIF orientation support (ADR-0078, ADR-0084).

use crate::ocr::image::{
    SupportedFormat, declared_size, decode_image_page, sniff_supported, to_image_format,
};
use crate::ocr::{ImageDecodeCaps, tiff};
use crate::preview::clamp_preview_dimensions;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType};
use seeky_core::{PREVIEW_MAX_PIXELS, PreviewPage};
use std::io::Cursor;
use std::path::Path;

/// Decode, orient (EXIF), and downscale one page of a standalone image file on
/// disk. Only a TIFF has more than one page; `page` is clamped to its pages.
///
/// Returns `None` on missing, oversized, unsupported, or malformed input without panicking.
#[must_use]
pub fn preview_image_file(
    path: &Path,
    page: u32,
    max_width: u32,
    max_pixels: u32,
    caps: &ImageDecodeCaps,
) -> Option<PreviewPage> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > caps.max_bytes {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    preview_image_bytes(&bytes, page, max_width, max_pixels, caps)
}

/// Decode, orient (EXIF), and downscale one page of a standalone image payload.
///
/// Enforces `caps` (byte ceiling and decoded pixel ceiling) and clamps output
/// to `max_width` and `max_pixels.min(PREVIEW_MAX_PIXELS)`.
#[must_use]
pub fn preview_image_bytes(
    bytes: &[u8],
    page: u32,
    max_width: u32,
    max_pixels: u32,
    caps: &ImageDecodeCaps,
) -> Option<PreviewPage> {
    if bytes.is_empty() || max_width == 0 || max_pixels == 0 || caps.max_pixels == 0 {
        return None;
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > caps.max_bytes {
        return None;
    }
    let format = sniff_supported(bytes)?;
    let (page, page_count, dynamic) = if format == SupportedFormat::Tiff {
        tiff_page(bytes, page, caps)?
    } else {
        (1, 1, single_page(bytes, format, caps)?)
    };

    let capped_pixels = max_pixels.min(PREVIEW_MAX_PIXELS);
    let (dst_w, dst_h) =
        clamp_preview_dimensions(dynamic.width(), dynamic.height(), max_width, capped_pixels)?;
    let resized = if dst_w != dynamic.width() || dst_h != dynamic.height() {
        dynamic.resize_exact(dst_w, dst_h, FilterType::Triangle)
    } else {
        dynamic
    };
    let rgb = resized.to_rgb8();
    let width = rgb.width();
    let height = rgb.height();
    let raw = rgb.into_raw();
    let expected = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(3)?;
    if width == 0 || height == 0 || raw.len() != expected {
        return None;
    }

    Some(PreviewPage {
        page,
        page_count,
        width,
        height,
        rgb: raw,
    })
}

/// The wanted page of a TIFF, turned as its directory says, with its number
/// and the number of pages.
fn tiff_page(bytes: &[u8], page: u32, caps: &ImageDecodeCaps) -> Option<(u32, u32, DynamicImage)> {
    let offsets: Vec<u64> = tiff::pages(&mut Cursor::new(bytes)).collect();
    let count = u32::try_from(offsets.len()).ok()?;
    let page = page.clamp(1, count.max(1));
    let document = decode_image_page(bytes, page, caps).ok()?;
    let rgb = image::RgbImage::from_raw(document.width, document.height, document.rgb)?;
    let mut dynamic = DynamicImage::ImageRgb8(rgb);
    let offset = *offsets.get(usize::try_from(page - 1).ok()?)?;
    if let Some(orientation) = tiff::orientation(bytes, offset).and_then(Orientation::from_exif) {
        dynamic.apply_orientation(orientation);
    }
    Some((page, count, dynamic))
}

/// The one picture of a file of another format, turned as its EXIF data says.
fn single_page(
    bytes: &[u8],
    format: SupportedFormat,
    caps: &ImageDecodeCaps,
) -> Option<DynamicImage> {
    if let Some((w, h)) = declared_size(format, bytes) {
        if w == 0 || h == 0 {
            return None;
        }
        if u64::from(w).saturating_mul(u64::from(h)) > u64::from(caps.max_pixels) {
            return None;
        }
    }

    let image_format = to_image_format(format);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image_format);
    let mut limits = Limits::default();
    let side = caps.max_pixels.max(1);
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(u64::from(caps.max_pixels).saturating_mul(4));
    reader.limits(limits);

    let mut decoder = reader.into_decoder().ok()?;
    // The pixel limit of the reader does not hold a decoder that is used by
    // hand, and only a PNG was checked above.
    let (w, h) = decoder.dimensions();
    if u64::from(w).saturating_mul(u64::from(h)) > u64::from(caps.max_pixels) {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut dynamic = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        dynamic.apply_orientation(orientation);
    }
    Some(dynamic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_rgb(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&[((x * 37) % 255) as u8, ((y * 53) % 255) as u8, 90]);
            }
        }
        let img = image::RgbImage::from_raw(width, height, rgb).expect("rgb");
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, format).expect("encode");
        cursor.into_inner()
    }

    /// Insert a minimal TIFF-backed APP1 EXIF Orientation = 6 (90° CW) segment
    /// right after the JPEG SOI (`FF D8`) marker.
    fn inject_jpeg_exif_orientation_6(jpeg: &[u8]) -> Vec<u8> {
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));
        // Little-endian TIFF header + 1 IFD0 entry (Tag 0x0112 Orientation, SHORT=3, count=1, value=6)
        #[rustfmt::skip]
        let exif_tiff: &[u8] = &[
            b'E', b'x', b'i', b'f', 0x00, 0x00,
            b'I', b'I', 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, // TIFF LE, IFD0 at offset 8
            0x01, 0x00,                                     // 1 directory entry
            0x12, 0x01,                                     // Tag 0x0112 (Orientation)
            0x03, 0x00,                                     // Type SHORT (3)
            0x01, 0x00, 0x00, 0x00,                         // Count 1
            0x06, 0x00, 0x00, 0x00,                         // Value 6 (Rotate 90 CW)
            0x00, 0x00, 0x00, 0x00,                         // Next IFD offset 0
        ];
        let seg_len = u16::try_from(exif_tiff.len() + 2).expect("len");
        let mut out = Vec::with_capacity(jpeg.len() + exif_tiff.len() + 4);
        out.extend_from_slice(&jpeg[..2]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(exif_tiff);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    // SPEC-0002-R65
    #[test]
    fn image_preview_uses_decode_caps_and_respects_exif_orientation() {
        let caps = ImageDecodeCaps::provisional();
        // Landscape 8x4 JPEG with EXIF Orientation 6 (90° CW) must decode as portrait 4x8.
        let raw_jpeg = encode_rgb(8, 4, image::ImageFormat::Jpeg);
        let oriented_jpeg = inject_jpeg_exif_orientation_6(&raw_jpeg);
        let page = preview_image_bytes(&oriented_jpeg, 1, 1000, PREVIEW_MAX_PIXELS, &caps)
            .expect("oriented jpeg preview");
        assert_eq!(page.page, 1);
        assert_eq!(page.page_count, 1);
        assert_eq!((page.width, page.height), (4, 8));

        // TIFF and BMP decode cleanly too (ADR-0078).
        for fmt in [image::ImageFormat::Tiff, image::ImageFormat::Bmp] {
            let bytes = encode_rgb(10, 6, fmt);
            let p =
                preview_image_bytes(&bytes, 1, 1000, PREVIEW_MAX_PIXELS, &caps).expect("decode");
            assert_eq!((p.width, p.height), (10, 6), "{fmt:?}");
        }

        // Downscales to max_width and respects decode caps.
        let wide = encode_rgb(20, 10, image::ImageFormat::Png);
        let scaled = preview_image_bytes(&wide, 1, 10, PREVIEW_MAX_PIXELS, &caps).expect("scaled");
        assert_eq!((scaled.width, scaled.height), (10, 5));

        let tight_pixels = ImageDecodeCaps {
            max_pixels: 50,
            max_bytes: caps.max_bytes,
        };
        assert!(preview_image_bytes(&wide, 1, 1000, PREVIEW_MAX_PIXELS, &tight_pixels).is_none());
        // A JPEG tells its size only to its decoder.
        let jpeg = encode_rgb(20, 10, image::ImageFormat::Jpeg);
        assert!(preview_image_bytes(&jpeg, 1, 1000, PREVIEW_MAX_PIXELS, &tight_pixels).is_none());

        let tight_bytes = ImageDecodeCaps {
            max_pixels: caps.max_pixels,
            max_bytes: 16,
        };
        assert!(preview_image_bytes(&wide, 1, 1000, PREVIEW_MAX_PIXELS, &tight_bytes).is_none());
    }

    // SPEC-0002-R65
    #[test]
    fn preview_page_never_panics_on_malformed_input() {
        let caps = ImageDecodeCaps::provisional();
        let samples: [&[u8]; 6] = [
            b"",
            b"not an image at all",
            b"\x89PNG\r\n\x1a\n",
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\xFF\xD8\xFF\xE1\x00\x04bad",
            b"II*\x00\xff\xff\xff\xff",
        ];
        for bytes in samples {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                preview_image_bytes(bytes, 1, 800, PREVIEW_MAX_PIXELS, &caps)
            }));
            assert!(result.is_ok(), "preview must not panic");
            assert!(result.expect("no panic").is_none());
        }
    }
}
