//! CTC line recognition: line-image sizing and greedy CTC decoding against
//! the model's character dictionary (SPEC-0009-R2, R9). Argmax ties keep the
//! lowest class index, so decoding is deterministic.

use seeky_core::{CtcRecognizerSpec, InferError, ManifestViolation};

use crate::Result;

/// The class table: blank at `blank_index`, the dictionary, then an optional
/// space, exactly as the recipe declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CharacterTable {
    classes: Vec<Option<String>>,
    blank: usize,
}

impl CharacterTable {
    /// Build the table from the dictionary file's bytes.
    ///
    /// # Errors
    ///
    /// `ManifestInvalid` when the dictionary is not UTF-8, is empty, has an
    /// empty entry, or the blank index lies outside the table.
    pub(crate) fn from_dictionary(bytes: &[u8], spec: &CtcRecognizerSpec) -> Result<Self> {
        let invalid = || InferError::ManifestInvalid {
            reason: ManifestViolation::FileEntry,
            field: "ocr.dictionary",
        };
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut entries: Vec<Option<String>> = Vec::new();
        for line in text.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            entries.push(Some(line.to_string()));
        }
        // A trailing newline ends the last entry; it does not add one.
        if entries
            .last()
            .is_some_and(|entry| entry.as_deref() == Some(""))
        {
            entries.pop();
        }
        if entries.is_empty() || entries.iter().any(|entry| entry.as_deref() == Some("")) {
            return Err(invalid());
        }
        let blank = spec.blank_index as usize;
        if blank > entries.len() {
            return Err(InferError::ManifestInvalid {
                reason: ManifestViolation::NumericInvariant,
                field: "ocr.blank_index",
            });
        }
        entries.insert(blank, None);
        if spec.append_space {
            entries.push(Some(" ".to_string()));
        }
        Ok(Self {
            classes: entries,
            blank,
        })
    }

    /// Number of output classes the recognizer must produce.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.classes.len()
    }

    /// Greedy CTC decode of `[frames, classes]` probabilities: argmax per
    /// frame, merge repeats, drop blanks. Returns the text and the mean
    /// probability of the kept frames (`0.0` when nothing is kept).
    ///
    /// # Errors
    ///
    /// `ShapeMismatch` when the class count disagrees with the table, and
    /// `NonFiniteOutput` for a NaN or infinite probability.
    pub(crate) fn decode(&self, values: &[f32], classes: usize) -> Result<(String, f64)> {
        if classes != self.classes.len() || classes == 0 || !values.len().is_multiple_of(classes) {
            return Err(InferError::ShapeMismatch {
                expected: format!("{} recognition classes", self.classes.len()),
                got: format!("{classes}"),
            });
        }
        let mut text = String::new();
        let (mut sum, mut kept) = (0f64, 0usize);
        let mut previous: Option<usize> = None;
        for frame in values.chunks_exact(classes) {
            let mut best = 0usize;
            for (index, value) in frame.iter().enumerate() {
                if !value.is_finite() {
                    return Err(InferError::NonFiniteOutput);
                }
                if *value > frame[best] {
                    best = index;
                }
            }
            let repeat = previous == Some(best);
            previous = Some(best);
            if repeat || best == self.blank {
                continue;
            }
            if let Some(Some(character)) = self.classes.get(best) {
                text.push_str(character);
                sum += f64::from(frame[best]);
                kept += 1;
            }
        }
        let score = if kept == 0 { 0.0 } else { sum / kept as f64 };
        Ok((text, score))
    }
}

/// Resized width and padded tensor width of one line image of
/// `width` x `height` for a recognizer of `line_height` and `min_width`.
pub(crate) fn line_widths(
    width: usize,
    height: usize,
    line_height: u32,
    min_width: u32,
) -> (usize, usize) {
    let line_height = f64::from(line_height);
    let ratio = width as f64 / height as f64;
    let max_ratio = (f64::from(min_width) / line_height).max(ratio);
    let padded = (line_height * max_ratio).trunc() as usize;
    let resized = ((line_height * ratio).ceil() as usize).min(padded).max(1);
    (resized, padded.max(resized))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::ArtifactFile;

    fn spec(append_space: bool) -> CtcRecognizerSpec {
        CtcRecognizerSpec {
            dictionary: ArtifactFile {
                path: "rec_dict.txt".into(),
                bytes: 0,
                sha256: "0".repeat(64),
            },
            blank_index: 0,
            append_space,
            min_line_score: 0.5,
        }
    }

    fn frames(rows: &[usize], classes: usize, prob: f32) -> Vec<f32> {
        let mut values = Vec::new();
        for &row in rows {
            let mut frame = vec![0.0f32; classes];
            frame[row] = prob;
            values.extend(frame);
        }
        values
    }

    // SPEC-0009-R9
    #[test]
    fn ctc_decode_merges_repeats_and_drops_blanks() {
        let table =
            CharacterTable::from_dictionary("a\nb\nç\n".as_bytes(), &spec(true)).expect("table");
        // classes: blank, a, b, ç, space
        assert_eq!(table.len(), 5);
        let values = frames(&[1, 1, 0, 1, 2, 2, 4, 3, 0, 0], 5, 0.8);
        let (text, score) = table.decode(&values, 5).expect("decode");
        assert_eq!(text, "aab ç");
        assert!((score - 0.8).abs() < 1e-6);
    }

    #[test]
    fn ctc_decode_of_blank_frames_is_empty_with_zero_score() {
        let table = CharacterTable::from_dictionary(b"x\ny", &spec(false)).expect("table");
        let (text, score) = table
            .decode(&frames(&[0, 0, 0], 3, 0.9), 3)
            .expect("decode");
        assert!(text.is_empty());
        assert_eq!(score, 0.0);
    }

    #[test]
    fn ctc_argmax_ties_keep_the_lowest_class() {
        let table = CharacterTable::from_dictionary(b"x\ny", &spec(false)).expect("table");
        let (text, _) = table.decode(&[0.1, 0.45, 0.45], 3).expect("decode");
        assert_eq!(text, "x");
    }

    #[test]
    fn ctc_decode_rejects_wrong_class_count_and_non_finite_values() {
        let table = CharacterTable::from_dictionary(b"x\ny", &spec(true)).expect("table");
        assert!(matches!(
            table.decode(&[0.0; 6], 3),
            Err(InferError::ShapeMismatch { .. })
        ));
        assert!(matches!(
            table.decode(&[0.0, f32::NAN, 0.0, 0.0], 4),
            Err(InferError::NonFiniteOutput)
        ));
    }

    #[test]
    fn malformed_dictionaries_are_typed_errors() {
        for bytes in [&b""[..], b"\n", b"a\n\nb", &[0xff, 0xfe, 0x00]] {
            assert!(matches!(
                CharacterTable::from_dictionary(bytes, &spec(true)),
                Err(InferError::ManifestInvalid { .. })
            ));
        }
        let mut far_blank = spec(true);
        far_blank.blank_index = 9;
        assert!(matches!(
            CharacterTable::from_dictionary(b"a\nb", &far_blank),
            Err(InferError::ManifestInvalid { .. })
        ));
        // CRLF and a byte-order mark are tolerated.
        let table = CharacterTable::from_dictionary("\u{feff}a\r\nb\r\n".as_bytes(), &spec(false))
            .expect("crlf");
        assert_eq!(table.len(), 3);
    }

    #[test]
    fn line_widths_pad_to_the_minimum_and_follow_wide_lines() {
        // A short line is resized to its aspect and padded to the minimum.
        assert_eq!(line_widths(40, 20, 48, 320), (96, 320));
        // A long line sets its own width.
        assert_eq!(line_widths(1000, 20, 48, 320), (2400, 2400));
    }
}
