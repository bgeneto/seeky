//! Dense-vector index challengers for the WP-2.9 bake-off, behind the
//! off-by-default `vector-challenger` feature.
//!
//! The as-built vector channel is an exact f32 scan over SQLite BLOBs
//! ([`crate::ExactF32VectorIndex`], SPEC-0006-R23): every query reads every
//! vector of the instance, so recall is perfect and cost grows linearly with
//! bytes. This module holds the flat challengers the WP-2.9 brief names, all
//! behind the SPEC-0006 section 4.4 [`VectorIndex`] / [`VectorIndexWriter`]
//! traits:
//!
//! - [`FlatVectorIndex`] with [`Precision::F32`]: the same exact scan over one
//!   contiguous buffer instead of SQLite rows. It is a *control*: identical
//!   answers to the as-built backend, so the difference between the two is the
//!   store round trip and nothing else.
//! - [`FlatVectorIndex`] with [`Precision::Int8`]: scalar quantization to one
//!   byte per dimension (one symmetric scale per instance), an integer first
//!   pass, and an optional exact f32 rescoring of the best `probe` candidates.
//! - [`FlatVectorIndex`] with [`Precision::Binary`]: one sign bit per
//!   dimension, a Hamming first pass over `u64` words, and the same optional
//!   f32 rescoring.
//!
//! None of them is registered in [`crate::IndexBackends`]: no default path can
//! select one before an accepted ADR names it (ADR-0020, ADR-0029).
//!
//! # Invariants
//!
//! Every challenger takes its dimension, metric, modality, and space key from
//! the [`VectorSpace`] it was built for and never from a constant
//! (SPEC-0006-R24): a query of another length is `DimensionMismatch`, a query
//! with a non-finite value is `NonFiniteVector`, and a query of another space
//! key is `SpaceMismatch`, each with no change to the index. Results are
//! bounded, finite, ordered by score descending then unit ascending, and
//! deterministic (R21). A `UnitFilter` is applied *during* the scan, so the
//! hits are the top `limit` among the allowed units (R22).
//!
//! # Encoding
//!
//! Quantization is `int8` or `b1` (one bit per dimension, sign of the value),
//! so it is part of the component's [`VectorSpace::encoding`] and of the vector
//! build key, and the space key itself is unchanged (SPEC-0006 section 4.3).
//! The binary encoding is only meaningful for L2-normalized vectors, which is
//! what every candidate embedder produces and what the bake-off driver loads;
//! the int8 pass uses one symmetric scale per instance, so a single `i8 × i8`
//! dot product is proportional to the true dot product within the
//! quantization step.
//!
//! Rescoring keeps the full f32 vector beside the codes (`4 + 1` or
//! `4 + 1/8` bytes per dimension). That honest accounting is the point of the
//! bake-off: rescoring restores exactness at the cost of keeping the f32 copy,
//! so the report prices both the rescored and the codes-only variants.

use seeky_core::{
    BackendDescriptor, ChangeSeq, FileId, FileSet, IndexError, IndexKind, Metric, QueryVector,
    Scored, UnitFilter, UnitRef, VectorChange, VectorIndex, VectorIndexWriter, VectorSpace,
};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::path::Path;

/// Backend name of the flat exact f32 control.
pub const FLAT_F32: &str = "flat-f32";
/// Backend name of the flat scalar-quantized (int8) challenger.
pub const FLAT_INT8: &str = "flat-int8";
/// Backend name of the binary (1-bit) Hamming challenger.
pub const BINARY_HAMMING: &str = "binary-hamming";
/// Version of the challenger component format.
pub const VECTOR_CHALLENGER_VERSION: u32 = 1;

/// Candidates considered per requested hit in the first pass.
const PROBE_MULTIPLIER: u32 = 4;
/// Candidates always considered in the first pass, however small the request.
const PROBE_FLOOR: usize = 64;
/// Component metadata (geometry, scales, row identities).
const META_FILE: &str = "meta.json";
/// Quantized codes, one fixed-width record per row.
const CODES_FILE: &str = "codes.bin";
/// Full-precision vectors kept for rescoring, one record per row.
const VALUES_FILE: &str = "values.bin";
/// Format tag of the component metadata.
const META_FORMAT: u32 = 1;

/// Element precision of a flat component.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Precision {
    /// Four bytes per dimension (the exact scan).
    F32,
    /// One byte per dimension, one symmetric scale per instance.
    Int8,
    /// One sign bit per dimension.
    Binary,
}

/// How a first pass is refined before the final ranking.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rescore {
    /// Score with the first pass only, no extra bytes.
    None,
    /// Recompute the best `probe` candidates with the stored f32 vectors.
    F32,
}

/// One flat component's configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FlatConfig {
    /// First-pass precision.
    pub precision: Precision,
    /// Refinement of the first pass.
    pub rescore: Rescore,
    /// How many first-pass candidates to keep per requested hit. A binary first
    /// pass needs a wider probe than an int8 one to reach the same recall, so
    /// the bake-off sweeps it instead of assuming one width for every
    /// precision.
    pub probe_multiplier: u32,
}

impl FlatConfig {
    const fn new(precision: Precision, rescore: Rescore) -> Self {
        Self {
            precision,
            rescore,
            probe_multiplier: PROBE_MULTIPLIER,
        }
    }

    /// The same configuration with another probe width.
    #[must_use]
    pub const fn with_probe(mut self, multiplier: u32) -> Self {
        self.probe_multiplier = if multiplier == 0 {
            PROBE_MULTIPLIER
        } else {
            multiplier
        };
        self
    }

    /// The exact f32 control.
    #[must_use]
    pub const fn exact() -> Self {
        Self::new(Precision::F32, Rescore::None)
    }

    /// Scalar quantization with exact rescoring.
    #[must_use]
    pub const fn int8_rescored() -> Self {
        Self::new(Precision::Int8, Rescore::F32)
    }

    /// Scalar quantization without rescoring.
    #[must_use]
    pub const fn int8() -> Self {
        Self::new(Precision::Int8, Rescore::None)
    }

    /// Binary quantization with exact rescoring.
    #[must_use]
    pub const fn binary_rescored() -> Self {
        Self::new(Precision::Binary, Rescore::F32)
    }

    /// Binary quantization without rescoring.
    #[must_use]
    pub const fn binary() -> Self {
        Self::new(Precision::Binary, Rescore::None)
    }

    /// Backend name this configuration reports.
    #[must_use]
    pub const fn backend_name(&self) -> &'static str {
        match self.precision {
            Precision::F32 => FLAT_F32,
            Precision::Int8 => FLAT_INT8,
            Precision::Binary => BINARY_HAMMING,
        }
    }

    /// Element encoding this configuration records in its [`VectorSpace`].
    #[must_use]
    pub const fn encoding(&self) -> &'static str {
        match self.precision {
            Precision::F32 => "f32le",
            Precision::Int8 => "int8",
            Precision::Binary => "b1",
        }
    }

    /// Bytes one dimension occupies on disk, rescoring included.
    #[must_use]
    pub fn bytes_per_dimension(&self) -> f64 {
        let codes = match self.precision {
            Precision::F32 => 4.0,
            Precision::Int8 => 1.0,
            Precision::Binary => 0.125,
        };
        // An exact f32 component has nothing to rescore: the scan already reads
        // the full precision, so it never keeps a second copy.
        if self.precision == Precision::F32 {
            return codes;
        }
        match self.rescore {
            Rescore::None => codes,
            Rescore::F32 => codes + 4.0,
        }
    }
}

/// One vector a flat component indexes.
#[derive(Clone, Debug)]
pub struct VectorRow {
    /// Retrieval unit the vector belongs to.
    pub unit: UnitRef,
    /// Owning file, when the caller can supply it; enabling push-down (R22).
    pub file: Option<FileId>,
    /// The f32 values, of exactly the space's dimension.
    pub values: Vec<f32>,
}

/// The space one flat component records.
///
/// Quantization changes the encoding and the build key but not the space key
/// (SPEC-0006 section 4.3), so this keeps `space_key` and `parity_group` and
/// only substitutes the element encoding.
#[must_use]
pub fn component_space(base: &VectorSpace, config: FlatConfig) -> VectorSpace {
    VectorSpace {
        space_key: base.space_key.clone(),
        parity_group: base.parity_group.clone(),
        modality: base.modality,
        dimension: base.dimension,
        encoding: config.encoding().to_string(),
        metric: base.metric,
    }
}

/// The space of a Matryoshka-truncated generation.
///
/// Truncation is a different space — the vectors are not comparable with the
/// untruncated ones — so it gets a distinct `space_key` derived from the
/// model's, and never replaces it (ADR-0019, SPEC-0006-R24).
#[must_use]
pub fn matryoshka_space(base: &VectorSpace, dimensions: u32, config: FlatConfig) -> VectorSpace {
    VectorSpace {
        space_key: format!("{}#mrl{dimensions}", base.space_key),
        parity_group: format!("{}#mrl{dimensions}", base.parity_group),
        modality: base.modality,
        dimension: dimensions,
        encoding: config.encoding().to_string(),
        metric: base.metric,
    }
}

/// The first `dimensions` values of `values`, renormalized to unit L2.
///
/// Matryoshka-trained embedders place the most significant information in the
/// leading dimensions; truncation is only defined for them. Renormalizing keeps
/// a dot product a cosine after truncation, which is what the metric records.
///
/// # Errors
///
/// `DimensionMismatch` when `dimensions` is zero or exceeds the vector.
pub fn matryoshka_truncate(values: &[f32], dimensions: u32) -> Result<Vec<f32>, IndexError> {
    let target = dimensions as usize;
    if target == 0 || target > values.len() {
        return Err(IndexError::DimensionMismatch {
            expected: values.len().min(u32::MAX as usize) as u32,
            got: dimensions,
        });
    }
    let mut truncated = values[..target].to_vec();
    let norm = truncated
        .iter()
        .map(|value| value * value)
        .sum::<f32>()
        .sqrt();
    if norm > 0.0 {
        for value in &mut truncated {
            *value /= norm;
        }
    }
    Ok(truncated)
}

/// One first-pass candidate, ordered so that "greater" is "better".
///
/// "Better" is a higher score, then a lower unit id: the order SPEC-0006-R21
/// requires, expressed so a `BinaryHeap` can keep the best `probe` and drop the
/// worst. The row index travels with the candidate so rescoring never has to
/// search for it again — a per-candidate scan of the corpus would make a
/// rescoring variant quadratic in the number of passages.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    score: f32,
    unit: UnitRef,
    row: u32,
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| other.unit.cmp(&self.unit))
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Candidate {}

/// One row of the component: identity, file, and tombstone flag.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Row {
    unit: UnitRef,
    file: Option<FileId>,
    deleted: bool,
    /// L2 norm of the stored vector, used by `Metric::Cosine`.
    norm: f32,
}

/// Persisted geometry and identities of one flat component.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Meta {
    format: u32,
    backend: String,
    precision: Precision,
    rescore: Rescore,
    dimension: u32,
    metric: Metric,
    /// One symmetric int8 scale per instance; `None` for f32 and binary.
    scale: Option<f32>,
    /// Whether every row carries its owning file, so a file filter can be
    /// applied during the scan (R22).
    supports_pushdown: bool,
    /// First-pass probe width per requested hit.
    probe_multiplier: u32,
    rows: Vec<Row>,
    applied_through: u64,
}

/// A flat dense-vector component: exact f32, scalar-quantized, or binary.
#[derive(Clone, Debug)]
pub struct FlatVectorIndex {
    space: VectorSpace,
    descriptor: BackendDescriptor,
    config: FlatConfig,
    scale: f32,
    words: usize,
    rows: Vec<Row>,
    /// Quantized codes: `len * dimension` int8 values, or `len * words` u64
    /// words of sign bits, both little-endian in `codes.bin`.
    codes: Vec<u8>,
    /// Full-precision vectors, present only when the configuration rescores.
    values: Vec<f32>,
    applied_through: ChangeSeq,
}

impl FlatVectorIndex {
    /// An empty component; the writer's starting point.
    fn empty(space: VectorSpace, config: FlatConfig, supports_pushdown: bool) -> Self {
        Self {
            descriptor: BackendDescriptor {
                kind: IndexKind::Vector,
                backend: config.backend_name(),
                backend_version: VECTOR_CHALLENGER_VERSION,
                build_key: String::new(),
                supports_pushdown,
            },
            words: (space.dimension as usize).div_ceil(64),
            space,
            config,
            scale: 1.0,
            rows: Vec::new(),
            codes: Vec::new(),
            values: Vec::new(),
            applied_through: ChangeSeq(0),
        }
    }

    /// Build a component from prepared rows.
    ///
    /// # Errors
    ///
    /// `SpaceMismatch` when `space.encoding` is not the configuration's
    /// encoding, `DimensionMismatch` when a row's length differs from the
    /// space, and `NonFiniteVector` for a non-finite value. Nothing is built in
    /// either case.
    pub fn build(
        space: VectorSpace,
        rows: Vec<VectorRow>,
        config: FlatConfig,
    ) -> Result<Self, IndexError> {
        if space.encoding != config.encoding() {
            return Err(IndexError::SpaceMismatch);
        }
        let dimension = space.dimension as usize;
        if dimension == 0 {
            return Err(IndexError::DimensionMismatch {
                expected: 0,
                got: 0,
            });
        }
        let mut max_abs = 0.0_f32;
        for row in &rows {
            if row.values.len() != dimension {
                return Err(IndexError::DimensionMismatch {
                    expected: space.dimension,
                    got: row.values.len().min(u32::MAX as usize) as u32,
                });
            }
            for value in &row.values {
                if !value.is_finite() {
                    return Err(IndexError::NonFiniteVector);
                }
                let magnitude = value.abs();
                if magnitude > max_abs {
                    max_abs = magnitude;
                }
            }
        }
        let supports_pushdown = rows.iter().all(|row| row.file.is_some());
        let mut index = Self::empty(space, config, supports_pushdown);
        index.scale = match config.precision {
            Precision::Int8 => {
                if max_abs == 0.0 {
                    1.0
                } else {
                    max_abs / f32::from(i8::MAX)
                }
            }
            _ => 1.0,
        };
        index.rows.reserve(rows.len());
        for row in rows {
            index.append(&row.unit, row.file, &row.values);
        }
        Ok(index)
    }

    /// Open a component previously written by [`Self::save`].
    ///
    /// # Errors
    ///
    /// `Corrupt { Vector }` when the metadata or a byte file does not match the
    /// component's geometry, and `Io` for an unreadable directory.
    pub fn open(space: VectorSpace, directory: &Path) -> Result<Self, IndexError> {
        let read = |name: &str| {
            std::fs::read(directory.join(name)).map_err(|error| IndexError::Io(error.kind()))
        };
        let meta: Meta =
            serde_json::from_slice(&read(META_FILE)?).map_err(|_| IndexError::Corrupt {
                kind: IndexKind::Vector,
            })?;
        if meta.format != META_FORMAT
            || meta.dimension != space.dimension
            || meta.metric != space.metric
            || space.encoding != meta.precision_encoding()
        {
            return Err(IndexError::Corrupt {
                kind: IndexKind::Vector,
            });
        }
        let words = (space.dimension as usize).div_ceil(64);
        let codes = read(CODES_FILE)?;
        let values = match meta.rescore {
            Rescore::F32 => read(VALUES_FILE)?,
            Rescore::None => Vec::new(),
        };
        let config = FlatConfig {
            precision: meta.precision,
            rescore: meta.rescore,
            probe_multiplier: meta.probe_multiplier,
        };
        let corpus_bytes = if config.precision == Precision::F32 {
            meta.rows.len() * space.dimension as usize * 4
        } else {
            meta.rows.len() * codes_per_row(config.precision, space.dimension as usize, words)
        };
        if codes.len() != corpus_bytes {
            return Err(IndexError::Corrupt {
                kind: IndexKind::Vector,
            });
        }
        let expected_values = match meta.rescore {
            Rescore::F32 if config.precision != Precision::F32 => {
                meta.rows.len() * space.dimension as usize * 4
            }
            _ => 0,
        };
        if values.len() != expected_values {
            return Err(IndexError::Corrupt {
                kind: IndexKind::Vector,
            });
        }
        Ok(Self {
            descriptor: BackendDescriptor {
                kind: IndexKind::Vector,
                backend: config.backend_name(),
                backend_version: VECTOR_CHALLENGER_VERSION,
                build_key: String::new(),
                supports_pushdown: meta.supports_pushdown,
            },
            space,
            config,
            scale: meta.scale.unwrap_or(1.0),
            words,
            rows: meta.rows,
            codes,
            values: values
                .as_chunks::<4>()
                .0
                .iter()
                .map(|bytes| f32::from_le_bytes(*bytes))
                .collect(),
            applied_through: ChangeSeq(meta.applied_through),
        })
    }

    /// Write the component into `directory`.
    ///
    /// # Errors
    ///
    /// `Io` when a directory or file cannot be written.
    pub fn save(&self, directory: &Path) -> Result<u64, IndexError> {
        std::fs::create_dir_all(directory).map_err(|error| IndexError::Io(error.kind()))?;
        let meta = Meta {
            format: META_FORMAT,
            backend: self.config.backend_name().to_string(),
            precision: self.config.precision,
            rescore: self.config.rescore,
            dimension: self.space.dimension,
            metric: self.space.metric,
            scale: Some(self.scale),
            supports_pushdown: self.descriptor.supports_pushdown,
            probe_multiplier: self.config.probe_multiplier,
            rows: self.rows.clone(),
            applied_through: self.applied_through.0,
        };
        let meta_bytes = serde_json::to_vec(&meta).map_err(|_| IndexError::Corrupt {
            kind: IndexKind::Vector,
        })?;
        std::fs::write(directory.join(META_FILE), &meta_bytes)
            .map_err(|error| IndexError::Io(error.kind()))?;
        std::fs::write(directory.join(CODES_FILE), &self.codes)
            .map_err(|error| IndexError::Io(error.kind()))?;
        let mut bytes = meta_bytes.len() as u64 + self.codes.len() as u64;
        if self.config.rescore == Rescore::F32 && self.config.precision != Precision::F32 {
            let mut vector_bytes = Vec::with_capacity(self.values.len() * 4);
            for value in &self.values {
                vector_bytes.extend_from_slice(&value.to_le_bytes());
            }
            std::fs::write(directory.join(VALUES_FILE), vector_bytes)
                .map_err(|error| IndexError::Io(error.kind()))?;
            bytes += self.values.len() as u64 * 4;
        }
        Ok(bytes)
    }

    /// Live (not tombstoned) rows.
    #[must_use]
    pub fn live_rows(&self) -> usize {
        self.rows.iter().filter(|row| !row.deleted).count()
    }

    /// Bytes one dimension occupies on disk, rescoring included.
    #[must_use]
    pub fn bytes_per_dimension(&self) -> f64 {
        self.config.bytes_per_dimension()
    }

    /// Validate a query against the recorded space and length (SPEC-0006-R24).
    fn validate(&self, query: &QueryVector<'_>) -> Result<(), IndexError> {
        if query.space_key != self.space.space_key {
            return Err(IndexError::SpaceMismatch);
        }
        let got = u32::try_from(query.values.len()).unwrap_or(u32::MAX);
        if got != self.space.dimension {
            return Err(IndexError::DimensionMismatch {
                expected: self.space.dimension,
                got,
            });
        }
        if query.values.iter().any(|value| !value.is_finite()) {
            return Err(IndexError::NonFiniteVector);
        }
        Ok(())
    }

    /// Append one row's encodings.
    fn append(&mut self, unit: &UnitRef, file: Option<FileId>, values: &[f32]) {
        let dimension = self.space.dimension as usize;
        let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
        self.rows.push(Row {
            unit: *unit,
            file,
            deleted: false,
            norm,
        });
        match self.config.precision {
            Precision::F32 => {
                for value in values {
                    self.codes.extend_from_slice(&value.to_le_bytes());
                }
            }
            Precision::Int8 => {
                for value in values {
                    let quantized = (value / self.scale).round().clamp(-127.0, 127.0);
                    self.codes.push(quantized as i8 as u8);
                }
            }
            Precision::Binary => {
                let start = self.codes.len();
                self.codes.resize(start + self.words * 8, 0);
                for (dimension, value) in values.iter().enumerate() {
                    if *value > 0.0 {
                        self.codes[start + (dimension / 64) * 8 + (dimension % 64) / 8] |=
                            1 << (dimension % 8);
                    }
                }
            }
        }
        if self.config.rescore == Rescore::F32 && self.config.precision != Precision::F32 {
            self.values.extend_from_slice(values);
            debug_assert_eq!(self.values.len(), self.rows.len() * dimension);
        }
    }

    /// The first pass: the best `probe` candidates among the allowed rows.
    ///
    /// `query_scale` is the query's own symmetric int8 step, so a query whose
    /// magnitudes differ from the corpus's does not clip at the int8 rails.
    fn probe(
        &self,
        query: &QueryVector<'_>,
        files: Option<&FileSet>,
        probe: usize,
        query_scale: f32,
    ) -> BinaryHeap<std::cmp::Reverse<Candidate>> {
        let mut heap: BinaryHeap<std::cmp::Reverse<Candidate>> = BinaryHeap::with_capacity(probe);
        let dimension = self.space.dimension as usize;
        // The query is quantized once, outside the scan: doing it per row would
        // make a narrow scan slower than a wide one. That is the difference the
        // bake-off measures.
        let int8_query: Vec<i32> = match self.config.precision {
            Precision::Int8 => query
                .values
                .iter()
                .map(|value| (value / query_scale).round().clamp(-127.0, 127.0) as i32)
                .collect(),
            _ => Vec::new(),
        };
        let binary_query: Vec<u64> = match self.config.precision {
            Precision::Binary => (0..self.words)
                .map(|word| query_signs(query.values, word))
                .collect(),
            _ => Vec::new(),
        };
        for (row_index, row) in self.rows.iter().enumerate() {
            if row.deleted || !allowed(row.file, files) {
                continue;
            }
            let score = match self.config.precision {
                Precision::F32 => {
                    let start = row_index * dimension * 4;
                    let values = self.codes[start..start + dimension * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|bytes| f32::from_le_bytes(*bytes));
                    let mut accumulator = 0.0_f32;
                    for (left, right) in values.zip(query.values.iter()) {
                        accumulator += left * right;
                    }
                    accumulator
                }
                Precision::Int8 => {
                    let start = row_index * dimension;
                    let codes = &self.codes[start..start + dimension];
                    let mut accumulator = 0_i32;
                    for (code, weighted) in codes.iter().zip(int8_query.iter()) {
                        accumulator += i32::from(*code as i8) * weighted;
                    }
                    (accumulator as f32) * self.scale * query_scale
                }
                Precision::Binary => {
                    let start = row_index * self.words * 8;
                    let mut differing = 0_u32;
                    for (word, query_word) in binary_query.iter().enumerate() {
                        let offset = start + word * 8;
                        let stored = u64::from_le_bytes(
                            self.codes[offset..offset + 8].try_into().unwrap_or([0; 8]),
                        );
                        differing += (stored ^ query_word).count_ones();
                    }
                    // `dimension - 2 * hamming` is the exact sign correlation:
                    // monotone in the true cosine for unit vectors.
                    dimension as f32 - 2.0 * differing as f32
                }
            };
            let candidate = Candidate {
                score: self.metric_score(score, row, query.values),
                unit: row.unit,
                row: row_index.min(u32::MAX as usize) as u32,
            };
            if heap.len() < probe {
                heap.push(std::cmp::Reverse(candidate));
            } else if let Some(std::cmp::Reverse(worst)) = heap.peek()
                && candidate > *worst
            {
                heap.pop();
                heap.push(std::cmp::Reverse(candidate));
            }
        }
        heap
    }

    /// Turn a first-pass similarity into the space's metric.
    fn metric_score(&self, score: f32, row: &Row, query: &[f32]) -> f32 {
        // The binary first pass scores sign correlation, which has no cosine
        // normalization; it is only meaningful with `Metric::Dot`.
        if self.config.precision == Precision::Binary {
            return score;
        }
        match self.space.metric {
            Metric::Dot => score,
            Metric::Cosine => {
                let query_norm = query.iter().map(|value| value * value).sum::<f32>().sqrt();
                if query_norm == 0.0 || row.norm == 0.0 {
                    0.0
                } else {
                    score / (row.norm * query_norm)
                }
            }
        }
    }
}

/// Whether a row passes the allowed-file filter (R22).
fn allowed(file: Option<FileId>, files: Option<&FileSet>) -> bool {
    match (file, files) {
        (_, None) => true,
        (Some(file), Some(set)) => set.contains(file),
        // A component built without a file mapping cannot push a file filter
        // down; the caller then post-filters, which the descriptor reports.
        (None, Some(_)) => false,
    }
}

/// Sign bits of the query for one `u64` word of a binary row.
fn query_signs(values: &[f32], word: usize) -> u64 {
    let mut bits = 0_u64;
    for bit in 0..64 {
        let dimension = word * 64 + bit;
        if dimension < values.len() && values[dimension] > 0.0 {
            bits |= 1 << bit;
        }
    }
    bits
}

/// Dimensions of a fixed-width record.
fn codes_per_row(precision: Precision, dimension: usize, words: usize) -> usize {
    match precision {
        Precision::F32 => dimension * 4,
        Precision::Int8 => dimension,
        Precision::Binary => words * 8,
    }
}

/// Sum of `left * right` pairs, the scalar kernel the scan uses.
fn dot_f32<'a>(pairs: impl Iterator<Item = (&'a f32, &'a f32)>) -> f32 {
    let mut accumulator = 0.0_f32;
    for (left, right) in pairs {
        accumulator += left * right;
    }
    accumulator
}

impl Meta {
    fn precision_encoding(&self) -> &'static str {
        match self.precision {
            Precision::F32 => "f32le",
            Precision::Int8 => "int8",
            Precision::Binary => "b1",
        }
    }
}

impl VectorIndex for FlatVectorIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        self.validate(query)?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = match filter {
            UnitFilter::All => None,
            UnitFilter::Files(files) => Some(files),
        };
        if files.is_some() && !self.descriptor.supports_pushdown {
            // A component built without a unit -> file map cannot apply a file
            // filter during the scan, and answering with an empty list would
            // look like "no matches". The caller post-filters instead (R22).
            return Err(IndexError::Unavailable {
                kind: IndexKind::Vector,
            });
        }
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let live = self.live_rows();
        if live == 0 {
            return Ok(Vec::new());
        }
        let probe = limit
            .saturating_mul(self.config.probe_multiplier as usize)
            .max(limit.saturating_add(PROBE_FLOOR))
            .min(live);
        let query_scale = if self.config.precision == Precision::Int8 {
            let max_abs = query
                .values
                .iter()
                .map(|value| value.abs())
                .fold(0.0_f32, f32::max);
            if max_abs == 0.0 {
                1.0
            } else {
                max_abs / f32::from(i8::MAX)
            }
        } else {
            1.0
        };
        let heap = self.probe(query, files, probe, query_scale);
        let mut candidates: Vec<Candidate> = heap
            .into_iter()
            .map(|std::cmp::Reverse(candidate)| candidate)
            .collect();
        if self.config.rescore == Rescore::F32 && self.config.precision != Precision::F32 {
            let dimension = self.space.dimension as usize;
            for candidate in &mut candidates {
                let row_index = candidate.row as usize;
                let start = row_index * dimension;
                let exact = dot_f32(
                    self.values[start..start + dimension]
                        .iter()
                        .zip(query.values.iter()),
                );
                candidate.score = self.metric_score(exact, &self.rows[row_index], query.values);
            }
        }
        candidates.sort_by(|left, right| right.cmp(left));
        candidates.truncate(limit);
        Ok(candidates
            .into_iter()
            .map(|candidate| Scored {
                unit: candidate.unit,
                score: candidate.score,
            })
            .collect())
    }
}

/// Writer side of a flat component: append-only, tombstoning deletes.
///
/// A flat component has no graph to maintain, so an upsert appends codes and
/// tombstones the row it replaces; `commit` writes the files once and records
/// `applied_through`. Compaction is a rebuild, which is what the update-cost
/// figure prices.
#[derive(Debug)]
pub struct FlatVectorWriter {
    index: FlatVectorIndex,
    pending: Vec<(UnitRef, Option<FileId>, Vec<f32>)>,
    deleted: Vec<UnitRef>,
    applied_through: ChangeSeq,
    directory: Option<std::path::PathBuf>,
}

impl FlatVectorWriter {
    /// A writer over `space` with `config`, optionally persisting to
    /// `directory` at each commit.
    ///
    /// # Errors
    ///
    /// `SpaceMismatch` when the space's encoding is not the configuration's.
    pub fn new(
        space: VectorSpace,
        config: FlatConfig,
        directory: Option<std::path::PathBuf>,
    ) -> Result<Self, IndexError> {
        let index = FlatVectorIndex::empty(space, config, false);
        Ok(Self {
            index,
            pending: Vec::new(),
            deleted: Vec::new(),
            applied_through: ChangeSeq(0),
            directory,
        })
    }

    /// A writer that updates `index` in place, persisting to `directory` at
    /// each commit.
    #[must_use]
    pub fn from_index(index: FlatVectorIndex, directory: Option<std::path::PathBuf>) -> Self {
        let applied_through = index.applied_through;
        Self {
            index,
            pending: Vec::new(),
            deleted: Vec::new(),
            applied_through,
            directory,
        }
    }

    /// The built component.
    #[must_use]
    pub fn index(&self) -> &FlatVectorIndex {
        &self.index
    }
}

impl VectorIndexWriter for FlatVectorWriter {
    fn apply(&mut self, changes: &[VectorChange<'_>]) -> std::result::Result<(), IndexError> {
        for change in changes {
            match change {
                VectorChange::Upsert {
                    unit,
                    space_key,
                    values,
                    ..
                } => {
                    if *space_key != self.index.space.space_key {
                        return Err(IndexError::SpaceMismatch);
                    }
                    let got = u32::try_from(values.len()).unwrap_or(u32::MAX);
                    if got != self.index.space.dimension {
                        return Err(IndexError::DimensionMismatch {
                            expected: self.index.space.dimension,
                            got,
                        });
                    }
                    if values.iter().any(|value| !value.is_finite()) {
                        return Err(IndexError::NonFiniteVector);
                    }
                    self.pending.push((*unit, None, values.to_vec()));
                }
                VectorChange::Delete { unit } => self.deleted.push(*unit),
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> std::result::Result<(), IndexError> {
        for unit in std::mem::take(&mut self.deleted) {
            for row in &mut self.index.rows {
                if row.unit == unit {
                    row.deleted = true;
                }
            }
        }
        for (unit, file, values) in std::mem::take(&mut self.pending) {
            for row in &mut self.index.rows {
                if row.unit == unit {
                    row.deleted = true;
                }
            }
            self.index.append(&unit, file, &values);
        }
        self.applied_through = through;
        self.index.applied_through = through;
        if let Some(directory) = &self.directory {
            self.index.save(directory)?;
        }
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied_through
    }
}

/// The element encoding of a modality's default space key, for tests.
#[cfg(test)]
#[must_use]
pub fn default_space(dimension: u32, metric: Metric, encoding: &str) -> VectorSpace {
    VectorSpace {
        space_key: "space-test".to_string(),
        parity_group: "pg-test".to_string(),
        modality: seeky_core::Modality::Text,
        dimension,
        encoding: encoding.to_string(),
        metric,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use seeky_core::PassageId;

    fn rows(count: i64, dimension: u32) -> Vec<VectorRow> {
        // A fixed xorshift sequence: deterministic, no extra dependency, and
        // spread enough that similarities are not all ties.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1_u64 << 53) as f32 * 2.0 - 1.0
        };
        (1..=count)
            .map(|unit| {
                let mut values: Vec<f32> = (0..dimension).map(|_| next()).collect();
                let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
                for value in &mut values {
                    *value /= norm;
                }
                VectorRow {
                    unit: UnitRef::Passage(PassageId(unit)),
                    file: Some(FileId(unit)),
                    values,
                }
            })
            .collect()
    }

    fn index(config: FlatConfig, count: i64, dimension: u32) -> FlatVectorIndex {
        let space = default_space(dimension, Metric::Dot, config.encoding());
        FlatVectorIndex::build(space, rows(count, dimension), config).expect("build")
    }

    fn query<'a>(space: &'a VectorSpace, values: &'a [f32]) -> QueryVector<'a> {
        QueryVector {
            space_key: space.space_key.as_str(),
            values,
        }
    }

    #[test]
    fn every_precision_returns_sorted_bounded_finite_hits() {
        // SPEC-0006-R21 for every challenger configuration.
        for config in [
            FlatConfig::exact(),
            FlatConfig::int8_rescored(),
            FlatConfig::int8(),
            FlatConfig::binary_rescored(),
            FlatConfig::binary(),
        ] {
            let index = index(config, 12, 16);
            let values = vec![0.25_f32; 16];
            let first = index
                .search(&query(index.space(), &values), UnitFilter::All, 4)
                .expect("search");
            assert_eq!(first.len(), 4, "{config:?}");
            for pair in first.windows(2) {
                let order = pair[1]
                    .score
                    .total_cmp(&pair[0].score)
                    .then_with(|| pair[0].unit.cmp(&pair[1].unit));
                assert_ne!(order, Ordering::Greater, "{config:?}: {first:?}");
            }
            assert!(first.iter().all(|hit| hit.score.is_finite()));
            assert_eq!(
                first,
                index
                    .search(&query(index.space(), &values), UnitFilter::All, 4)
                    .expect("search"),
                "{config:?} is deterministic"
            );
            assert!(
                index
                    .search(&query(index.space(), &values), UnitFilter::All, 0)
                    .expect("search")
                    .is_empty()
            );
        }
    }

    #[test]
    fn the_exact_controls_are_the_same_scan_at_two_precisions() {
        // The flat f32 control and the int8-with-rescoring variant agree with
        // the exact scan to within the quantization step.
        let exact = index(FlatConfig::exact(), 24, 32);
        let rescored = index(FlatConfig::int8_rescored(), 24, 32);
        let values = vec![0.1_f32; 32];
        let query = query(exact.space(), &values);
        let a = exact.search(&query, UnitFilter::All, 10).expect("exact");
        let b = rescored
            .search(&query, UnitFilter::All, 10)
            .expect("rescored");
        assert_eq!(a.len(), b.len());
        for (left, right) in a.iter().zip(b.iter()) {
            assert!(
                (left.score - right.score).abs() < 1e-4,
                "{left:?} {right:?}"
            );
        }
    }

    #[test]
    fn matryoshka_truncation_is_renormalized_and_validated() {
        let values = [3.0_f32, 4.0, 12.0, 0.0];
        let truncated = matryoshka_truncate(&values, 2).expect("truncate");
        assert_eq!(truncated.len(), 2);
        assert!((truncated[0] - 0.6).abs() < 1e-6);
        assert!((truncated[1] - 0.8).abs() < 1e-6);
        assert!(matches!(
            matryoshka_truncate(&values, 0).expect_err("reject"),
            IndexError::DimensionMismatch { .. }
        ));
        assert!(matches!(
            matryoshka_truncate(&values, 5).expect_err("reject"),
            IndexError::DimensionMismatch { .. }
        ));
        // Truncation is another space, never the model's own key.
        let base = default_space(4, Metric::Dot, "f32le");
        let space = matryoshka_space(&base, 2, FlatConfig::int8());
        assert_eq!(space.dimension, 2);
        assert_eq!(space.encoding, "int8");
        assert!(space.space_key.starts_with(&base.space_key));
        assert_ne!(space.space_key, base.space_key);
    }

    #[test]
    fn wrong_length_and_non_finite_and_foreign_space_are_rejected() {
        // SPEC-0006-R24 for every challenger configuration.
        for config in [
            FlatConfig::exact(),
            FlatConfig::int8(),
            FlatConfig::binary(),
        ] {
            let index = index(config, 4, 8);
            let short = [1.0_f32; 3];
            assert!(matches!(
                index
                    .search(&query(index.space(), &short), UnitFilter::All, 1)
                    .expect_err("reject"),
                IndexError::DimensionMismatch {
                    expected: 8,
                    got: 3
                }
            ));
            let nan = [1.0_f32, f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            assert!(matches!(
                index
                    .search(&query(index.space(), &nan), UnitFilter::All, 1)
                    .expect_err("reject"),
                IndexError::NonFiniteVector
            ));
            let values = [1.0_f32; 8];
            let foreign = QueryVector {
                space_key: "another-space",
                values: &values,
            };
            assert!(matches!(
                index
                    .search(&foreign, UnitFilter::All, 1)
                    .expect_err("reject"),
                IndexError::SpaceMismatch
            ));
        }
    }

    #[test]
    fn a_file_filter_is_applied_before_the_candidate_cap() {
        // SPEC-0006-R22: the hits are the top `limit` among allowed units.
        let index = index(FlatConfig::int8(), 10, 16);
        let values = vec![0.3_f32; 16];
        let all = index
            .search(&query(index.space(), &values), UnitFilter::All, 10)
            .expect("all");
        let allowed = FileSet::new(vec![all[7].unit_file(), all[8].unit_file()]);
        let pushed = index
            .search(
                &query(index.space(), &values),
                UnitFilter::Files(&allowed),
                1,
            )
            .expect("pushed");
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0], all[7], "push-down, not post-filter");
    }

    #[test]
    fn a_component_without_a_file_mapping_refuses_a_file_filter() {
        // Honest degradation: without a unit -> file map the challenger cannot
        // push a file filter down, so it reports the component unavailable for
        // that query and the caller post-filters instead of seeing "no match".
        let space = default_space(4, Metric::Dot, "int8");
        let mapped = rows(3, 4)
            .into_iter()
            .map(|mut row| {
                row.file = None;
                row
            })
            .collect();
        let index = FlatVectorIndex::build(space, mapped, FlatConfig::int8()).expect("build");
        assert!(!index.descriptor().supports_pushdown);
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        let files = FileSet::new(vec![FileId(1)]);
        assert!(matches!(
            index
                .search(&query(index.space(), &values), UnitFilter::Files(&files), 3)
                .expect_err("refuse"),
            IndexError::Unavailable {
                kind: IndexKind::Vector
            }
        ));
    }

    #[test]
    fn save_and_open_reproduce_the_same_ranking() {
        let directory = tempfile::tempdir().expect("tempdir");
        let index = index(FlatConfig::int8_rescored(), 16, 32);
        let bytes = index.save(directory.path()).expect("save");
        assert!(bytes > 0);
        let reopened =
            FlatVectorIndex::open(index.space().clone(), directory.path()).expect("open");
        let values = vec![0.2_f32; 32];
        assert_eq!(
            index
                .search(&query(index.space(), &values), UnitFilter::All, 5)
                .expect("search"),
            reopened
                .search(&query(reopened.space(), &values), UnitFilter::All, 5)
                .expect("search")
        );
        // A space of another geometry cannot open the component.
        let wrong = default_space(8, Metric::Dot, "int8");
        assert!(matches!(
            FlatVectorIndex::open(wrong, directory.path()).expect_err("corrupt"),
            IndexError::Corrupt { .. }
        ));
    }

    #[test]
    fn the_writer_applies_upserts_and_deletes_on_commit() {
        let space = default_space(4, Metric::Dot, "int8");
        let mut writer =
            FlatVectorWriter::new(space.clone(), FlatConfig::int8(), None).expect("writer");
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        VectorIndexWriter::apply(
            &mut writer,
            &[
                VectorChange::Upsert {
                    unit: UnitRef::Passage(PassageId(1)),
                    file: seeky_core::FileId(1),
                    space_key: "space-test",
                    parity_group: "pg-test",
                    values: &values,
                },
                VectorChange::Upsert {
                    unit: UnitRef::Passage(PassageId(2)),
                    file: seeky_core::FileId(1),
                    space_key: "space-test",
                    parity_group: "pg-test",
                    values: &values,
                },
            ],
        )
        .expect("apply");
        VectorIndexWriter::commit(&mut writer, ChangeSeq(2)).expect("commit");
        assert_eq!(writer.index().live_rows(), 2);
        assert_eq!(writer.applied_through(), ChangeSeq(2));
        VectorIndexWriter::apply(
            &mut writer,
            &[VectorChange::Delete {
                unit: UnitRef::Passage(PassageId(1)),
            }],
        )
        .expect("apply");
        VectorIndexWriter::commit(&mut writer, ChangeSeq(3)).expect("commit");
        assert_eq!(writer.index().live_rows(), 1);
        let hits = writer
            .index()
            .search(&query(&space, &values), UnitFilter::All, 5)
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].unit, UnitRef::Passage(PassageId(2)));
    }

    #[test]
    fn the_writer_rejects_a_foreign_space_or_a_bad_vector() {
        let space = default_space(4, Metric::Dot, "int8");
        let mut writer = FlatVectorWriter::new(space, FlatConfig::int8(), None).expect("writer");
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        assert!(matches!(
            VectorIndexWriter::apply(
                &mut writer,
                &[VectorChange::Upsert {
                    unit: UnitRef::Passage(PassageId(1)),
                    file: seeky_core::FileId(1),
                    space_key: "another-space",
                    parity_group: "pg-test",
                    values: &values,
                }]
            )
            .expect_err("reject"),
            IndexError::SpaceMismatch
        ));
        assert!(matches!(
            VectorIndexWriter::apply(
                &mut writer,
                &[VectorChange::Upsert {
                    unit: UnitRef::Passage(PassageId(1)),
                    file: seeky_core::FileId(1),
                    space_key: "space-test",
                    parity_group: "pg-test",
                    values: &[1.0_f32, 0.0],
                }]
            )
            .expect_err("reject"),
            IndexError::DimensionMismatch { .. }
        ));
        assert!(matches!(
            VectorIndexWriter::apply(
                &mut writer,
                &[VectorChange::Upsert {
                    unit: UnitRef::Passage(PassageId(1)),
                    file: seeky_core::FileId(1),
                    space_key: "space-test",
                    parity_group: "pg-test",
                    values: &[1.0_f32, f32::INFINITY, 0.0, 0.0],
                }]
            )
            .expect_err("reject"),
            IndexError::NonFiniteVector
        ));
    }

    #[test]
    fn quantization_keeps_the_neighbor_recall_of_the_exact_scan() {
        // The Q5 shape at unit scale: rescoring restores the exact top 10,
        // while the codes-only first pass loses only near-ties.
        let exact = index(FlatConfig::exact(), 200, 64);
        let rescored = index(FlatConfig::int8_rescored(), 200, 64);
        let int8 = index(FlatConfig::int8(), 200, 64);
        let binary_rescored = index(FlatConfig::binary_rescored(), 200, 64);
        let values: Vec<f32> = (0..64).map(|axis| (axis as f32 * 0.31).cos()).collect();
        let query = query(exact.space(), &values);
        let reference: Vec<UnitRef> = exact
            .search(&query, UnitFilter::All, 10)
            .expect("exact")
            .into_iter()
            .map(|hit| hit.unit)
            .collect();
        let rescored_hits: Vec<UnitRef> = rescored
            .search(&query, UnitFilter::All, 10)
            .expect("rescored")
            .into_iter()
            .map(|hit| hit.unit)
            .collect();
        assert_eq!(
            reference, rescored_hits,
            "rescoring must reproduce the exact ranking"
        );
        let recall =
            |hits: Vec<UnitRef>| hits.iter().filter(|unit| reference.contains(unit)).count();
        let int8_recall = recall(
            int8.search(&query, UnitFilter::All, 10)
                .expect("int8")
                .into_iter()
                .map(|hit| hit.unit)
                .collect(),
        );
        // Codes-only loses near-ties: this synthetic set's tenth gap is smaller
        // than the quantization step, which is exactly what the bake-off
        // measures on real vectors when it prices a codes-only variant.
        assert!(int8_recall >= 7, "int8 recall@10 {int8_recall}/10");
        let binary_recall = recall(
            binary_rescored
                .search(&query, UnitFilter::All, 10)
                .expect("binary")
                .into_iter()
                .map(|hit| hit.unit)
                .collect(),
        );
        assert!(
            binary_recall >= 9,
            "binary with rescoring recall@10 {binary_recall}/10"
        );
    }

    /// The file an all-files query puts at `rank`.
    trait UnitFile {
        fn unit_file(&self) -> FileId;
    }

    impl UnitFile for Scored<UnitRef> {
        fn unit_file(&self) -> FileId {
            match self.unit {
                UnitRef::Passage(id) => FileId(id.0),
                UnitRef::Visual(id) => FileId(id.0),
            }
        }
    }
}
