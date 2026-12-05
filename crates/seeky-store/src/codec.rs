//! Storage codecs for schema v11 (SPEC-0006-R41, R42; ADR-0066).
//!
//! Two encodings live here and nowhere else:
//!
//! - IEEE-754 binary16 (`f16le`) for embedding-cache vectors. The conversion is
//!   pure Rust and round-to-nearest-even, so the store needs no extra crate;
//!   non-finite inputs are rejected at the write boundary.
//! - zstd for passage text. Decoding is bounded by [`MAX_PASSAGE_BYTES`], so a
//!   corrupt or malicious frame can never allocate an unbounded buffer.
//!
//! Every failure is a typed [`StoreError::Corrupt`]; neither codec panics on
//! malformed input (SPEC-0006-R12).

use crate::{Result, StoreError};
use seeky_core::StoreComponent;

/// Largest decompressed passage the store accepts.
///
/// A passage is a chunk of a user document; the extraction pipeline bounds a
/// document at 25 MiB before it reaches the store, and one chunk is a small
/// fraction of it. Eight MiB leaves wide margin while keeping a corrupt frame's
/// allocation bounded.
pub const MAX_PASSAGE_BYTES: usize = 8 * 1024 * 1024;

/// zstd compression level used for passage text (ADR-0066 decision 3).
pub const PASSAGE_ZSTD_LEVEL: i32 = 3;

/// Encode `values` as little-endian binary16.
///
/// # Errors
///
/// [`StoreError::Corrupt`] when a value is NaN or infinite: the store never
/// caches a vector that the exact rescore could not compare.
pub fn encode_f16(values: &[f32]) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(values.len().saturating_mul(2));
    for value in values {
        if !value.is_finite() {
            return Err(corrupt());
        }
        bytes.extend_from_slice(&f32_to_f16_bits(*value).to_le_bytes());
    }
    Ok(bytes)
}

/// Decode little-endian binary16 into f32 values.
///
/// # Errors
///
/// [`StoreError::Corrupt`] when the blob length is not `2 * dimension` or a
/// decoded value is not finite (a malformed cached vector).
pub fn decode_f16(bytes: &[u8], dimension: u32) -> Result<Vec<f32>> {
    let expected = usize::try_from(dimension)
        .unwrap_or(usize::MAX)
        .saturating_mul(2);
    if bytes.len() != expected {
        return Err(corrupt());
    }
    let mut values = Vec::with_capacity(usize::try_from(dimension).unwrap_or(0));
    for chunk in bytes.as_chunks::<2>().0 {
        let value = f16_bits_to_f32(u16::from_le_bytes([chunk[0], chunk[1]]));
        if !value.is_finite() {
            return Err(corrupt());
        }
        values.push(value);
    }
    Ok(values)
}

/// Decode a stored cache vector by its recorded encoding.
///
/// `f16le` is the schema-v11 encoding; `f32le` stays readable so a diagnostic
/// fixture written by the vector challenger can be read without a second
/// decoder. Any other encoding is `Corrupt`.
pub(crate) fn decode_cached_vector(
    encoding: &str,
    bytes: &[u8],
    dimension: u32,
) -> Result<Vec<f32>> {
    if encoding.eq_ignore_ascii_case("f16le") {
        return decode_f16(bytes, dimension);
    }
    if encoding.eq_ignore_ascii_case("f32le") {
        let expected = usize::try_from(dimension)
            .unwrap_or(usize::MAX)
            .saturating_mul(4);
        if bytes.len() != expected {
            return Err(corrupt());
        }
        let mut values = Vec::with_capacity(usize::try_from(dimension).unwrap_or(0));
        for chunk in bytes.as_chunks::<4>().0 {
            let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if !value.is_finite() {
                return Err(corrupt());
            }
            values.push(value);
        }
        return Ok(values);
    }
    Err(corrupt())
}

/// Compress one passage with zstd at the schema's level.
///
/// Compression cannot fail for a bounded in-memory buffer; a genuine encoder
/// failure still maps to `Corrupt` rather than panicking.
pub fn compress_passage(text: &str) -> Result<Vec<u8>> {
    zstd::bulk::compress(text.as_bytes(), PASSAGE_ZSTD_LEVEL).map_err(|_| corrupt())
}

/// Decompress one passage with a hard output bound and UTF-8 validation.
///
/// # Errors
///
/// [`StoreError::Corrupt`] for a corrupt frame, an output over
/// [`MAX_PASSAGE_BYTES`], or non-UTF-8 bytes.
pub fn decompress_passage(bytes: &[u8]) -> Result<String> {
    let decoded = zstd::bulk::decompress(bytes, MAX_PASSAGE_BYTES).map_err(|_| corrupt())?;
    String::from_utf8(decoded).map_err(|_| corrupt())
}

fn corrupt() -> StoreError {
    StoreError::Corrupt {
        component: StoreComponent::Cache,
    }
}

/// Convert one finite f32 to its IEEE-754 binary16 bit pattern.
///
/// Round-to-nearest-even, with overflow to infinity (the caller has rejected
/// non-finite inputs, but a finite value may still exceed the binary16 range;
/// such a vector is not expected from an embedder and decoding rejects it).
#[must_use]
pub fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x7f_ffff;

    if exponent == 0xff {
        // Inf or NaN; `encode_f16` rejects these, but keep the conversion total.
        return sign | 0x7c00 | if mantissa == 0 { 0 } else { 0x200 };
    }

    let unbiased = exponent - 127;
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    if unbiased >= -14 {
        let half_mantissa = round_shift(mantissa, 13);
        if half_mantissa == 0x400 {
            // Rounding carried into the exponent; OR-ing would clear its low
            // bit for odd exponents instead of incrementing it.
            let half_exp = u16::try_from(unbiased + 16).unwrap_or(0) << 10;
            return sign | half_exp;
        }
        let half_exp = u16::try_from(unbiased + 15).unwrap_or(0) << 10;
        return sign | half_exp | half_mantissa;
    }
    if unbiased < -25 {
        return sign;
    }
    if unbiased == -25 {
        // The midpoint between zero and the smallest subnormal: round to even
        // for an exact power of two, and up for any extra mantissa bit.
        return sign | u16::from(mantissa > 0);
    }
    // Subnormal: shift the implicit leading one into the subnormal mantissa.
    let shift = u32::try_from(-unbiased - 14).unwrap_or(0);
    let with_implicit = mantissa | 0x80_0000;
    let half_mantissa = round_shift(with_implicit, shift + 13);
    sign | half_mantissa
}

/// Convert one binary16 bit pattern to f32.
#[must_use]
pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let mantissa = u32::from(bits & 0x03ff);
    let value = match exponent {
        0 => {
            if mantissa == 0 {
                sign
            } else {
                // Subnormal: normalize so the f32 exponent is correct.
                let mut mantissa = mantissa;
                let mut exponent = 127 - 15;
                while mantissa & 0x400 == 0 {
                    mantissa <<= 1;
                    exponent -= 1;
                }
                sign | (exponent << 23) | ((mantissa & 0x3ff) << 13)
            }
        }
        0x1f => sign | 0x7f80_0000 | (mantissa << 13),
        _ => {
            let exponent = exponent + (127 - 15);
            sign | (exponent << 23) | (mantissa << 13)
        }
    };
    f32::from_bits(value)
}

/// Right-shift with round-to-nearest-even.
fn round_shift(value: u32, shift: u32) -> u16 {
    if shift == 0 {
        return u16::try_from(value).unwrap_or(u16::MAX);
    }
    let truncated = value >> shift;
    let remainder = value & ((1_u32 << shift) - 1);
    let halfway = 1_u32 << (shift - 1);
    let round_up = remainder > halfway || (remainder == halfway && (truncated & 1) == 1);
    u16::try_from(truncated.saturating_add(u32::from(round_up))).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn f16_codec_round_trips_unit_vectors_and_rejects_non_finite() {
        // SPEC-0006-R41: a unit vector round-trips within one half step.
        let values = [0.0_f32, 1.0, -1.0, 0.5, -0.25, 0.1, 0.333_333, -0.999_755_9];
        let encoded = encode_f16(&values).expect("encode");
        let decoded = decode_f16(&encoded, u32::try_from(values.len()).unwrap()).expect("decode");
        for (original, round_tripped) in values.iter().zip(&decoded) {
            assert!(
                (original - round_tripped).abs() <= 0.000_489,
                "{original} -> {round_tripped}"
            );
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(matches!(
                encode_f16(&[bad]).expect_err("reject"),
                StoreError::Corrupt {
                    component: StoreComponent::Cache
                }
            ));
        }
        assert!(matches!(
            decode_f16(&[0, 0, 0], 2).expect_err("wrong length"),
            StoreError::Corrupt { .. }
        ));
    }

    #[test]
    fn f16_midpoint_rounds_to_even_subnormal() {
        let midpoint = 2_f32.powi(-25);
        assert_eq!(f32_to_f16_bits(midpoint), 0);
        assert_eq!(f32_to_f16_bits(midpoint * 1.5), 1);
        assert_eq!(f32_to_f16_bits(-midpoint), 0x8000);
        assert_eq!(f32_to_f16_bits(-midpoint * 1.5), 0x8001);
    }

    proptest::proptest! {
        #[test]
        fn f16_round_trip_preserves_half_precision(
            values in proptest::collection::vec(-1.0f32..1.0, 1..257)
        ) {
            let encoded = encode_f16(&values).expect("encode");
            let decoded = decode_f16(&encoded, u32::try_from(values.len()).unwrap()).expect("decode");
            for (original, round_tripped) in values.iter().zip(&decoded) {
                proptest::prop_assert!((original - round_tripped).abs() <= 0.000_489);
            }
        }
    }

    #[test]
    fn zstd_passage_codec_round_trips_and_rejects_corrupt_or_bomb_blobs() {
        // SPEC-0006-R42: round trip, then corrupt and oversized inputs.
        let text = "A passagem repete a busca local sem rede. \n".repeat(200);
        let encoded = compress_passage(&text).expect("compress");
        assert!(encoded.len() < text.len());
        assert_eq!(decompress_passage(&encoded).expect("decompress"), text);

        assert!(matches!(
            decompress_passage(b"not a zstd frame").expect_err("corrupt"),
            StoreError::Corrupt { .. }
        ));

        let bomb = zstd::bulk::compress(&vec![b'x'; MAX_PASSAGE_BYTES + 1], 1).expect("compress");
        assert!(matches!(
            decompress_passage(&bomb).expect_err("bounded"),
            StoreError::Corrupt { .. }
        ));
    }

    proptest::proptest! {
        #[test]
        fn zstd_round_trips_arbitrary_text(text in ".{0,4096}") {
            let encoded = compress_passage(&text).expect("compress");
            proptest::prop_assert_eq!(decompress_passage(&encoded).expect("decompress"), text);
        }
    }
}
