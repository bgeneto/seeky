//! Bounded PNG, JPEG, WebP, TIFF, and BMP decoding for OCR (SPEC-0009-R17, R38).
//!
//! An image file is a single-page document whose page number is 1; a TIFF has
//! the pages of its chain of directories (SPEC-0009-R39). Decoding refuses
//! anything past the configured pixel and byte caps with a typed error and does
//! not panic on malformed bytes. Channel normalization stays with the OCR
//! session: the buffer returned here is RGB8.

use super::tiff;
use crate::preview::clamp_preview_dimensions;
use crate::read::system_error;
use image::ImageDecoder;
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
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

/// One decoded page of an image file (SPEC-0009-R17, R39).
#[derive(Clone, Eq, PartialEq)]
pub struct ImageDocument {
    /// One-based page number.
    pub page: u32,
    /// Pages of the file; more than 1 only for a TIFF.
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
    /// The system could not read the file, so its bytes are not known.
    Unreadable(std::io::ErrorKind),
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
    // Not a `From`: with a second source of this error, `?` could no longer
    // tell the type of a result that never fails, as in the TIFF reader.
    let unreadable = |error: std::io::Error| ImageDecodeError::Unreadable(error.kind());
    let len = std::fs::metadata(path).map_err(unreadable)?.len();
    if len == 0 {
        return Err(ImageDecodeError::DecodeFailed);
    }
    if len > caps.max_bytes || caps.max_pixels == 0 {
        return Err(ImageDecodeError::ImageTooLarge);
    }
    let mut header = [0u8; 32];
    let read = std::fs::File::open(path)
        .and_then(|mut file| file.read(&mut header))
        .map_err(unreadable)?;
    let header = &header[..read];
    let Some(format) = sniff_supported(header) else {
        return Err(if sniff_unsupported(header) {
            ImageDecodeError::UnsupportedImage
        } else {
            ImageDecodeError::DecodeFailed
        });
    };
    if format == SupportedFormat::Tiff {
        let file = std::fs::File::open(path).map_err(unreadable)?;
        return probe_tiff(&mut BufReader::new(file), caps);
    }
    if let Some((width, height)) = declared_size(format, header) {
        if width == 0 || height == 0 {
            return Err(ImageDecodeError::DecodeFailed);
        }
        if exceeds_pixel_cap(width, height, caps.max_pixels) {
            return Err(ImageDecodeError::ImageTooLarge);
        }
        return Ok((width, height));
    }
    let file = BufReader::new(std::fs::File::open(path).map_err(unreadable)?);
    let mut reader = image::ImageReader::with_format(file, to_image_format(format));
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

/// The size of the largest page of a TIFF that the pixel cap allows, from the
/// directories alone: a small first page says nothing about the others.
fn probe_tiff(
    reader: &mut BufReader<std::fs::File>,
    caps: &ImageDecodeCaps,
) -> Result<(u32, u32), ImageDecodeError> {
    let offsets: Vec<u64> = tiff::pages(reader).collect();
    let mut largest: Option<(u32, u32)> = None;
    let mut too_large = false;
    let area = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
    for offset in offsets {
        let Some(size) = tiff::page_size(reader, offset).filter(|size| area(*size) > 0) else {
            continue;
        };
        if exceeds_pixel_cap(size.0, size.1, caps.max_pixels) {
            too_large = true;
        } else if largest.is_none_or(|largest| area(size) > area(largest)) {
            largest = Some(size);
        }
    }
    largest.ok_or(if too_large {
        ImageDecodeError::ImageTooLarge
    } else {
        ImageDecodeError::DecodeFailed
    })
}

/// How many pages an image file has, without decoding a pixel: the pages of a
/// TIFF, else 1. A file that cannot be read has one page, which then fails.
#[must_use]
pub fn image_page_count(path: &Path, max_bytes: u64) -> u32 {
    let count = || {
        let mut file = std::fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() > max_bytes {
            return None;
        }
        let mut header = [0u8; 4];
        file.read_exact(&mut header).ok()?;
        if sniff_supported(&header) != Some(SupportedFormat::Tiff) {
            return None;
        }
        u32::try_from(tiff::pages(&mut BufReader::new(file)).count()).ok()
    };
    count().unwrap_or(1).max(1)
}

/// [`image_page_count`] of a file whose bytes were read.
#[must_use]
pub fn image_page_count_of(bytes: &[u8]) -> u32 {
    if sniff_supported(bytes) != Some(SupportedFormat::Tiff) {
        return 1;
    }
    u32::try_from(tiff::pages(&mut Cursor::new(bytes)).count())
        .unwrap_or(1)
        .max(1)
}

/// Decode the first page of one image file.
///
/// Malformed input returns [`ImageDecodeError`] and does not panic.
pub fn decode_image_file(
    bytes: &[u8],
    caps: &ImageDecodeCaps,
) -> Result<ImageDocument, ImageDecodeError> {
    decode_image_page(bytes, 1, caps)
}

/// Decode page `page`, counted from 1, of one image file.
pub(crate) fn decode_image_page(
    bytes: &[u8],
    page: u32,
    caps: &ImageDecodeCaps,
) -> Result<ImageDocument, ImageDecodeError> {
    decode_page_within(bytes, page, caps, None)
}

fn decode_page_within(
    bytes: &[u8],
    page: u32,
    caps: &ImageDecodeCaps,
    limit: Option<MemoryLimit>,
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
    let index = page
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .ok_or(ImageDecodeError::DecodeFailed)?;
    let (page_count, (width, height, rgb)) = if format == SupportedFormat::Tiff {
        let offsets: Vec<u64> = tiff::pages(&mut Cursor::new(bytes)).collect();
        let offset = *offsets.get(index).ok_or(ImageDecodeError::DecodeFailed)?;
        let count = u32::try_from(offsets.len()).map_err(|_| ImageDecodeError::DecodeFailed)?;
        (count, tiff::decode_page(bytes, offset, caps, limit)?)
    } else {
        if index != 0 {
            return Err(ImageDecodeError::DecodeFailed);
        }
        let reader = Cursor::new(bytes);
        (1, decode_rgb(reader, to_image_format(format), caps, limit)?)
    };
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
        page,
        page_count,
        width,
        height,
        rgb,
    })
}

/// Decode one page of an image file for recognition (SPEC-0009-R17, ADR-0107).
///
/// `caps.max_pixels` is what the recognizer gets. A picture with more pixels,
/// and at most `max_decoded_pixels`, is decoded whole and reduced with the
/// same proportions, when decoding it takes at most 200 MB.
pub fn decode_image_for_recognition(
    bytes: &[u8],
    page: u32,
    caps: &ImageDecodeCaps,
    max_decoded_pixels: u32,
) -> Result<ImageDocument, ImageDecodeError> {
    recognition_within(bytes, page, caps, max_decoded_pixels, MAX_DECODE_BYTES)
}

fn recognition_within(
    bytes: &[u8],
    page: u32,
    caps: &ImageDecodeCaps,
    max_decoded_pixels: u32,
    max_decode_bytes: u64,
) -> Result<ImageDocument, ImageDecodeError> {
    let limit = MemoryLimit {
        recognizer_pixels: caps.max_pixels,
        max_bytes: max_decode_bytes,
        coefficient_bytes: progressive_coefficient_bytes(bytes),
    };
    let decode = ImageDecodeCaps {
        max_pixels: max_decoded_pixels.max(caps.max_pixels),
        ..*caps
    };
    let whole = decode_page_within(bytes, page, &decode, Some(limit))?;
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

/// Most that the decoding of a picture above the limit of the recognizer may
/// hold at one time (ADR-0113). Recognition takes about 780 MB of its own, and
/// limit O2 is 1,000 MB for the two together.
const MAX_DECODE_BYTES: u64 = 200_000_000;

/// What the decoding of one picture for recognition may take.
#[derive(Clone, Copy)]
pub(crate) struct MemoryLimit {
    /// A picture within the pixels of the recognizer is read whatever it takes.
    recognizer_pixels: u32,
    max_bytes: u64,
    /// See [`progressive_coefficient_bytes`].
    coefficient_bytes: u64,
}

impl MemoryLimit {
    /// Asked with what the header says, before a pixel is decoded.
    fn allows(self, (width, height): (u32, u32), colour: image::ColorType, beside: u64) -> bool {
        !exceeds_pixel_cap(width, height, self.recognizer_pixels)
            || decode_memory(
                u64::from(width) * u64::from(height),
                colour,
                self.coefficient_bytes + beside,
                self.recognizer_pixels,
            ) <= self.max_bytes
    }
}

/// The bytes held at the largest moment between the file and the picture that
/// the recognizer gets: while the decoder runs and holds `beside` bytes of its
/// own, while its buffer is made RGB ([`decode_rgb`]), or while the RGB
/// picture is reduced.
fn decode_memory(pixels: u64, colour: image::ColorType, beside: u64, reduced_pixels: u32) -> u64 {
    let decoded = pixels * u64::from(colour.bytes_per_pixel());
    let rgb = pixels * 3;
    let converting = match colour {
        // RGB already, or made RGB in the same buffer.
        image::ColorType::Rgb8 | image::ColorType::Rgba8 => 0,
        _ => decoded + rgb,
    };
    (decoded + beside)
        .max(converting)
        .max(rgb + u64::from(reduced_pixels) * 3)
}

/// The bytes of the coefficients that the decoder of a progressive JPEG holds:
/// two for each sample of each component, by the sampling factors of the frame
/// header. 0 for every other file.
fn progressive_coefficient_bytes(bytes: &[u8]) -> u64 {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return 0;
    }
    let mut at = 2;
    // The segments up to the first scan. Like the decoder, pass over bytes
    // that stand between them.
    while let Some(&[mark, code, high, low]) = bytes.get(at..at + 4) {
        let length = usize::from(u16::from_be_bytes([high, low]));
        match (mark, code) {
            (0xFF, 0x00 | 0xFF) => at += 1,
            (0xFF, 0x01 | 0xD0..=0xD8) => at += 2,
            (0xFF, 0xD9 | 0xDA) => break,
            (0xFF, 0xC2) => {
                return bytes
                    .get(at + 4..at + 2 + length)
                    .map_or(0, frame_coefficient_bytes);
            }
            (0xFF, _) => at += 2 + length,
            _ => at += 1,
        }
    }
    0
}

/// The frame header after its length: precision, height, width, the number of
/// components, and for each its number, sampling factors, and table.
fn frame_coefficient_bytes(frame: &[u8]) -> u64 {
    let &[_, h0, h1, w0, w1, count, ref components @ ..] = frame else {
        return 0;
    };
    let width = u64::from(u16::from_be_bytes([w0, w1]));
    let height = u64::from(u16::from_be_bytes([h0, h1]));
    let factors = components
        .as_chunks::<3>()
        .0
        .iter()
        .take(usize::from(count))
        .map(|component| (u64::from(component[1] >> 4), u64::from(component[1] & 15)));
    let (most_h, most_v) = factors
        .clone()
        .fold((1, 1), |(h, v), (x, y)| (h.max(x), v.max(y)));
    factors
        .map(|(h, v)| (width * h).div_ceil(most_h) * (height * v).div_ceil(most_v) * 2)
        .sum()
}

pub(crate) fn exceeds_pixel_cap(width: u32, height: u32, cap: u32) -> bool {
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
    // Classic and BigTIFF, in both byte orders.
    if [b"II*\x00", b"MM\x00*", b"II+\x00", b"MM\x00+"]
        .iter()
        .any(|mark| bytes.starts_with(*mark))
    {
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

pub(crate) fn decode_rgb(
    source: impl BufRead + Seek,
    format: image::ImageFormat,
    caps: &ImageDecodeCaps,
    limit: Option<MemoryLimit>,
) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let mut limits = image::Limits::default();
    let side = caps.max_pixels.max(1);
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(u64::from(caps.max_pixels).saturating_mul(4));
    let failed = |error| map_decode_error(&error);
    if format == image::ImageFormat::Tiff {
        // Not through `ImageReader`, which gives the decoder these limits. It
        // takes the picture out of them a second time, and then has too little
        // for a page that they allow. Its own limits are 256 MiB for the page and
        // 128 MiB for a part of the file.
        let decoder = image::codecs::tiff::TiffDecoder::new(source).map_err(failed)?;
        // It reads into a buffer of its own and copies that out.
        let (width, height) = decoder.dimensions();
        let bits = decoder.original_color_type().bits_per_pixel();
        let beside = u64::from(width) * u64::from(height) * u64::from(bits) / 8;
        refuse_by_memory(limit, &decoder, beside)?;
        limits.reserve(decoder.total_bytes()).map_err(failed)?;
        return rgb_of(decoder);
    }
    let mut reader = image::ImageReader::with_format(source, format);
    reader.limits(limits.clone());
    // The steps of `ImageReader::decode`, with a look at the header between.
    let mut decoder = reader.into_decoder().map_err(failed)?;
    refuse_by_memory(limit, &decoder, 0)?;
    limits
        .reserve(decoder.total_bytes())
        .and_then(|()| decoder.set_limits(limits))
        .map_err(failed)?;
    rgb_of(decoder)
}

/// Ask `limit` about what `decoder` has opened. `beside` is what the decoder
/// holds besides the picture that it gives.
fn refuse_by_memory(
    limit: Option<MemoryLimit>,
    decoder: &impl ImageDecoder,
    beside: u64,
) -> Result<(), ImageDecodeError> {
    match limit {
        Some(limit) if !limit.allows(decoder.dimensions(), decoder.color_type(), beside) => {
            Err(ImageDecodeError::ImageTooLarge)
        }
        _ => Ok(()),
    }
}

fn rgb_of(decoder: impl ImageDecoder) -> Result<(u32, u32, Vec<u8>), ImageDecodeError> {
    let decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|error| map_decode_error(&error))?;
    let (width, height) = (decoded.width(), decoded.height());
    let rgb = match decoded {
        image::DynamicImage::ImageRgba8(rgba) => without_alpha(rgba.into_raw()),
        other => other.into_rgb8().into_raw(),
    };
    Ok((width, height, rgb))
}

/// RGB from RGBA in the same buffer, so that a large picture is not held
/// twice. Alpha is dropped, as `into_rgb8` does.
fn without_alpha(mut pixels: Vec<u8>) -> Vec<u8> {
    let count = pixels.len() / 4;
    for pixel in 1..count {
        pixels.copy_within(pixel * 4..pixel * 4 + 3, pixel * 3);
    }
    pixels.truncate(count * 3);
    // The end of the buffer is given back before the picture is reduced.
    pixels.shrink_to_fit();
    pixels
}

fn map_decode_error(error: &image::ImageError) -> ImageDecodeError {
    let system = match error {
        image::ImageError::Limits(_) => return ImageDecodeError::ImageTooLarge,
        // A compression or layout that this build does not decode is not damage.
        image::ImageError::Unsupported(_) => return ImageDecodeError::UnsupportedImage,
        // The library does not name this one as the source of its own error.
        image::ImageError::IoError(error) => system_error(error),
        error => system_error(error),
    };
    system.map_or(ImageDecodeError::DecodeFailed, |error| {
        ImageDecodeError::Unreadable(error.kind())
    })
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

        let reduced =
            decode_image_for_recognition(&halves(40, 20), 1, &caps, 1_000).expect("reduced");
        assert_eq!((reduced.width, reduced.height), (14, 7), "the proportions");
        assert_eq!(reduced.rgb.len(), 14 * 7 * 3);
        assert_eq!(&reduced.rgb[..3], &[0; 3]);
        assert_eq!(&reduced.rgb[13 * 3..14 * 3], &[255; 3]);

        // A picture within the limit is what it always was.
        let small = halves(10, 8);
        assert_eq!(
            decode_image_for_recognition(&small, 1, &caps, 1_000),
            decode_image_file(&small, &caps)
        );
        assert_eq!(
            decode_image_for_recognition(&halves(50, 40), 1, &caps, 1_000),
            Err(ImageDecodeError::ImageTooLarge)
        );
        // The other callers refuse as before.
        assert_eq!(
            decode_image_file(&halves(40, 20), &caps),
            Err(ImageDecodeError::ImageTooLarge)
        );
    }

    /// A progressive JPEG of one gray, with a sampling byte for each
    /// component: a first scan of the DC values, all zero, and no other. It
    /// decodes only with `scan` and 1x1 sampling; else it serves as a header.
    fn progressive_jpeg(width: u16, height: u16, sampling: &[u8], scan: bool) -> Vec<u8> {
        let count = u8::try_from(sampling.len()).expect("components");
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        bytes.extend_from_slice(&[1; 64]);
        bytes.extend_from_slice(&[0xFF, 0xC2, 0, 8 + 3 * count, 8]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.push(count);
        for (id, &factors) in (1..).zip(sampling) {
            bytes.extend_from_slice(&[id, factors, 0]);
        }
        // One Huffman code, the bit 0, for a difference of zero.
        bytes.extend_from_slice(&[0xFF, 0xC4, 0, 20, 0, 1]);
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&[0xFF, 0xDA, 0, 6 + 2 * count, count]);
        for id in 1..=count {
            bytes.extend_from_slice(&[id, 0]);
        }
        bytes.extend_from_slice(&[0, 0, 0]);
        if scan {
            let blocks =
                usize::from(width.div_ceil(8)) * usize::from(height.div_ceil(8)) * sampling.len();
            bytes.resize(bytes.len() + blocks / 8, 0);
            if !blocks.is_multiple_of(8) {
                bytes.push(0xFF >> (blocks % 8));
            }
            bytes.extend_from_slice(&[0xFF, 0xD9]);
        }
        bytes
    }

    fn with_transparency(format: image::ImageFormat) -> (image::RgbaImage, Vec<u8>) {
        let image = image::RgbaImage::from_fn(40, 20, |x, y| {
            image::Rgba([(x * 6) as u8, (y * 12) as u8, 200, (x * y) as u8])
        });
        let mut cursor = Cursor::new(Vec::new());
        image.write_to(&mut cursor, format).expect("encode");
        (image, cursor.into_inner())
    }

    // SPEC-0009-R17, ADR-0113
    #[test]
    fn the_memory_to_decode_a_picture_follows_its_header() {
        use image::ColorType::{L8, L16, La8, Rgb8, Rgb16, Rgba8};
        let reduced = ImageDecodeCaps::PROVISIONAL_MAX_PIXELS;
        let coefficients = |sampling: &[u8]| {
            progressive_coefficient_bytes(&progressive_jpeg(8_000, 5_000, sampling, false))
        };
        let memory = |colour, coefficient_bytes| {
            decode_memory(40_000_000, colour, coefficient_bytes, reduced)
        };
        assert_eq!(coefficients(&[0x22, 0x11, 0x11]), 120_000_000);
        assert_eq!(coefficients(&[0x11; 3]), 240_000_000);
        assert_eq!(coefficients(&[0x11]), 80_000_000);

        // Megabytes that decoding added to the recognizer, measured with
        // `seeky-bench ocr` for 40 million pixels.
        for (kind, coefficient_bytes, measured) in [
            ("RGB PNG", 0, 176),
            ("baseline JPEG", 0, 174),
            ("progressive 4:2:0", coefficients(&[0x22, 0x11, 0x11]), 241),
            ("progressive 4:4:4", coefficients(&[0x11; 3]), 364),
        ] {
            let estimate = memory(Rgb8, coefficient_bytes) / 1_000_000;
            assert!(
                estimate.abs_diff(measured) * 10 <= measured,
                "{kind}: {estimate} MB, measured {measured} MB"
            );
        }
        // Transparency is taken out in the same buffer, so it costs nothing
        // more. Other kinds are held twice while they are converted.
        assert_eq!(memory(Rgba8, 0), memory(Rgb8, 0));
        assert_eq!(memory(L8, 0), 170_331_648);
        assert_eq!(memory(La8, 0), 200_000_000);
        assert_eq!(memory(L16, 0), 200_000_000);
        assert_eq!(memory(Rgb16, 0), 360_000_000);

        assert!(memory(Rgb8, 0) <= MAX_DECODE_BYTES);
        assert!(memory(Rgb8, coefficients(&[0x22, 0x11, 0x11])) > MAX_DECODE_BYTES);
        assert!(decode_memory(39_000_000, Rgb8, 0, reduced) <= MAX_DECODE_BYTES);
    }

    // SPEC-0009-R17, ADR-0113
    #[test]
    fn a_picture_that_needs_too_much_memory_is_refused_from_its_header() {
        // Every picture here has 800 pixels, and the recognizer gets 100.
        let caps = ImageDecodeCaps {
            max_pixels: 100,
            max_bytes: ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
        };
        let allowed = 10_000;
        let size = |bytes: &[u8], memory: u64| {
            recognition_within(bytes, 1, &caps, allowed, memory)
                .map(|document| (document.width, document.height))
        };
        let jpeg = progressive_jpeg(40, 20, &[0x11; 3], true);
        let (_, png) = with_transparency(image::ImageFormat::Png);
        let (_, tiff) = with_transparency(image::ImageFormat::Tiff);
        // The TIFF decoder holds the picture twice.
        for (bytes, needed) in [(&jpeg, 7_200), (&png, 3_200), (&tiff, 6_400)] {
            assert_eq!(size(bytes, needed), Ok((14, 7)));
            assert_eq!(
                size(bytes, needed - 1),
                Err(ImageDecodeError::ImageTooLarge)
            );
        }

        // Without its pixels a picture fails to decode, so the refusal comes
        // from the header.
        let pixels = png.windows(4).position(|tag| tag == b"IDAT").expect("IDAT");
        let header = &png[..pixels + 6];
        assert_eq!(size(header, 3_200), Err(ImageDecodeError::DecodeFailed));
        assert_eq!(size(header, 3_199), Err(ImageDecodeError::ImageTooLarge));
        let header = progressive_jpeg(8_000, 5_000, &[0x11; 3], false);
        assert_eq!(
            decode_image_for_recognition(&header, 1, &ImageDecodeCaps::provisional(), 40_000_000),
            Err(ImageDecodeError::ImageTooLarge)
        );

        // A picture within the limit of the recognizer is not asked.
        let within = ImageDecodeCaps {
            max_pixels: 800,
            ..caps
        };
        for bytes in [&jpeg, &png, &tiff] {
            assert!(recognition_within(bytes, 1, &within, allowed, 1).is_ok());
        }
    }

    // SPEC-0009-R17
    #[test]
    fn transparency_is_dropped_not_blended() {
        for format in [image::ImageFormat::Png, image::ImageFormat::Tiff] {
            let (source, bytes) = with_transparency(format);
            let document =
                decode_image_file(&bytes, &ImageDecodeCaps::provisional()).expect("read");
            let expected = image::DynamicImage::ImageRgba8(source).into_rgb8();
            assert_eq!(document.rgb, expected.into_raw(), "{format:?}");
        }
    }

    fn tiff_page<C>(side: u32, sample: &[u8]) -> Vec<u8>
    where
        C: ::tiff::encoder::colortype::ColorType<Inner = u8>,
    {
        let pixels = sample.repeat((side * side) as usize);
        let mut cursor = Cursor::new(Vec::new());
        ::tiff::encoder::TiffEncoder::new(&mut cursor)
            .expect("encoder")
            .with_compression(::tiff::encoder::Compression::Lzw)
            .write_image::<C>(side, side, &pixels)
            .expect("encode");
        cursor.into_inner()
    }

    // SPEC-0009-R17, ADR-0107: the pixel limit says what is decoded. The TIFF
    // decoder has no smaller limit of its own.
    #[test]
    fn a_tiff_page_of_any_kind_is_read_up_to_the_pixel_limit() {
        use ::tiff::encoder::colortype::{CMYK8, RGB8, RGBA8};
        let caps = ImageDecodeCaps {
            max_pixels: 10_000,
            max_bytes: ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
        };
        for (kind, bytes) in [
            ("RGB", tiff_page::<RGB8>(100, &[20, 40, 60])),
            ("transparency", tiff_page::<RGBA8>(100, &[20, 40, 60, 80])),
            ("CMYK", tiff_page::<CMYK8>(100, &[0, 0, 0, 0])),
        ] {
            let read = decode_image_file(&bytes, &caps).map(|page| (page.width, page.height));
            assert_eq!(read, Ok((100, 100)), "{kind}");
        }
    }

    /// The header of a gray, RGB, or RGBA TIFF page of 8 bits, without its
    /// pixels.
    fn tiff_header(width: u32, height: u32, samples: u32) -> Vec<u8> {
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        let tags: [(u16, u32); 9] = [
            (256, width),
            (257, height),
            (258, 8),
            (259, 1),
            (262, 2),
            (273, 8),
            (277, samples),
            (278, height),
            (279, width * height * samples),
        ];
        bytes.extend_from_slice(&u16::try_from(tags.len()).expect("tags").to_le_bytes());
        for (tag, value) in tags {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&4_u16.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 4]);
        bytes
    }

    // SPEC-0009-R17, ADR-0107, ADR-0113: a TIFF page is refused by the same two
    // numbers as other pictures. A page that they allow fails for want of its
    // pixels, a refused one is refused from its header.
    #[test]
    fn a_large_tiff_page_is_refused_only_by_the_memory_rule() {
        let caps = ImageDecodeCaps::provisional();
        for (width, height, samples, expected) in [
            // 32 million pixels of RGB hold 192 MB, 34 million 204 MB.
            (8_000, 4_000, 3, ImageDecodeError::DecodeFailed),
            (8_500, 4_000, 3, ImageDecodeError::ImageTooLarge),
            // With transparency: 24 million hold 192 MB, 26 million 208 MB.
            (6_000, 4_000, 4, ImageDecodeError::DecodeFailed),
            (6_500, 4_000, 4, ImageDecodeError::ImageTooLarge),
        ] {
            let bytes = tiff_header(width, height, samples);
            assert_eq!(
                decode_image_for_recognition(&bytes, 1, &caps, 40_000_000),
                Err(expected),
                "{width} x {height} x {samples}"
            );
        }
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

    // SPEC-0008 §5.9: an image that the system could not read is not a broken image.
    #[test]
    fn a_read_error_is_not_a_broken_image() {
        let system = std::io::Error::from_raw_os_error(5);
        let expected = ImageDecodeError::Unreadable(system.kind());
        let error = image::ImageError::IoError(system);
        assert_eq!(map_decode_error(&error), expected);
        // The decoder itself finds that the file ends too early.
        let error = image::ImageError::IoError(std::io::ErrorKind::UnexpectedEof.into());
        assert_eq!(map_decode_error(&error), ImageDecodeError::DecodeFailed);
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
