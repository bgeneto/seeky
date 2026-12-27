//! Standalone raster image extractor (SPEC-0008-R33, ADR-0078).
//!
//! Fast-lane pre-OCR filter: checks encoded file size and header dimensions
//! without allocating the pixel buffer. Too-small images (icons, favicons,
//! thumbnails) skip permanently as `ExtractError::Empty` so they never wake
//! the OCR lane; oversized images return `TooLarge`; malformed images return
//! `Malformed`; eligible images return `ExtractError::ImageOnly` so the
//! semantic lane runs OCR.

use crate::ocr::{ImageDecodeCaps, ImageDecodeError, probe_image_dimensions};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    Extractor, ImageOcrFilterConfig, ParseStage,
};

/// Fast-lane extractor for standalone image files (SPEC-0008-R33, ADR-0078).
pub(crate) struct ImageExtractor {
    config: ImageOcrFilterConfig,
}

impl ImageExtractor {
    /// Construct with ADR-0078 default thresholds.
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            config: ImageOcrFilterConfig {
                min_bytes: ImageOcrFilterConfig::DEFAULT_MIN_BYTES,
                max_bytes: ImageOcrFilterConfig::DEFAULT_MAX_BYTES,
                min_side_px: ImageOcrFilterConfig::DEFAULT_MIN_SIDE_PX,
                max_decoded_pixels: ImageOcrFilterConfig::DEFAULT_MAX_DECODED_PIXELS,
                min_alnum_chars: ImageOcrFilterConfig::DEFAULT_MIN_ALNUM_CHARS,
                min_words: ImageOcrFilterConfig::DEFAULT_MIN_WORDS,
                min_alnum_ratio: ImageOcrFilterConfig::DEFAULT_MIN_ALNUM_RATIO,
                min_confidence: ImageOcrFilterConfig::DEFAULT_MIN_CONFIDENCE,
            },
        }
    }
}

impl Default for ImageExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl Extractor for ImageExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Image
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        format == DocumentFormat::Image
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        let metadata = std::fs::metadata(input.path)
            .map_err(|error| ExtractError::Io { kind: error.kind() })?;
        let len = metadata.len();
        let max_bytes = if limits.max_input_bytes > 0 {
            limits.max_input_bytes.min(self.config.max_bytes)
        } else {
            self.config.max_bytes
        };
        if len > max_bytes {
            return Err(ExtractError::TooLarge {
                limit_bytes: max_bytes,
            });
        }
        if len < self.config.min_bytes {
            return Err(ExtractError::Empty);
        }
        let caps = ImageDecodeCaps {
            max_pixels: self.config.max_decoded_pixels,
            max_bytes,
        };
        let (width, height) = match probe_image_dimensions(input.path, &caps) {
            Ok(dims) => dims,
            Err(ImageDecodeError::ImageTooLarge) => {
                return Err(ExtractError::TooLarge {
                    limit_bytes: max_bytes,
                });
            }
            Err(ImageDecodeError::UnsupportedImage) => {
                return Err(ExtractError::Unsupported {
                    format: DocumentFormat::Image,
                });
            }
            Err(ImageDecodeError::DecodeFailed) => {
                return Err(ExtractError::Malformed {
                    format: DocumentFormat::Image,
                    stage: ParseStage::Open,
                });
            }
            Err(ImageDecodeError::Unreadable(kind)) => return Err(ExtractError::Io { kind }),
        };
        if width < self.config.min_side_px || height < self.config.min_side_px {
            return Err(ExtractError::Empty);
        }
        Err(ExtractError::ImageOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::FileClass;
    use std::io::Cursor;
    use std::path::PathBuf;

    // SPEC-0009-R17, ADR-0107: only a picture that cannot be decoded at all is
    // too large for recognition.
    #[test]
    fn a_picture_that_can_be_reduced_goes_to_recognition() {
        // The signature and the size are all that is read before recognition.
        let header = |width: u32, height: u32| {
            let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
            bytes.extend_from_slice(&width.to_be_bytes());
            bytes.extend_from_slice(&height.to_be_bytes());
            bytes.resize(8_192, 0);
            bytes
        };
        for (width, height, expected) in [
            (6_000, 6_000, ExtractError::ImageOnly),
            (
                8_000,
                6_000,
                ExtractError::TooLarge {
                    limit_bytes: ImageOcrFilterConfig::DEFAULT_MAX_BYTES,
                },
            ),
        ] {
            let path = temp_path(&format!("{width}x{height}.png"));
            std::fs::write(&path, header(width, height)).expect("write");
            let input = ExtractInput {
                path: &path,
                format: DocumentFormat::Image,
                class: FileClass::Image,
            };
            let error = ImageExtractor::new()
                .extract(
                    &input,
                    &ExtractLimits::for_format(DocumentFormat::Image),
                    &CancelToken::new(),
                )
                .expect_err("never text");
            assert_eq!(error, expected, "{width}x{height}");
            let _ = std::fs::remove_file(&path);
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("seeky-img-extract-{}-{}", std::process::id(), name));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name)
    }

    /// Encode a synthetic RGB image with non-uniform pixels so PNG/JPEG/WebP
    /// compression does not shrink a document-sized image below `min_bytes`.
    fn encode_textured(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                let v = ((x.wrapping_mul(37) ^ y.wrapping_mul(91)).wrapping_add(x * y)) as u8;
                rgb.push(v);
                rgb.push(v.wrapping_mul(3));
                rgb.push(v.wrapping_add(113));
            }
        }
        let img = image::RgbImage::from_raw(width, height, rgb).expect("rgb");
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, format).expect("encode");
        cursor.into_inner()
    }

    fn run_extract(path: &std::path::Path, limits: &ExtractLimits) -> Option<ExtractError> {
        let extractor = ImageExtractor::new();
        let input = ExtractInput {
            path,
            format: DocumentFormat::Image,
            class: FileClass::Image,
        };
        extractor.extract(&input, limits, &CancelToken::new()).err()
    }

    // SPEC-0008-R33 (ADR-0078): tiny files (< min_bytes) and tiny dimensions
    // (< min_side_px) are skipped permanently as Empty before OCR.
    #[test]
    fn too_small_image_is_skipped_before_ocr() {
        let limits = ExtractLimits::for_format(DocumentFormat::Image);

        // 1) Small byte size (16x16 icon PNG < 4 KiB).
        let icon_path = temp_path("icon.png");
        let icon = encode_textured(16, 16, image::ImageFormat::Png);
        assert!(icon.len() < ImageOcrFilterConfig::DEFAULT_MIN_BYTES as usize);
        std::fs::write(&icon_path, &icon).expect("write icon");
        assert_eq!(run_extract(&icon_path, &limits), Some(ExtractError::Empty));
        let _ = std::fs::remove_file(&icon_path);

        // 2) Large enough in bytes (>= 4 KiB uncompressed BMP), but too narrow (64x200).
        let narrow_path = temp_path("narrow.bmp");
        let narrow = encode_textured(64, 200, image::ImageFormat::Bmp);
        assert!(narrow.len() >= ImageOcrFilterConfig::DEFAULT_MIN_BYTES as usize);
        std::fs::write(&narrow_path, &narrow).expect("write narrow");
        assert_eq!(
            run_extract(&narrow_path, &limits),
            Some(ExtractError::Empty)
        );
        let _ = std::fs::remove_file(&narrow_path);
    }

    // SPEC-0008-R33 (ADR-0078): byte cap and pixel-bomb headers return TooLarge.
    #[test]
    fn oversized_image_returns_too_large() {
        let path = temp_path("large.bmp");
        let bytes = encode_textured(160, 160, image::ImageFormat::Bmp);
        std::fs::write(&path, &bytes).expect("write");

        let tight = ExtractLimits {
            max_input_bytes: 5_000,
            ..ExtractLimits::for_format(DocumentFormat::Image)
        };
        assert_eq!(
            run_extract(&path, &tight),
            Some(ExtractError::TooLarge { limit_bytes: 5_000 })
        );
        let _ = std::fs::remove_file(&path);

        // PNG decompression bomb header (100_000 x 100_000) padded above min_bytes.
        let bomb_path = temp_path("bomb.png");
        let mut bomb = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bomb.extend_from_slice(&13u32.to_be_bytes());
        bomb.extend_from_slice(b"IHDR");
        bomb.extend_from_slice(&100_000u32.to_be_bytes());
        bomb.extend_from_slice(&100_000u32.to_be_bytes());
        bomb.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        bomb.resize(8_192, 0);
        std::fs::write(&bomb_path, &bomb).expect("write bomb");
        let limits = ExtractLimits::for_format(DocumentFormat::Image);
        assert!(matches!(
            run_extract(&bomb_path, &limits),
            Some(ExtractError::TooLarge { .. })
        ));
        let _ = std::fs::remove_file(&bomb_path);
    }

    // SPEC-0008-R33 (ADR-0078): malformed image bytes return Malformed, never panic.
    #[test]
    fn malformed_image_returns_corrupt_without_panic() {
        let path = temp_path("corrupt.png");
        let mut garbage = b"\x89PNG\r\n\x1a\nnot-a-valid-png".to_vec();
        garbage.resize(8_192, 0xAB);
        std::fs::write(&path, &garbage).expect("write corrupt");

        let limits = ExtractLimits::for_format(DocumentFormat::Image);
        assert_eq!(
            run_extract(&path, &limits),
            Some(ExtractError::Malformed {
                format: DocumentFormat::Image,
                stage: ParseStage::Open,
            })
        );
        let _ = std::fs::remove_file(&path);
    }

    // SPEC-0008-R33 (ADR-0078): valid document-sized images across all 5 formats
    // return ImageOnly so the semantic/OCR lane picks them up.
    #[test]
    fn eligible_image_returns_image_only() {
        let limits = ExtractLimits::for_format(DocumentFormat::Image);
        for (ext, format) in [
            ("png", image::ImageFormat::Png),
            ("jpg", image::ImageFormat::Jpeg),
            ("webp", image::ImageFormat::WebP),
            ("tif", image::ImageFormat::Tiff),
            ("bmp", image::ImageFormat::Bmp),
        ] {
            let path = temp_path(&format!("eligible.{ext}"));
            let bytes = encode_textured(256, 256, format);
            assert!(
                bytes.len() >= ImageOcrFilterConfig::DEFAULT_MIN_BYTES as usize,
                "{ext} size {} too small for test",
                bytes.len()
            );
            std::fs::write(&path, &bytes).expect("write");
            assert_eq!(
                run_extract(&path, &limits),
                Some(ExtractError::ImageOnly),
                "{ext}"
            );
            let _ = std::fs::remove_file(&path);
        }
    }
}
