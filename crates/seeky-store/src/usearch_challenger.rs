//! USearch HNSW challenger for the WP-2.9 bake-off, behind the off-by-default
//! `vector-challenger-usearch` feature.
//!
//! [`UsearchVectorIndex`] wraps one USearch HNSW graph behind the SPEC-0006
//! section 4.4 [`VectorIndex`] trait. Two scalar variants are priced: `f32`
//! (the graph quality reference) and `i8` (one symmetric quantization step per
//! component, so a score stays proportional to the true dot product). The graph
//! is what a flat scan cannot offer: search cost grows with `log n` instead of
//! `n`, at the price of an approximate answer and an update path with graph
//! maintenance.
//!
//! The component is one file: `usearch.save` writes it and
//! [`UsearchVectorIndex::open_view`] maps it read-only, which is the deployment
//! mode that keeps a large index out of the resident set until it is touched.
//!
//! Key mapping: a USearch key is the unit's id, so the graph returns a unit
//! directly. A unit→file map is kept beside the graph, which is what makes a
//! `UnitFilter` a predicate on the graph traversal rather than a post-filter
//! (SPEC-0006-R22). As with the flat challengers, `VectorChange` carries no
//! owning file, so a component written through the writer alone declares no
//! push-down.

use crate::vector_challenger::VectorRow;
use seeky_core::{
    BackendDescriptor, ChangeSeq, FileId, FileSet, IndexError, IndexKind, Metric, QueryVector,
    Scored, UnitFilter, UnitRef, VectorChange, VectorIndex, VectorIndexWriter, VectorSpace,
};
use std::collections::HashMap;
use std::path::Path;
use usearch::{Index, IndexOptions, MetricKind, ScalarKind};

/// Backend name of the HNSW component; the scalar variant is in `build_key`.
pub const USEARCH_HNSW: &str = "usearch-hnsw";
/// Version of the challenger component.
pub const USEARCH_VERSION: u32 = 1;
/// File the graph is saved to and mapped from.
const GRAPH_FILE: &str = "usearch.index";
/// HNSW connectivity (`M`) of the priced configuration.
pub const DEFAULT_CONNECTIVITY: usize = 16;
/// Neighbours explored while inserting.
pub const DEFAULT_EXPANSION_ADD: usize = 128;
/// Neighbours explored while searching.
pub const DEFAULT_EXPANSION_SEARCH: usize = 64;

/// Element precision of the graph.
///
/// Only the f32 and i8 variants are priced. USearch also stores IEEE half
/// precision, but its Rust API takes raw f16 bits with no converter, so f16
/// would need either the `half` crate (which `deny.toml` bans outside
/// `seeky-infer`/`ort`) or a hand-rolled float conversion, and x86-64 CPU code
/// has no f16 arithmetic to gain from. i8 tests "smaller than f32" harder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsearchScalar {
    /// Four bytes per dimension.
    F32,
    /// One byte per dimension, one symmetric step per component.
    I8,
}

impl UsearchScalar {
    /// Backend name this variant reports.
    #[must_use]
    pub const fn backend_name(&self) -> &'static str {
        match self {
            Self::F32 => "usearch-hnsw-f32",
            Self::I8 => "usearch-hnsw-i8",
        }
    }

    /// Element encoding recorded in the component's [`VectorSpace`].
    #[must_use]
    pub const fn encoding(&self) -> &'static str {
        match self {
            Self::F32 => "f32le",
            Self::I8 => "int8",
        }
    }

    /// Bytes one dimension occupies inside the graph file, before graph
    /// overhead.
    #[must_use]
    pub const fn bytes_per_dimension(&self) -> f64 {
        match self {
            Self::F32 => 4.0,
            Self::I8 => 1.0,
        }
    }

    fn scalar_kind(&self) -> ScalarKind {
        match self {
            Self::F32 => ScalarKind::F32,
            Self::I8 => ScalarKind::I8,
        }
    }
}

/// One graph configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UsearchConfig {
    /// Stored scalar precision.
    pub scalar: UsearchScalar,
    /// HNSW connectivity.
    pub connectivity: usize,
    /// Neighbours explored while inserting.
    pub expansion_add: usize,
    /// Neighbours explored while searching.
    pub expansion_search: usize,
}

impl Default for UsearchConfig {
    fn default() -> Self {
        Self::f32()
    }
}

impl UsearchConfig {
    /// The f32 quality reference.
    #[must_use]
    pub const fn f32() -> Self {
        Self::of(UsearchScalar::F32)
    }

    /// The i8 variant.
    #[must_use]
    pub const fn i8() -> Self {
        Self::of(UsearchScalar::I8)
    }

    const fn of(scalar: UsearchScalar) -> Self {
        Self {
            scalar,
            connectivity: DEFAULT_CONNECTIVITY,
            expansion_add: DEFAULT_EXPANSION_ADD,
            expansion_search: DEFAULT_EXPANSION_SEARCH,
        }
    }
}

/// A USearch HNSW graph behind [`VectorIndex`].
pub struct UsearchVectorIndex {
    space: VectorSpace,
    descriptor: BackendDescriptor,
    index: Index,
    scalar: UsearchScalar,
    scale: f32,
    files: HashMap<u64, FileId>,
    units: HashMap<u64, UnitRef>,
    applied_through: ChangeSeq,
}

impl std::fmt::Debug for UsearchVectorIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UsearchVectorIndex")
            .field("backend", &self.descriptor.backend)
            .field("dimension", &self.space.dimension)
            .field("size", &self.index.size())
            .finish_non_exhaustive()
    }
}

impl UsearchVectorIndex {
    /// Build a graph from prepared rows.
    ///
    /// # Errors
    ///
    /// `SpaceMismatch` when the space's encoding is not the variant's,
    /// `DimensionMismatch` for a row of another length, `NonFiniteVector` for a
    /// non-finite value, and `Backend` when USearch refuses the graph.
    pub fn build(
        space: VectorSpace,
        rows: &[VectorRow],
        config: UsearchConfig,
    ) -> Result<Self, IndexError> {
        if space.encoding != config.scalar.encoding() {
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
        let mut supports_pushdown = true;
        for row in rows {
            if row.values.len() != dimension {
                return Err(IndexError::DimensionMismatch {
                    expected: space.dimension,
                    got: row.values.len().min(u32::MAX as usize) as u32,
                });
            }
            if row.values.iter().any(|value| !value.is_finite()) {
                return Err(IndexError::NonFiniteVector);
            }
            for value in &row.values {
                let magnitude = value.abs();
                if magnitude > max_abs {
                    max_abs = magnitude;
                }
            }
            supports_pushdown &= row.file.is_some();
        }
        let options = IndexOptions {
            dimensions: dimension,
            metric: match space.metric {
                Metric::Dot => MetricKind::IP,
                Metric::Cosine => MetricKind::Cos,
            },
            quantization: config.scalar.scalar_kind(),
            connectivity: config.connectivity,
            expansion_add: config.expansion_add,
            expansion_search: config.expansion_search,
            multi: false,
        };
        let index = Index::new(&options).map_err(|_| backend_error())?;
        index
            .reserve(rows.len().max(1))
            .map_err(|_| backend_error())?;
        let scale = if config.scalar == UsearchScalar::I8 && max_abs > 0.0 {
            max_abs / f32::from(i8::MAX)
        } else {
            1.0
        };
        let mut built = Self {
            descriptor: BackendDescriptor {
                kind: IndexKind::Vector,
                backend: config.scalar.backend_name(),
                backend_version: USEARCH_VERSION,
                build_key: String::new(),
                supports_pushdown,
            },
            space,
            index,
            scalar: config.scalar,
            scale,
            files: HashMap::with_capacity(rows.len()),
            units: HashMap::with_capacity(rows.len()),
            applied_through: ChangeSeq(0),
        };
        for row in rows {
            built.insert(row.unit, row.file, &row.values)?;
        }
        Ok(built)
    }

    /// Add or replace one unit's vector.
    fn insert(
        &mut self,
        unit: UnitRef,
        file: Option<FileId>,
        values: &[f32],
    ) -> Result<(), IndexError> {
        let key = unit_id(unit);
        if self.index.contains(key) {
            self.index.remove(key).map_err(|_| backend_error())?;
        }
        // USearch refuses an insertion past its reserved capacity, so the graph
        // grows geometrically here instead of failing a batch.
        if self.index.capacity() < self.index.size() + 1 {
            let wanted = (self.index.size() * 2).max(1024);
            self.index.reserve(wanted).map_err(|_| backend_error())?;
        }
        match self.scalar {
            UsearchScalar::F32 => {
                self.index.add(key, values).map_err(|_| backend_error())?;
            }
            UsearchScalar::I8 => {
                let codes: Vec<i8> = values
                    .iter()
                    .map(|value| (value / self.scale).round().clamp(-127.0, 127.0) as i8)
                    .collect();
                self.index.add(key, &codes).map_err(|_| backend_error())?;
            }
        }
        self.units.insert(key, unit);
        if let Some(file) = file {
            self.files.insert(key, file);
        } else {
            self.files.remove(&key);
        }
        Ok(())
    }

    /// Save the graph (and nothing else) into `directory`.
    ///
    /// # Errors
    ///
    /// `Io` when the directory or file cannot be written, `Backend` when
    /// USearch refuses to serialize.
    pub fn save(&self, directory: &Path) -> Result<u64, IndexError> {
        std::fs::create_dir_all(directory).map_err(|error| IndexError::Io(error.kind()))?;
        let path = directory.join(GRAPH_FILE);
        self.index
            .save(&path.to_string_lossy())
            .map_err(|_| backend_error())?;
        Ok(std::fs::metadata(&path)
            .map_err(|error| IndexError::Io(error.kind()))?
            .len())
    }

    /// Reopen a saved graph as a read-only mapped view.
    ///
    /// # Errors
    ///
    /// `Corrupt` when the saved graph's geometry does not match `space`, `Io`
    /// when it cannot be mapped.
    pub fn open_view(
        space: VectorSpace,
        directory: &Path,
        config: UsearchConfig,
        files: Vec<(u64, FileId)>,
        units: Vec<(u64, UnitRef)>,
        scale: f32,
    ) -> Result<Self, IndexError> {
        if space.encoding != config.scalar.encoding() {
            return Err(IndexError::SpaceMismatch);
        }
        let path = directory.join(GRAPH_FILE);
        let index =
            Index::restore_view(&path.to_string_lossy()).map_err(|_| IndexError::Corrupt {
                kind: IndexKind::Vector,
            })?;
        if index.dimensions() != space.dimension as usize
            || index.scalar_kind() != config.scalar.scalar_kind()
        {
            return Err(IndexError::Corrupt {
                kind: IndexKind::Vector,
            });
        }
        Ok(Self {
            descriptor: BackendDescriptor {
                kind: IndexKind::Vector,
                backend: config.scalar.backend_name(),
                backend_version: USEARCH_VERSION,
                build_key: String::new(),
                supports_pushdown: !files.is_empty(),
            },
            space,
            index,
            scalar: config.scalar,
            scale,
            files: files.into_iter().collect(),
            units: units.into_iter().collect(),
            applied_through: ChangeSeq(0),
        })
    }

    /// The unit→file map, for persisting beside the graph.
    #[must_use]
    pub fn file_map(&self) -> Vec<(u64, FileId)> {
        self.files.iter().map(|(key, file)| (*key, *file)).collect()
    }

    /// The key→unit map, for persisting beside the graph.
    #[must_use]
    pub fn unit_map(&self) -> Vec<(u64, UnitRef)> {
        self.units.iter().map(|(key, unit)| (*key, *unit)).collect()
    }

    /// The quantization step the i8 variant used.
    #[must_use]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Bytes one dimension occupies inside the graph file.
    #[must_use]
    pub fn bytes_per_dimension(&self) -> f64 {
        self.scalar.bytes_per_dimension()
    }

    /// Units the graph holds.
    #[must_use]
    pub fn units(&self) -> usize {
        self.index.size()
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
}

fn unit_id(unit: UnitRef) -> u64 {
    match unit {
        UnitRef::Passage(id) => id.0.unsigned_abs(),
        UnitRef::Visual(id) => id.0.unsigned_abs(),
    }
}

fn backend_error() -> IndexError {
    IndexError::Backend {
        backend: USEARCH_HNSW,
        code: -1,
    }
}

impl VectorIndex for UsearchVectorIndex {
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
            return Err(IndexError::Unavailable {
                kind: IndexKind::Vector,
            });
        }
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let query_scale = if self.scalar == UsearchScalar::I8 {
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
        let matches = match (self.scalar, files) {
            (UsearchScalar::F32, None) => self.index.search(query.values, limit),
            (UsearchScalar::F32, Some(set)) => {
                let map = &self.files;
                self.index
                    .filtered_search(query.values, limit, |key| file_allowed(map, key, set))
            }
            (UsearchScalar::I8, None) => {
                let codes = quantized(query.values, query_scale);
                self.index.search(&codes, limit)
            }
            (UsearchScalar::I8, Some(set)) => {
                let codes = quantized(query.values, query_scale);
                let map = &self.files;
                self.index
                    .filtered_search(&codes, limit, |key| file_allowed(map, key, set))
            }
        }
        .map_err(|_| backend_error())?;
        let mut hits: Vec<Scored<UnitRef>> = Vec::with_capacity(matches.keys.len());
        for (key, distance) in matches.keys.iter().zip(matches.distances.iter()) {
            let Some(unit) = self.units.get(key) else {
                // The graph holds a key the map does not: a stale component.
                return Err(IndexError::Corrupt {
                    kind: IndexKind::Vector,
                });
            };
            // USearch reports `1 - similarity`. The i8 graph computes the
            // inner product of the two code vectors, so the two quantization
            // steps turn it back into a similarity of the original values.
            let score = match self.scalar {
                UsearchScalar::I8 => (1.0 - distance) * self.scale * query_scale,
                _ => 1.0 - distance,
            };
            if !score.is_finite() {
                return Err(IndexError::NonFiniteVector);
            }
            hits.push(Scored { unit: *unit, score });
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

/// Whether a graph key's owning file is in the allowed set (R22 push-down).
fn file_allowed(files: &HashMap<u64, FileId>, key: u64, set: &FileSet) -> bool {
    files.get(&key).is_some_and(|file| set.contains(*file))
}

/// Symmetric int8 codes of a query vector.
fn quantized(values: &[f32], scale: f32) -> Vec<i8> {
    values
        .iter()
        .map(|value| (value / scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

/// Writer side of a USearch component: the graph is updated in place.
pub struct UsearchVectorWriter {
    index: UsearchVectorIndex,
    directory: Option<std::path::PathBuf>,
}

impl UsearchVectorWriter {
    /// A writer over `space` with `config`, saving on every commit when
    /// `directory` is set.
    ///
    /// # Errors
    ///
    /// As [`UsearchVectorIndex::build`].
    pub fn new(
        space: VectorSpace,
        config: UsearchConfig,
        directory: Option<std::path::PathBuf>,
    ) -> Result<Self, IndexError> {
        let index = UsearchVectorIndex::build(space, &[], config)?;
        Ok(Self { index, directory })
    }

    /// A writer that updates `index` in place, saving on every commit when
    /// `directory` is set.
    #[must_use]
    pub fn from_index(index: UsearchVectorIndex, directory: Option<std::path::PathBuf>) -> Self {
        Self { index, directory }
    }

    /// The graph.
    #[must_use]
    pub fn index(&self) -> &UsearchVectorIndex {
        &self.index
    }
}

impl VectorIndexWriter for UsearchVectorWriter {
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
                    self.index.insert(*unit, None, values)?;
                }
                VectorChange::Delete { unit } => {
                    let key = unit_id(*unit);
                    if self.index.index.contains(key) {
                        self.index.index.remove(key).map_err(|_| backend_error())?;
                    }
                    self.index.units.remove(&key);
                    self.index.files.remove(&key);
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> std::result::Result<(), IndexError> {
        self.index.applied_through = through;
        if let Some(directory) = &self.directory {
            self.index.save(directory)?;
        }
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.index.applied_through
    }
}

/// The space a USearch component records for `scalar`.
#[must_use]
pub fn usearch_space(base: &VectorSpace, scalar: UsearchScalar) -> VectorSpace {
    VectorSpace {
        space_key: base.space_key.clone(),
        parity_group: base.parity_group.clone(),
        modality: base.modality,
        dimension: base.dimension,
        encoding: scalar.encoding().to_string(),
        metric: base.metric,
    }
}
