//! Bounded PNG, JPEG, WebP, TIFF, and BMP decoding for OCR (SPEC-0009-R17, R38).
//!
//! An image file is a single-page document whose page number is 1. Decoding
//! refuses anything past the configured pixel and byte caps with a typed
//! error and does not panic on malformed bytes. Channel normalization stays
//! with the OCR session: the buffer returned here is RGB8.

use crate::preview::clamp_preview_dimensions;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;

/// Configured decode caps (SPEC-0009-R17, §4.5).
///
/// The pixel cap's provisional value is the spec's. The byte cap is not given
/// a number there; the provisional default matches the vision decoder's
/// existing encoded-byte ceiling so the two image paths refuse the same bombs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageDecodeCaps {
    /// Maximum `width * height` of a decoded page.
    pub max_pixels: u32,
    /// Maximum encoded payload, in bytes, checked before the decoder runs.
    pub max_bytes: u64,
}

impl ImageDecodeCaps {
    /// `ocr.max_pixels_per_page` (provisional).
    pub const PROVISIONAL_MAX_PIXELS: u32 = 16_777_216;
    /// Provisional encoded-byte ceiling, aligned with the vision decoder.
    pub const PROVISIONAL_MAX_BYTES: u64 = 67_108_864;

    /// The provisional caps. Callers override either field from configuration.
    #[must_use]
    pub const fn provisional() -> Self {
        Self {
            max_pixels: Self::PROVISIONAL_MAX_PIXELS,
            max_bytes: Self::PROVISIONAL_MAX_BYTES,
        }
    }
}

/// A decoded image file: one page, numbered 1 (SPEC-0009-R17).
#[derive(Clone, Eq, PartialEq)]
pub struct ImageDocument {
    /// One-based page number. Always 1.
    pub page: u32,
    /// Page count. Always 1.
    pub page_count: u32,
    /// Decoded width in pixels.
    pub width: u32,
    /// Decoded height in pixels.
    pub height: u32,
    /// RGB8 bytes, length `width * height * 3`. Not logged.
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for ImageDocument {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ImageDocument")
            .field("page", &self.page)
            .field("page_count", &self.page_count)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgb.len())
            .finish()
    }
}

/// Typed decode failure (SPEC-0009-R17). No path and no pixel bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageDecodeError {
    /// The bytes are a known image container this decoder does not accept.
    UnsupportedImage,
    /// The encoded size or the decoded pixel count is over the cap.
    ImageTooLarge,
    /// The bytes are empty, truncated, or not a decodable image.
    DecodeFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SupportedFormat {
    Png,
    Jpeg,
    Webp,
    Tiff,
    Bmp,
}

/// Inspect one image file's header dimensions without allocating the pixel
/// buffer (SPEC-0008-R33, ADR-0078).
///
/// Refuses oversized files, unrecognized/unsupported containers, and bombs.
pub fn probe_image_dimensions(
    path: &Path,
    caps: &ImageDecodeCaps,
) -> Result<(u32, u32), ImageDecodeError> {
    let metadata = std::fs::metadata(path).map_err(|_| ImageDecodeError::DecodeFailed)?;
    let len = metadata.len();
    if len == 0 {
        return Err(ImageDecodeError::DecodeFailed);
    }
    if len > caps.max_bytes || caps.max_pixels == 0 {
        return Err(ImageDecodeError::ImageTooLarge);
    }
    let mut file = std::fs::File::open(path).map_err(|_| ImageDecodeError::DecodeFailed)?;
    let mut header = [0u8; 32];
    let read = file
        .read(&mut header)
        .map_err(|_| ImageDecodeError::DecodeFailed)?;
    let header = &header[..read];
    let Some(format) = sniff_supported(header) else {
        return Err(if sniff_unsupported(header) {
            ImageDecodeError::UnsupportedImage
        } else {
            ImageDecodeError::DecodeFailed
        });
    };
    if let Some((width, height)) = declared_size(format, header) {
        if width == 0 || height == 0 {
            return Err(ImageDecodeError::DecodeFailed);
        }
        if exceeds_pixel_cap(width, height, caps.max_pixels) {
            return Err(ImageDecodeError::ImageTooLarge);
        }
        return Ok((width, height));
    }
    let file = std::fs::File::open(path).map_err(|_| ImageDecodeError::DecodeFailed)?;
    let mut reader = image::ImageReader::with_format(BufReader::new(file), to_image_format(format));
    let mut limits = image::Limits::default();
    let side = caps.max_pixels.max(1);
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(u64::from(caps.max_pixels).saturating_mul(4));
    reader.limits(limits);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| map_decode_error(&error))?;
    if width == 0 || height == 0 {
        return Err(ImageDecodeError::DecodeFailed);
    }
    if exceeds_pixel_cap(width, height, caps.max_pixels) {
        return Err(ImageDecodeError::ImageTooLarge);
    }
    Ok((width, height))
}

/// Decode one image file into a single page numbered 1.
///
/// Malformed input returns [`ImageDecodeError`] and does not panic.
pub fn decode_image_file(
    bytes: &[u8],
    caps: &ImageDecodeCaps,
) -> Result<ImageDocument, ImageDecodeError> {
    if bytes.is_empty() {
        return Err(ImageDecodeError::DecodeFailed);
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > caps.max_bytes || caps.max_pixels == 0 {
        return Err(ImageDecodeError::ImageTooLarge);
    }
    let Some(format) = sniff_supported(bytes) else {
        return Err(if sniff_unsupported(bytes) {
            ImageDecodeError::UnsupportedImage
        } else {
            ImageDecodeError::DecodeFailed
        });
    };
    if let Some((width, height)) = declared_size(format, bytes) {
        if width == 0 || height == 0 {
            return Err(ImageDecodeError::DecodeFailed);
        }
        if exceeds_pixel_cap(width, height, caps.max_pixels) {
            return Err(ImageDecodeError::ImageTooLarge);
        }
    }
    let (width, height, rgb) = decode_rgb(bytes, format, caps)?;
    if width == 0 || height == 0 || exceeds_pixel_cap(width, height, caps.max_pixels) {
        return Err(if width == 0 || height == 0 {
            ImageDecodeError::DecodeFailed
        } else {
            ImageDecodeError::ImageTooLarge
        });
    }
    let expected = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(3);
    if u64::try_from(rgb.len()).unwrap_or(u64::MAX) != expected {
        return Err(ImageDecodeError::DecodeFailed);
    }
    Ok(ImageDocument {
        page: 1,
        page_count: 1,
        width,
        height,
        rgb,
    })
}

/// Decode one image file for recognition (SPEC-0009-R17, ADR-0107).
///
/// `caps.max_pixels` is what the recognizer gets. A picture with more pixels,
/// and at most `max_decoded_pixels`, is decoded whole and reduced with the
/// same proportions.
pub fn decode_image_for_recognition(
    bytes: &[u8],
    caps: &ImageDecodeCaps,
    max_decoded_pixels: u32,
) -> Result<ImageDocument, ImageDecodeError> {
    let decode = ImageDecodeCaps {
        max_pixels: max_decoded_pixels.max(caps.max_pixels),
        ..*caps
    };
    let whole = decode_image_file(bytes, &decode)?;
    if !exceeds_pixel_cap(whole.width, whole.height, caps.max_pixels) {
        return Ok(whole);
    }
    let (width, height) =
        clamp_preview_dimensions(whole.width, whole.height, whole.width, caps.max_pixels)
            .ok_or(ImageDecodeError::ImageTooLarge)?;
    let source = image::RgbImage::from_raw(whole.width, whole.height, whole.rgb)
        .ok_or(ImageDecodeError::DecodeFailed)?;
    // Area averaging, and no buffer besides the result.
    let rgb = image::imageops::thumbnail(&source, width, height).into_raw();
    Ok(ImageDocument {
        width,
        height,
        rgb,
        ..whole
    })
}

fn exceeds_pixel_cap(width: u32, height: u32, cap: u32) -> bool {
    match u64::from(width).checked_mul(u64::from(height)) {
        Some(pixels) => pixels > u64::from(cap),
        None => true,
    }
}

pub(crate) fn sniff_supported(bytes: &[u8]) -> Option<SupportedFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(SupportedFormat::Png);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(SupportedFormat::Webp);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(SupportedFormat::Jpeg);
    }
    if bytes.starts_with(b"II*\x00") || bytes.starts_with(b"MM\x00*") {
        return Some(SupportedFormat::Tiff);
    }
    if bytes.starts_with(b"BM") {
        return Some(SupportedFormat::Bmp);
    }
    None
}

fn sniff_unsupported(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[4..8] == b"ftyp")
        || bytes.starts_with(&[0x00, 0x00, 0x01, 0x00])
}

/// PNG stores its pixel size in IHDR, before the decoder allocates.
pub(crate) fn declared_size(format: SupportedFormat, bytes: &[u8]) -> Option<(u32, u32)> {
    if format != SupportedFormat::Png || bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = read_u32_be(bytes, 16)?;
    let height = read_u32_be(bytes, 20)?;
    Some((width, height))
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    let mut buf = [0u8; 4];
    buf.copy_from_slice(slice);
    Some(u32::from_be_bytes(buf))
}

pub(crate) const fn to_image_format(format: SupportedFormat) -> image::ImageFormat {
    match format {
        SupportedFormat::Png => image::ImageFormat::Png,
        SupportedFormat::Jpeg => image::ImageFormat::Jpeg,
        SupportedFormat::Webp => image::ImageFormat::WebP,
        SupportedFormat::Tiff => image::ImageFormat::Tiff,
        SupportedFormat::Bmp => image::ImageFormat::Bmp,
    }
}

fn decode_rgb(
    bytes: &[u8],
    format: SupportedFormat,
    caps: &ImageDecodeCaps,
) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let image_format = to_image_format(format);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image_format);
    let mut limits = image::Limits::default();
    let side = caps.max_pixels.max(1);
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(u64::from(caps.max_pixels).saturating_mul(4));
    reader.limits(limits);
    let decoded = reader.decode().map_err(|error| map_decode_error(&error))?;
    let rgb = decoded.into_rgb8();
    Ok((rgb.width(), rgb.height(), rgb.into_raw()))
}

fn map_decode_error(error: &image::ImageError) -> ImageDecodeError {
    match error {
        image::ImageError::Limits(_) => ImageDecodeError::ImageTooLarge,
        _ => ImageDecodeError::DecodeFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut rgb = Vec::new();
        let count = usize::try_from(width.saturating_mul(height)).unwrap_or(0);
        for _ in 0..count {
            rgb.extend_from_slice(&[20, 40, 60]);
        }
        let image = image::RgbImage::from_raw(width, height, rgb).expect("rgb buffer");
        let mut cursor = Cursor::new(Vec::new());
        image.write_to(&mut cursor, format).expect("encode");
        cursor.into_inner()
    }

    fn png_ihdr(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes
    }

    // SPEC-0009-R17: an image file is page 1 of a one-page document.
    #[test]
    fn image_file_is_page_one() {
        let caps = ImageDecodeCaps::provisional();
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::WebP,
        ] {
            let bytes = encode(2, 2, format);
            let document = decode_image_file(&bytes, &caps).expect("decode");
            assert_eq!(document.page, 1, "{format:?}");
            assert_eq!(document.page_count, 1, "{format:?}");
            assert_eq!((document.width, document.height), (2, 2), "{format:?}");
            assert_eq!(document.rgb.len(), 12, "{format:?}");
        }
    }

    // SPEC-0009-R17: the pixel cap refuses a decoded image and a declared bomb
    // before a huge allocation. The byte cap is the same typed failure.
    #[test]
    fn oversized_image_is_refused_by_pixel_cap() {
        let png = encode(2, 2, image::ImageFormat::Png);
        let tiny = ImageDecodeCaps {
            max_pixels: 1,
            max_bytes: ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
        };
        assert_eq!(
            decode_image_file(&png, &tiny),
            Err(ImageDecodeError::ImageTooLarge)
        );

        let bomb = png_ihdr(100_000, 100_000);
        assert_eq!(
            decode_image_file(&bomb, &ImageDecodeCaps::provisional()),
            Err(ImageDecodeError::ImageTooLarge)
        );

        let capped_bytes = ImageDecodeCaps {
            max_pixels: ImageDecodeCaps::PROVISIONAL_MAX_PIXELS,
            max_bytes: 8,
        };
        assert_eq!(
            decode_image_file(&png, &capped_bytes),
            Err(ImageDecodeError::ImageTooLarge)
        );
    }

    // SPEC-0009-R17, ADR-0107
    #[test]
    fn a_large_picture_is_reduced_not_refused() {
        let caps = ImageDecodeCaps {
            max_pixels: 100,
            max_bytes: ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
        };
        // Black on the left, white on the right.
        let halves = |width: u32, height: u32| {
            let image = image::RgbImage::from_fn(width, height, |x, _| {
                image::Rgb(if x < width / 2 { [0; 3] } else { [255; 3] })
            });
            let mut cursor = Cursor::new(Vec::new());
            image
                .write_to(&mut cursor, image::ImageFormat::Png)
                .expect("encode");
            cursor.into_inner()
        };

        let reduced = decode_image_for_recognition(&halves(40, 20), &caps, 1_000).expect("reduced");
        assert_eq!((reduced.width, reduced.height), (14, 7), "the proportions");
        assert_eq!(reduced.rgb.len(), 14 * 7 * 3);
        assert_eq!(&reduced.rgb[..3], &[0; 3]);
        assert_eq!(&reduced.rgb[13 * 3..14 * 3], &[255; 3]);

        // A picture within the limit is what it always was.
        let small = halves(10, 8);
        assert_eq!(
            decode_image_for_recognition(&small, &caps, 1_000),
            decode_image_file(&small, &caps)
        );
        assert_eq!(
            decode_image_for_recognition(&halves(50, 40), &caps, 1_000),
            Err(ImageDecodeError::ImageTooLarge)
        );
        // The other callers refuse as before.
        assert_eq!(
            decode_image_file(&halves(40, 20), &caps),
            Err(ImageDecodeError::ImageTooLarge)
        );
    }

    // SPEC-0009-R38 (ADR-0078): TIFF and BMP decode as page 1 of a one-page document.
    #[test]
    fn tiff_and_bmp_decode_as_page_one() {
        let caps = ImageDecodeCaps::provisional();
        for format in [image::ImageFormat::Tiff, image::ImageFormat::Bmp] {
            let bytes = encode(4, 3, format);
            let document = decode_image_file(&bytes, &caps).expect("decode");
            assert_eq!(document.page, 1, "{format:?}");
            assert_eq!(document.page_count, 1, "{format:?}");
            assert_eq!((document.width, document.height), (4, 3), "{format:?}");
            assert_eq!(document.rgb.len(), 36, "{format:?}");
        }
    }

    // SPEC-0009-R17: a container this decoder does not accept is typed.
    #[test]
    fn unsupported_image_format_is_typed() {
        let caps = ImageDecodeCaps::provisional();
        for bytes in [
            b"GIF89a\x01\x00".as_slice(),
            b"\x00\x00\x00\x1cftypavif".as_slice(),
            b"\x00\x00\x00\x18ftypheic".as_slice(),
        ] {
            assert_eq!(
                decode_image_file(bytes, &caps),
                Err(ImageDecodeError::UnsupportedImage)
            );
        }
    }

    // SPEC-0009-R17: malformed and truncated images are typed, never a panic.
    #[test]
    fn malformed_image_inputs_are_typed_and_do_not_panic() {
        let caps = ImageDecodeCaps::provisional();
        let samples: [&[u8]; 5] = [
            b"",
            b"\x89PNG\r\n\x1a\n",
            b"\x89PNG\r\n\x1a\nnot-a-png",
            b"\xFF\xD8",
            b"RIFF\x00\x00\x00\x00WEBP",
        ];
        for bytes in samples {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                decode_image_file(bytes, &caps)
            }));
            let error = outcome.expect("decoder panicked").expect_err("rejected");
            assert!(
                matches!(
                    error,
                    ImageDecodeError::DecodeFailed | ImageDecodeError::ImageTooLarge
                ),
                "{error:?}"
            );
        }
    }
}
