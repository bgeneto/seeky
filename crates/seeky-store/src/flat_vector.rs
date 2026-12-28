//! The external `flat-int8-mmap` vector backend (ADR-0067, SPEC-0006-R43).
//!
//! A component lives under `index/components/<build-key>/` and is a sequence of
//! immutable, checksummed snapshots. Every snapshot has a 64-byte header, fixed
//! 28-byte row records, and one contiguous `i8` code per dimension. A new
//! `MANIFEST.json`, written to a temporary name and renamed, publishes a
//! commit atomically; no mapped file is ever extended or renamed in place.
//!
//! The files of a segment never change, so a new snapshot takes over the
//! mapped segments of the one before and opens only the new ones.
//!
//! Reads map the snapshots, scan the codes sequentially, and rescore the best
//! `probe` candidates against the exact `f16le` vectors in `embedding_cache`,
//! so the final ranking matches an exact f32 top-k over the probed set and no
//! private heap copy of the corpus is retained.

use crate::codec;
use crate::db::UnitKind;
use crate::index::SharedConnection;
use crate::mmap::ReadOnlyMap;
use crate::{OutboxEntry, Result, StoreError};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use seeky_core::{
    BackendDescriptor, ChangeSeq, FileId, FileSet, IndexError, IndexKind, Metric, Modality,
    PassageId, QueryVector, Scored, UnitFilter, UnitRef, VectorChange, VectorIndex,
    VectorIndexWriter, VectorSpace, VisualUnitId,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering as Rank;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Backend name recorded in `index_instances.backend` and the recipe.
pub const FLAT_INT8_MMAP: &str = "flat-int8-mmap";
/// Component format version.
pub const FORMAT_VERSION: u32 = 1;
/// Header length of one snapshot.
const HEADER_BYTES: usize = 64;
/// Fixed row-record length.
const ROW_BYTES: usize = 28;
/// Magic at the front of every header.
const MAGIC: &[u8; 4] = b"SKFV";
/// Candidates kept per requested hit in the first pass.
const PROBE_MULTIPLIER: usize = 4;
/// Candidates always kept, however small the request.
const PROBE_FLOOR: usize = 64;
/// Vectors that a thread of the scan compares between two looks at the token
/// of the search (SPEC-0006-R78).
const SCAN_BLOCK: usize = 4_096;
/// Live rows above which the scan splits into slabs.
const PARALLEL_THRESHOLD: usize = 100_000;
/// Active segments above which a commit merges one size tier, so a long
/// indexing run cannot accumulate thousands of file handles and mappings.
const MAX_SEGMENTS: usize = 32;
/// A size tier is a contiguous run of segments whose row counts stay below
/// this multiple of the run's smallest member. Merging inside a tier keeps a
/// bulk load at O(N log N) payload bytes instead of rewriting the whole
/// component every few batches.
const TIER_FACTOR: u64 = 2;
/// Tombstones below which a component is never collapsed into one segment, so
/// a small component is not rewritten for a handful of dead rows.
const MIN_COLLAPSE_TOMBSTONES: u64 = 1_024;
/// Rows buffered by a bulk rebuild before flushing one segment.
const REBUILD_BATCH_ROWS: usize = 16_384;
/// Manifest file name.
const MANIFEST: &str = "MANIFEST.json";

/// One checksummed file of a segment, cached in the manifest so refreshing
/// `GENERATION.json` never re-reads the component's payload.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct SegmentArtifact {
    name: String,
    bytes: u64,
    blake3: String,
}

/// One snapshot segment listed by the manifest.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Segment {
    seq: u64,
    header: String,
    rows: String,
    codes: String,
    row_count: u64,
    base_row: u64,
    /// Sizes and checksums of `header`, `rows`, and `codes`, computed when the
    /// segment is written. Older manifests may omit them; readers fall back to
    /// streaming the files once.
    #[serde(default)]
    files: Vec<SegmentArtifact>,
}

impl Segment {
    /// Whether `other` names the same three files, with the same recorded
    /// lengths and checksums, and as many rows (SPEC-0006-R79). Where the
    /// segment starts is not a part of it, and one without recorded checksums
    /// is the same as none.
    fn same_files(&self, other: &Self) -> bool {
        fn recorded<'a>(segment: &'a Segment, name: &str) -> Option<&'a SegmentArtifact> {
            segment.files.iter().find(|file| file.name == name)
        }
        self.row_count == other.row_count
            && [
                (&self.header, &other.header),
                (&self.rows, &other.rows),
                (&self.codes, &other.codes),
            ]
            .into_iter()
            .all(|(mine, theirs)| {
                let file = recorded(self, mine);
                mine == theirs && file.is_some() && file == recorded(other, theirs)
            })
    }
}

/// First-pass probe width: how many candidates one requested hit keeps.
///
/// The width comes from the backend choice's `config` JSON
/// (`{"probe_multiplier":n,"probe_floor":m}`), is recorded in the component
/// manifest, and is read back from there: a component's read path must not
/// silently ignore the width it was built with (SPEC-0006-R43, ADR-0067).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProbeConfig {
    multiplier: u32,
    floor: u32,
}

impl ProbeConfig {
    /// The shipped width, used when the recipe declares none.
    const DEFAULT: Self = Self {
        multiplier: PROBE_MULTIPLIER as u32,
        floor: PROBE_FLOOR as u32,
    };

    /// A width whose unusable members fall back to the shipped defaults.
    const fn new(multiplier: u32, floor: u32) -> Self {
        Self {
            multiplier: if multiplier == 0 {
                Self::DEFAULT.multiplier
            } else {
                multiplier
            },
            floor,
        }
    }

    /// Parse the backend choice's `config` JSON; unknown keys and a malformed
    /// document keep the shipped defaults.
    pub(crate) fn parse(config: &str) -> Self {
        #[derive(Deserialize)]
        struct ChoiceConfig {
            probe_multiplier: Option<u32>,
            probe_floor: Option<u32>,
        }
        let Ok(config) = serde_json::from_str::<ChoiceConfig>(config) else {
            return Self::DEFAULT;
        };
        Self::new(
            config.probe_multiplier.unwrap_or(Self::DEFAULT.multiplier),
            config.probe_floor.unwrap_or(Self::DEFAULT.floor),
        )
    }

    /// Candidates kept for one request of `limit` hits.
    fn candidates(self, limit: usize) -> usize {
        let multiplier = usize::try_from(self.multiplier).unwrap_or(usize::MAX);
        let floor = usize::try_from(self.floor).unwrap_or(usize::MAX);
        limit
            .saturating_mul(multiplier)
            .max(limit.saturating_add(floor))
    }
}

/// The component manifest (never memory-mapped; replaced by rename).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    backend: String,
    dimension: u32,
    metric: String,
    modality: String,
    space_key_hash: String,
    applied_through: u64,
    probe_multiplier: u32,
    probe_floor: u32,
    segments: Vec<Segment>,
    /// Global row indexes that are tombstoned.
    tombstones: Vec<u64>,
}

impl Manifest {
    fn empty(space: &VectorSpace, probe: ProbeConfig) -> Self {
        Self {
            format: FORMAT_VERSION,
            backend: FLAT_INT8_MMAP.to_string(),
            dimension: space.dimension,
            metric: metric_str(space.metric).to_string(),
            modality: modality_str(space.modality).to_string(),
            space_key_hash: space_hash(&space.space_key),
            applied_through: 0,
            probe_multiplier: probe.multiplier,
            probe_floor: probe.floor,
            segments: Vec::new(),
            tombstones: Vec::new(),
        }
    }

    /// The probe width this component was built with.
    ///
    /// A manifest written before the field carried a real value (or a corrupt
    /// one) falls back to the shipped defaults instead of refusing the read.
    fn probe(&self) -> ProbeConfig {
        ProbeConfig::new(self.probe_multiplier, self.probe_floor)
    }

    fn validate(&self, space: &VectorSpace) -> Result<()> {
        if self.format != FORMAT_VERSION
            || self.backend != FLAT_INT8_MMAP
            || self.dimension != space.dimension
            || self.metric != metric_str(space.metric)
            || self.modality != modality_str(space.modality)
            || self.space_key_hash != space_hash(&space.space_key)
        {
            return Err(StoreError::Corrupt {
                component: seeky_core::StoreComponent::Index,
            });
        }
        Ok(())
    }
}

/// One snapshot header, fixed little-endian.
#[derive(Clone, Copy, Debug)]
struct Header {
    dimension: u32,
    metric: Metric,
    modality: Modality,
    applied_through: u64,
    row_count: u64,
    live_count: u64,
    space_key_hash: [u8; 24],
}

impl Header {
    fn encode(self) -> [u8; HEADER_BYTES] {
        let mut bytes = [0_u8; HEADER_BYTES];
        bytes[0..4].copy_from_slice(MAGIC);
        bytes[4] = FORMAT_VERSION as u8;
        bytes[5] = match self.metric {
            Metric::Dot => 0,
            Metric::Cosine => 1,
        };
        bytes[6] = match self.modality {
            Modality::Text => 0,
            Modality::Image => 1,
        };
        bytes[8..12].copy_from_slice(&self.dimension.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.applied_through.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.row_count.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.live_count.to_le_bytes());
        bytes[40..64].copy_from_slice(&self.space_key_hash);
        bytes
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != HEADER_BYTES || &bytes[0..4] != MAGIC || bytes[4] != FORMAT_VERSION as u8
        {
            return Err(corrupt_index());
        }
        let metric = match bytes[5] {
            0 => Metric::Dot,
            1 => Metric::Cosine,
            _ => return Err(corrupt_index()),
        };
        let modality = match bytes[6] {
            0 => Modality::Text,
            1 => Modality::Image,
            _ => return Err(corrupt_index()),
        };
        let dimension = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let applied_through =
            u64::from_le_bytes(bytes[16..24].try_into().map_err(|_| corrupt_index())?);
        let row_count = u64::from_le_bytes(bytes[24..32].try_into().map_err(|_| corrupt_index())?);
        let live_count = u64::from_le_bytes(bytes[32..40].try_into().map_err(|_| corrupt_index())?);
        let mut space_key_hash = [0_u8; 24];
        space_key_hash.copy_from_slice(&bytes[40..64]);
        Ok(Self {
            dimension,
            metric,
            modality,
            applied_through,
            row_count,
            live_count,
            space_key_hash,
        })
    }
}

/// One decoded row record.
#[derive(Clone, Copy, Debug)]
struct Row {
    unit_id: i64,
    file_id: i64,
    scale: f32,
    norm: f32,
    flags: u32,
}

impl Row {
    fn encode(self) -> [u8; ROW_BYTES] {
        let mut bytes = [0_u8; ROW_BYTES];
        bytes[0..8].copy_from_slice(&self.unit_id.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.file_id.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.scale.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.norm.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.flags.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < ROW_BYTES {
            return Err(corrupt_index());
        }
        let scale = f32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let norm = f32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if !scale.is_finite() || !norm.is_finite() || scale < 0.0 || norm < 0.0 {
            return Err(corrupt_index());
        }
        Ok(Self {
            unit_id: i64::from_le_bytes(bytes[0..8].try_into().map_err(|_| corrupt_index())?),
            file_id: i64::from_le_bytes(bytes[8..16].try_into().map_err(|_| corrupt_index())?),
            scale,
            norm,
            flags: u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
        })
    }

    const fn tombstoned(self) -> bool {
        self.flags & 1 != 0
    }
}

fn corrupt_index() -> StoreError {
    StoreError::Corrupt {
        component: seeky_core::StoreComponent::Index,
    }
}

/// One global row index moved by a merge's dropped dead rows.
fn shifted_global(global: u64, shift: i64) -> u64 {
    let Ok(value) = i64::try_from(global) else {
        return global;
    };
    u64::try_from(value.saturating_add(shift).max(0)).unwrap_or(0)
}

fn metric_str(metric: Metric) -> &'static str {
    match metric {
        Metric::Dot => "dot",
        Metric::Cosine => "cosine",
    }
}

fn modality_str(modality: Modality) -> &'static str {
    match modality {
        Modality::Text => "text",
        Modality::Image => "image",
    }
}

fn space_hash(space_key: &str) -> String {
    blake3::hash(space_key.as_bytes()).to_hex().to_string()
}

fn header_hash(space_key: &str) -> [u8; 24] {
    let hash = blake3::hash(space_key.as_bytes());
    let mut truncated = [0_u8; 24];
    truncated.copy_from_slice(&hash.as_bytes()[..24]);
    truncated
}

fn quantization_scale(values: &[f32]) -> f32 {
    let max_abs = values
        .iter()
        .fold(0.0_f32, |max, value| max.max(value.abs()));
    if max_abs == 0.0 { 1.0 } else { max_abs / 127.0 }
}

fn quantize(values: &[f32], scale: f32) -> Vec<i8> {
    values
        .iter()
        .map(|value| (value / scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

fn norm(values: &[f32]) -> f32 {
    values.iter().map(|value| value * value).sum::<f32>().sqrt()
}

/// Signed dot product of two `i8` slices, 32 lanes at a time.
#[cfg(test)]
#[must_use]
pub(crate) fn dot_i8(left: &[i8], right: &[i8]) -> i32 {
    let mut sum = 0_i32;
    let left_chunks = left.as_chunks::<32>();
    let right_chunks = right.as_chunks::<32>();
    for (left, right) in left_chunks.0.iter().zip(right_chunks.0) {
        let mut lanes = [0_i32; 32];
        for index in 0..32 {
            lanes[index] += i32::from(left[index]) * i32::from(right[index]);
        }
        sum = sum.saturating_add(lanes.into_iter().sum());
    }
    for (left, right) in left_chunks.1.iter().zip(right_chunks.1) {
        sum = sum.saturating_add(i32::from(*left) * i32::from(*right));
    }
    sum
}

/// Dot product of stored code bytes with query `i8` values, without a
/// per-row allocation (the stored file is read as bytes).
fn dot_codes(codes: &[u8], query: &[i8]) -> i32 {
    let mut lanes = [0_i32; 32];
    let stored = codes.as_chunks::<32>();
    let query_chunks = query.as_chunks::<32>();
    for (stored, query) in stored.0.iter().zip(query_chunks.0) {
        for index in 0..32 {
            lanes[index] = lanes[index]
                .saturating_add(i32::from(stored[index] as i8) * i32::from(query[index]));
        }
    }
    let mut sum = lanes.into_iter().sum::<i32>();
    for (stored, query) in stored.1.iter().zip(query_chunks.1) {
        sum = sum.saturating_add(i32::from(*stored as i8) * i32::from(*query));
    }
    sum
}

fn dot_f32(left: &[f32], right: &[f32]) -> f32 {
    let mut sum = 0.0_f32;
    for (left, right) in left.iter().zip(right) {
        sum += left * right;
    }
    sum
}

fn validate_space(
    space: &VectorSpace,
    query: &QueryVector<'_>,
) -> std::result::Result<(), IndexError> {
    if query.space_key != space.space_key {
        return Err(IndexError::SpaceMismatch);
    }
    let got = u32::try_from(query.values.len()).unwrap_or(u32::MAX);
    if got != space.dimension {
        return Err(IndexError::DimensionMismatch {
            expected: space.dimension,
            got,
        });
    }
    if query.values.iter().any(|value| !value.is_finite()) {
        return Err(IndexError::NonFiniteVector);
    }
    Ok(())
}

/// What one scan of the codes looks for.
#[derive(Clone, Copy)]
struct Wanted<'a> {
    codes: &'a [i8],
    scale: f32,
    norm: f32,
    files: Option<&'a FileSet>,
    probe: usize,
}

/// One first-pass candidate; greater means better (score desc, unit asc).
#[derive(Clone, Copy, Debug)]
struct Candidate {
    score: f32,
    unit_id: i64,
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Rank {
        self.score
            .total_cmp(&other.score)
            .then_with(|| other.unit_id.cmp(&self.unit_id))
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Rank> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Candidate {}

fn keep_candidate(
    heap: &mut BinaryHeap<std::cmp::Reverse<Candidate>>,
    candidate: Candidate,
    probe: usize,
) {
    if heap.len() < probe {
        heap.push(std::cmp::Reverse(candidate));
    } else if let Some(mut worst) = heap.peek_mut()
        && candidate > worst.0
    {
        *worst = std::cmp::Reverse(candidate);
    }
}

/// The checked and mapped files of one segment. Snapshots share them.
struct SegmentFiles {
    /// The manifest entry they were opened from.
    entry: Segment,
    rows: ReadOnlyMap,
    codes: ReadOnlyMap,
}

/// One segment of a snapshot.
struct MappedSegment {
    files: Arc<SegmentFiles>,
    row_count: usize,
    base: usize,
}

/// The immutable mapped state of one component manifest.
struct FlatSnapshot {
    segments: Vec<MappedSegment>,
    tombstones: Vec<u64>,
}

/// What the cache holds of one component.
struct CachedComponent {
    /// The mapped segments that a snapshot can take over.
    segments: Vec<Arc<SegmentFiles>>,
    /// The last snapshot and the fingerprint of its manifest.
    snapshot: Option<([u8; 32], Arc<FlatSnapshot>)>,
}

/// Process-wide snapshot cache state, serialized with per-directory and
/// prefix invalidation epochs so an `open` that started before an invalidation
/// cannot re-insert stale mmaps for that directory, while invalidating one
/// directory or shutting down one store never interferes with unrelated ones.
#[derive(Default)]
struct SnapshotCache {
    next_epoch: u64,
    clear_epoch: u64,
    dir_epochs: HashMap<PathBuf, u64>,
    prefix_epochs: HashMap<PathBuf, u64>,
    entries: HashMap<PathBuf, CachedComponent>,
}

impl SnapshotCache {
    fn bump_epoch(&mut self) -> u64 {
        self.next_epoch = self.next_epoch.saturating_add(1);
        self.next_epoch
    }

    fn epoch_for(&self, directory: &Path) -> u64 {
        let mut epoch = self.clear_epoch;
        if let Some(&dir_epoch) = self.dir_epochs.get(directory) {
            epoch = epoch.max(dir_epoch);
        }
        for (prefix, &prefix_epoch) in &self.prefix_epochs {
            if directory.starts_with(prefix) {
                epoch = epoch.max(prefix_epoch);
            }
        }
        epoch
    }

    /// Refuse the snapshots that are being opened for `directory`.
    fn advance(&mut self, directory: &Path) {
        let epoch = self.bump_epoch();
        if self.dir_epochs.len() >= 256 && !self.dir_epochs.contains_key(directory) {
            self.clear_epoch = epoch;
            self.dir_epochs.clear();
        } else {
            self.dir_epochs.insert(directory.to_path_buf(), epoch);
        }
    }

    fn invalidate(&mut self, directory: &Path) {
        self.advance(directory);
        self.entries.remove(directory);
    }

    /// Keep only the segments that `manifest` takes over (SPEC-0006-R79).
    fn publish(&mut self, directory: &Path, manifest: &Manifest) {
        self.advance(directory);
        let Some(cached) = self.entries.get_mut(directory) else {
            return;
        };
        cached.snapshot = None;
        cached.segments.retain(|files| {
            manifest
                .segments
                .iter()
                .any(|segment| files.entry.same_files(segment))
        });
        if cached.segments.is_empty() {
            self.entries.remove(directory);
        }
    }

    fn invalidate_under(&mut self, prefix: &Path) {
        let epoch = self.bump_epoch();
        self.entries.retain(|dir, _| !dir.starts_with(prefix));
        if self.prefix_epochs.len() >= 64 && !self.prefix_epochs.contains_key(prefix) {
            self.clear_epoch = epoch;
            self.prefix_epochs.clear();
        } else {
            self.prefix_epochs.insert(prefix.to_path_buf(), epoch);
        }
    }

    #[cfg(test)]
    fn clear(&mut self) {
        let epoch = self.bump_epoch();
        self.clear_epoch = epoch;
        self.dir_epochs.clear();
        self.prefix_epochs.clear();
        self.entries.clear();
    }

    fn insert_if_current(
        &mut self,
        directory: &Path,
        fingerprint: [u8; 32],
        snapshot: &Arc<FlatSnapshot>,
        observed_epoch: u64,
    ) -> bool {
        if self.epoch_for(directory) != observed_epoch {
            return false;
        }
        if self.entries.len() >= 64 {
            // Keep the cache bounded across many stores/tests; active
            // readers already hold their own `Arc`.
            self.entries.clear();
        }
        self.entries.insert(
            directory.to_path_buf(),
            CachedComponent {
                segments: snapshot
                    .segments
                    .iter()
                    .map(|segment| Arc::clone(&segment.files))
                    .collect(),
                snapshot: Some((fingerprint, Arc::clone(snapshot))),
            },
        );
        true
    }
}

/// Process-wide cache so every read snapshot reuses the same mmaps and sorted
/// tombstones instead of reopening thousands of segment files per query.
fn snapshot_cache() -> &'static Mutex<SnapshotCache> {
    static CACHE: OnceLock<Mutex<SnapshotCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SnapshotCache::default()))
}

/// Capture the current invalidation epoch for `directory` before reading a
/// manifest or mapping segments outside the cache lock.
fn snapshot_cache_epoch(directory: &Path) -> Option<u64> {
    snapshot_cache()
        .lock()
        .ok()
        .map(|cache| cache.epoch_for(directory))
}

/// Insert a freshly built snapshot only if no invalidation covering `directory`
/// occurred since `observed_epoch` was captured.
fn insert_cached_snapshot(
    directory: &Path,
    fingerprint: [u8; 32],
    snapshot: &Arc<FlatSnapshot>,
    observed_epoch: u64,
) -> bool {
    let Ok(mut cache) = snapshot_cache().lock() else {
        return false;
    };
    cache.insert_if_current(directory, fingerprint, snapshot, observed_epoch)
}

/// Drop every handle of a directory that is rebuilt or removed: its file names
/// can come back with other content.
pub(crate) fn invalidate_snapshot_cache(directory: &Path) {
    if let Ok(mut cache) = snapshot_cache().lock() {
        cache.invalidate(directory);
    }
}

/// Let go of what a commit replaced. An open mapping keeps a file from being
/// deleted on Windows, so this comes before the sweep (SPEC-0006-R46).
fn publish_to_snapshot_cache(directory: &Path, manifest: &Manifest) {
    if let Ok(mut cache) = snapshot_cache().lock() {
        cache.publish(directory, manifest);
    }
}

/// Drop every cached mapping under `prefix` when a store shuts down or a
/// rebuild removes its index directory.
///
/// Live read snapshots hold their own `Arc`; this releases mappings owned by
/// that store (which matters on Windows, where an open mapping blocks deletion)
/// without evicting unrelated stores in the same process.
pub(crate) fn invalidate_snapshot_cache_under(prefix: &Path) {
    if let Ok(mut cache) = snapshot_cache().lock() {
        cache.invalidate_under(prefix);
    }
}

/// The component directories whose mappings the snapshot cache still holds.
///
/// Diagnostics and test seam: a directory listed here keeps its payload files
/// mapped after the last read snapshot is dropped, which delays reclamation of
/// a swept or collected component (SPEC-0006-R37, R43).
#[doc(hidden)]
#[must_use]
pub fn cached_snapshot_directories() -> Vec<PathBuf> {
    snapshot_cache()
        .lock()
        .map(|cache| cache.entries.keys().cloned().collect())
        .unwrap_or_default()
}

/// The `flat-int8-mmap` vector index.
pub struct FlatInt8MmapIndex {
    space: VectorSpace,
    descriptor: BackendDescriptor,
    connection: SharedConnection,
    instance_id: i64,
    /// The width recorded in the manifest this snapshot was built from.
    probe_config: ProbeConfig,
    snapshot: Arc<FlatSnapshot>,
}

/// How often one search reads the manifest while commits replace its files.
const MANIFEST_READS: usize = 8;

/// The files that the manifest of `directory` names, mapped.
///
/// A commit writes a new manifest first and then deletes the files that only
/// the old one named. A search that read the old manifest just before misses
/// one of them, so it reads the manifest again. When that one has not changed,
/// the file is really gone.
fn current_snapshot(
    directory: &Path,
    space: &VectorSpace,
    mut read: impl FnMut() -> Result<(Manifest, [u8; 32])>,
) -> std::result::Result<(Arc<FlatSnapshot>, ProbeConfig), IndexError> {
    let mut failed = None;
    for _ in 0..MANIFEST_READS {
        let observed_epoch = snapshot_cache_epoch(directory);
        let (manifest, fingerprint) = read().map_err(|_| corrupt_vectors())?;
        if failed == Some(fingerprint) {
            break;
        }
        manifest.validate(space).map_err(|_| corrupt_vectors())?;
        let mut mapped = Vec::new();
        if let Ok(cache) = snapshot_cache().lock()
            && let Some(cached) = cache.entries.get(directory)
        {
            if let Some((known, snapshot)) = &cached.snapshot
                && *known == fingerprint
            {
                return Ok((Arc::clone(snapshot), manifest.probe()));
            }
            mapped.clone_from(&cached.segments);
        }
        let Ok(snapshot) = map_segments(directory, space, &manifest, &mapped) else {
            failed = Some(fingerprint);
            continue;
        };
        let snapshot = Arc::new(snapshot);
        if let Some(observed_epoch) = observed_epoch {
            insert_cached_snapshot(directory, fingerprint, &snapshot, observed_epoch);
        }
        return Ok((snapshot, manifest.probe()));
    }
    Err(corrupt_vectors())
}

/// The segments that `manifest` names: taken over from `mapped` where they are
/// the same files, and else opened and checked against `space`.
fn map_segments(
    directory: &Path,
    space: &VectorSpace,
    manifest: &Manifest,
    mapped: &[Arc<SegmentFiles>],
) -> std::result::Result<FlatSnapshot, IndexError> {
    let mut tombstones = manifest.tombstones.clone();
    tombstones.sort_unstable();
    let mut segments = Vec::with_capacity(manifest.segments.len());
    let mut expected_base = 0_u64;
    for segment in &manifest.segments {
        if segment.base_row != expected_base {
            return Err(corrupt_vectors());
        }
        expected_base = expected_base.saturating_add(segment.row_count);
        let files = match mapped.iter().find(|files| files.entry.same_files(segment)) {
            Some(files) => Arc::clone(files),
            None => Arc::new(open_segment(directory, space, segment)?),
        };
        segments.push(MappedSegment {
            files,
            row_count: usize::try_from(segment.row_count).unwrap_or(0),
            base: usize::try_from(segment.base_row).unwrap_or(0),
        });
    }
    Ok(FlatSnapshot {
        segments,
        tombstones,
    })
}

#[cfg(test)]
thread_local! {
    /// The segments that this thread opened, for the tests of SPEC-0006-R79.
    static OPENED_SEGMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Map the files of one segment and check its header.
fn open_segment(
    directory: &Path,
    space: &VectorSpace,
    segment: &Segment,
) -> std::result::Result<SegmentFiles, IndexError> {
    #[cfg(test)]
    OPENED_SEGMENTS.set(OPENED_SEGMENTS.get() + 1);
    let count = usize::try_from(segment.row_count).unwrap_or(0);
    let dimension = usize::try_from(space.dimension).unwrap_or(0);
    let rows = ReadOnlyMap::open(
        &directory.join(&segment.rows),
        count.checked_mul(ROW_BYTES).ok_or_else(corrupt_vectors)?,
    )
    .map_err(|_| corrupt_vectors())?;
    let codes = ReadOnlyMap::open(
        &directory.join(&segment.codes),
        count.checked_mul(dimension).ok_or_else(corrupt_vectors)?,
    )
    .map_err(|_| corrupt_vectors())?;
    let header = read_header(&directory.join(&segment.header)).map_err(|_| corrupt_vectors())?;
    if header.dimension != space.dimension
        || header.metric != space.metric
        || header.modality != space.modality
        || header.row_count != segment.row_count
        || header.space_key_hash != header_hash(&space.space_key)
    {
        return Err(corrupt_vectors());
    }
    Ok(SegmentFiles {
        entry: segment.clone(),
        rows,
        codes,
    })
}

fn corrupt_vectors() -> IndexError {
    IndexError::Corrupt {
        kind: IndexKind::Vector,
    }
}

impl FlatInt8MmapIndex {
    /// Open and validate one component directory.
    ///
    /// # Errors
    ///
    /// `IndexError::Corrupt`/`Unavailable` for a missing, truncated, or
    /// mismatched component.
    pub(crate) fn open(
        directory: &Path,
        space: VectorSpace,
        instance_id: i64,
        descriptor: BackendDescriptor,
        connection: SharedConnection,
    ) -> std::result::Result<Self, IndexError> {
        let (snapshot, probe_config) = current_snapshot(directory, &space, || {
            read_manifest_with_fingerprint(directory)
        })?;
        Ok(Self {
            space,
            descriptor,
            connection,
            instance_id,
            probe_config,
            snapshot,
        })
    }

    fn probe(&self, limit: usize) -> usize {
        self.probe_config.candidates(limit)
    }

    fn unit(&self, unit_id: i64) -> UnitRef {
        match self.space.modality {
            Modality::Text => UnitRef::Passage(PassageId(unit_id)),
            Modality::Image => UnitRef::Visual(VisualUnitId(unit_id)),
        }
    }

    fn collect_candidates(
        &self,
        range: std::ops::Range<usize>,
        wanted: Wanted<'_>,
        stopped: impl Fn() -> bool,
    ) -> Vec<Candidate> {
        let dimension = usize::try_from(self.space.dimension).unwrap_or(0);
        let mut heap = BinaryHeap::new();
        let start = u64::try_from(range.start).unwrap_or(u64::MAX);
        let mut tombstone_cursor = self.snapshot.tombstones.partition_point(|row| *row < start);
        'scan: for segment in &self.snapshot.segments {
            let segment_start = segment.base;
            let segment_end = segment.base.saturating_add(segment.row_count);
            if segment_end <= range.start || segment_start >= range.end {
                continue;
            }
            let local_start = range.start.saturating_sub(segment_start);
            let local_end = range.end.min(segment_end).saturating_sub(segment_start);
            let mut block_end = local_start;
            for local in local_start..local_end {
                if local == block_end {
                    if stopped() {
                        break 'scan;
                    }
                    block_end = local.saturating_add(SCAN_BLOCK);
                }
                let global = u64::try_from(segment.base.saturating_add(local)).unwrap_or(u64::MAX);
                while tombstone_cursor < self.snapshot.tombstones.len()
                    && self.snapshot.tombstones[tombstone_cursor] < global
                {
                    tombstone_cursor += 1;
                }
                if self
                    .snapshot
                    .tombstones
                    .get(tombstone_cursor)
                    .is_some_and(|row| *row == global)
                {
                    continue;
                }
                let row_bytes = local.saturating_mul(ROW_BYTES);
                let Some(bytes) = segment
                    .files
                    .rows
                    .bytes()
                    .get(row_bytes..row_bytes + ROW_BYTES)
                else {
                    continue;
                };
                let Ok(row) = Row::decode(bytes) else {
                    continue;
                };
                if row.tombstoned() {
                    continue;
                }
                if let Some(files) = wanted.files
                    && !files.contains(FileId(row.file_id))
                {
                    continue;
                }
                let code_start = local.saturating_mul(dimension);
                let Some(codes) = segment
                    .files
                    .codes
                    .bytes()
                    .get(code_start..code_start + dimension)
                else {
                    continue;
                };
                let dot = dot_codes(codes, wanted.codes) as f32;
                let mut score = dot * row.scale * wanted.scale;
                if self.space.metric == Metric::Cosine {
                    let denominator = row.norm * wanted.norm;
                    score = if denominator == 0.0 {
                        0.0
                    } else {
                        score / denominator
                    };
                }
                if score.is_finite() {
                    keep_candidate(
                        &mut heap,
                        Candidate {
                            score,
                            unit_id: row.unit_id,
                        },
                        wanted.probe,
                    );
                }
            }
        }
        heap.into_sorted_vec()
            .into_iter()
            .map(|std::cmp::Reverse(candidate)| candidate)
            .collect()
    }

    fn rescore(
        &self,
        candidates: &[Candidate],
        query: &QueryVector<'_>,
        files: Option<&FileSet>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let (unit_kind, unit_table) = match self.space.modality {
            Modality::Text => ("passage", "passages"),
            Modality::Image => ("visual", "visual_units"),
        };
        // A row of the mapped files can name the file that had the number of
        // its unit before, so SQLite says whose it is now (SPEC-0006-R83).
        // Only a search that is limited to some files reads the unit's table.
        let (owner, join) = match files {
            Some(_) => (
                "u.file_id",
                format!("JOIN {unit_table} u ON u.id = ve.unit_id"),
            ),
            None => ("NULL", String::new()),
        };
        let mut exact: HashMap<i64, f32> = HashMap::with_capacity(candidates.len());
        let query_norm = match self.space.metric {
            Metric::Dot => 1.0,
            Metric::Cosine => dot_f32(query.values, query.values).sqrt(),
        };
        for chunk in candidates.chunks(500) {
            let units = chunk
                .iter()
                .map(|candidate| candidate.unit_id)
                .collect::<Vec<_>>();
            let placeholders = units.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT ve.unit_id, c.encoding, c.vector, {owner}
                 FROM vector_entries ve
                 JOIN embedding_cache c
                   ON c.space_key = ?1 AND c.embed_key = ve.embed_key
                 {join}
                 WHERE ve.instance_id = ?2 AND ve.unit_kind = ?3
                   AND ve.unit_id IN ({placeholders})"
            );
            let rows = self
                .connection
                .with(|connection| {
                    let mut values: Vec<rusqlite::types::Value> = vec![
                        rusqlite::types::Value::Text(self.space.space_key.clone()),
                        rusqlite::types::Value::Integer(self.instance_id),
                        rusqlite::types::Value::Text(unit_kind.to_string()),
                    ];
                    values.extend(
                        units
                            .iter()
                            .map(|unit| rusqlite::types::Value::Integer(*unit)),
                    );
                    let mut statement =
                        connection.prepare(&sql).map_err(|_| StoreError::Corrupt {
                            component: seeky_core::StoreComponent::Index,
                        })?;
                    let rows = statement
                        .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Vec<u8>>(2)?,
                                row.get::<_, Option<i64>>(3)?,
                            ))
                        })
                        .map_err(|_| StoreError::Corrupt {
                            component: seeky_core::StoreComponent::Index,
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map_err(|_| StoreError::Corrupt {
                            component: seeky_core::StoreComponent::Index,
                        })?;
                    Ok(rows)
                })
                .map_err(|error| match error {
                    StoreError::Cancelled => IndexError::Cancelled,
                    _ => IndexError::Corrupt {
                        kind: IndexKind::Vector,
                    },
                })?;
            for (unit_id, encoding, bytes, file) in rows {
                if let (Some(files), Some(file)) = (files, file)
                    && !files.contains(FileId(file))
                {
                    continue;
                }
                let decoded = codec::decode_cached_vector(&encoding, &bytes, self.space.dimension)
                    .map_err(|_| IndexError::Corrupt {
                        kind: IndexKind::Vector,
                    })?;
                let mut score = dot_f32(&decoded, query.values);
                if self.space.metric == Metric::Cosine {
                    let norm = dot_f32(&decoded, &decoded).sqrt();
                    score = if norm == 0.0 || query_norm == 0.0 {
                        0.0
                    } else {
                        score / (norm * query_norm)
                    };
                }
                if !score.is_finite() {
                    return Err(IndexError::NonFiniteVector);
                }
                exact.insert(unit_id, score);
            }
        }
        let mut hits: Vec<Scored<UnitRef>> = candidates
            .iter()
            .filter_map(|candidate| {
                exact.get(&candidate.unit_id).map(|score| Scored {
                    unit: self.unit(candidate.unit_id),
                    score: *score,
                })
            })
            .collect();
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

impl VectorIndex for FlatInt8MmapIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.space
    }

    /// One pass over the rows of the snapshot, which are mapped: no statement
    /// and no read of the database.
    fn has_vectors(&self, units: &[UnitRef]) -> std::result::Result<Option<Vec<bool>>, IndexError> {
        let mut wanted: Vec<i64> = units
            .iter()
            .filter_map(|unit| unit.passage())
            .map(|passage| passage.0)
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut found = vec![false; wanted.len()];
        let mut left = wanted.len();
        for segment in &self.snapshot.segments {
            if left == 0 || self.connection.is_cancelled() {
                break;
            }
            let rows = segment.files.rows.bytes().as_chunks::<ROW_BYTES>().0;
            for (local, bytes) in rows.iter().take(segment.row_count).enumerate() {
                let Some(Ok(id)) = bytes
                    .first_chunk::<8>()
                    .map(|raw| wanted.binary_search(&i64::from_le_bytes(*raw)))
                else {
                    continue;
                };
                let global = u64::try_from(segment.base.saturating_add(local)).unwrap_or(u64::MAX);
                if found[id]
                    || self.snapshot.tombstones.binary_search(&global).is_ok()
                    || Row::decode(bytes).is_ok_and(Row::tombstoned)
                {
                    continue;
                }
                found[id] = true;
                left -= 1;
            }
        }
        if self.connection.is_cancelled() {
            return Err(IndexError::Cancelled);
        }
        Ok(Some(
            units
                .iter()
                .map(|unit| {
                    unit.passage()
                        .and_then(|id| wanted.binary_search(&id.0).ok())
                        .is_some_and(|at| found[at])
                })
                .collect(),
        ))
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        validate_space(&self.space, query)?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = match filter {
            UnitFilter::All => None,
            UnitFilter::Files(files) => Some(files),
        };
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let query_scale = quantization_scale(query.values);
        let query_codes = quantize(query.values, query_scale);
        let query_norm = norm(query.values);
        let probe = self.probe(limit);
        let wanted = Wanted {
            codes: &query_codes,
            scale: query_scale,
            norm: query_norm,
            files,
            probe,
        };
        let stopped = || self.connection.is_cancelled();
        let total = self
            .snapshot
            .segments
            .iter()
            .map(|segment| segment.row_count)
            .sum::<usize>();
        let mut candidates = if total >= PARALLEL_THRESHOLD {
            let threads = std::thread::available_parallelism()
                .map(std::num::NonZero::get)
                .unwrap_or(1)
                .clamp(1, 4);
            let slab = total.div_ceil(threads);
            let mut merged = Vec::new();
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(threads);
                for thread in 0..threads {
                    let start = thread.saturating_mul(slab);
                    let end = (start.saturating_add(slab)).min(total);
                    if start >= end {
                        continue;
                    }
                    handles.push(
                        scope.spawn(move || self.collect_candidates(start..end, wanted, stopped)),
                    );
                }
                for handle in handles {
                    if let Ok(mut local) = handle.join() {
                        merged.append(&mut local);
                    }
                }
            });
            merged.sort_unstable_by(|left, right| right.cmp(left));
            merged.truncate(probe);
            merged
        } else {
            self.collect_candidates(0..total, wanted, stopped)
        };
        // A scan that was stopped has a part of the candidates only.
        if self.connection.is_cancelled() {
            return Err(IndexError::Cancelled);
        }
        candidates.truncate(probe);
        self.rescore(&candidates, query, files, limit)
    }
}

fn read_manifest(directory: &Path) -> Result<Manifest> {
    read_manifest_with_fingerprint(directory).map(|(manifest, _)| manifest)
}

fn read_manifest_with_fingerprint(directory: &Path) -> Result<(Manifest, [u8; 32])> {
    let bytes =
        std::fs::read(directory.join(MANIFEST)).map_err(|error| StoreError::Io(error.kind()))?;
    let fingerprint = *blake3::hash(&bytes).as_bytes();
    let manifest = serde_json::from_slice(&bytes).map_err(|_| corrupt_index())?;
    Ok((manifest, fingerprint))
}

fn read_header(path: &Path) -> Result<Header> {
    let bytes = std::fs::read(path).map_err(|error| StoreError::Io(error.kind()))?;
    Header::decode(&bytes)
}

fn write_manifest(directory: &Path, manifest: &Manifest) -> Result<()> {
    std::fs::create_dir_all(directory).map_err(|error| StoreError::Io(error.kind()))?;
    let temporary = directory.join("MANIFEST.json.tmp");
    let final_path = directory.join(MANIFEST);
    let json = serde_json::to_vec_pretty(manifest).map_err(|_| corrupt_index())?;
    std::fs::write(&temporary, json).map_err(|error| StoreError::Io(error.kind()))?;
    if let Ok(handle) = std::fs::File::open(&temporary) {
        let _ = handle.sync_all();
    }
    std::fs::rename(&temporary, &final_path).map_err(|error| StoreError::Io(error.kind()))?;
    // A directory fsync is not available on every platform; the file fsync and
    // atomic rename are the durability boundary SQLite and the component share.
    #[cfg(unix)]
    if let Ok(directory) = std::fs::File::open(directory) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Manifest files with their sizes and blake3 checksums, for
/// `GENERATION.json` (SPEC-0006-R19).
///
/// New manifests carry the checksums computed when each segment was written;
/// only a manifest from before that field existed falls back to streaming the
/// payload once.
pub(crate) fn manifest_artifacts(directory: &Path) -> Result<Vec<(String, u64, String)>> {
    let manifest = read_manifest(directory)?;
    let mut files = Vec::with_capacity(manifest.segments.len() * 3);
    for segment in &manifest.segments {
        if segment.files.is_empty() {
            for name in [&segment.header, &segment.rows, &segment.codes] {
                let path = directory.join(name);
                let bytes = std::fs::metadata(&path)
                    .map_err(|error| StoreError::Io(error.kind()))?
                    .len();
                let hash = hash_file(&path)?;
                files.push((name.clone(), bytes, hash));
            }
        } else {
            files.extend(
                segment
                    .files
                    .iter()
                    .map(|file| (file.name.clone(), file.bytes, file.blake3.clone())),
            );
        }
    }
    Ok(files)
}

/// Remove payload files a manifest does not reference.
///
/// Called at startup and after compaction. Missing files are ignored; a
/// Windows reader still mapping an old segment leaves its unlink for the next
/// attempt.
pub(crate) fn sweep_component_orphans(directory: &Path) {
    let Ok(manifest) = read_manifest(directory) else {
        return;
    };
    let referenced: HashSet<&str> = manifest
        .segments
        .iter()
        .flat_map(|segment| {
            [
                segment.header.as_str(),
                segment.rows.as_str(),
                segment.codes.as_str(),
            ]
        })
        .collect();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name == MANIFEST {
            continue;
        }
        if name == "MANIFEST.json.tmp" || (name.starts_with("v") && name.ends_with(".tmp")) {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        if name.starts_with('v') && !referenced.contains(name.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether one artifact still has its recorded length and checksum.
///
/// Streaming avoids loading a multi-hundred-megabyte `codes` file into heap
/// during startup and promotion checks.
pub(crate) fn artifact_matches(path: &Path, bytes: u64, expected: &str) -> bool {
    artifact_matches_unless(path, bytes, expected, &|| false) == Some(true)
}

/// What a look at the segment files of one component found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SegmentCheck {
    Sound,
    /// No readable manifest, or a file it names is not there.
    Missing,
    /// A file does not have its recorded length or checksum.
    Damaged,
    Cancelled,
}

/// Whether every file the manifest names is there with its recorded length.
/// Reads no payload.
pub(crate) fn segments_present(directory: &Path) -> SegmentCheck {
    let Ok(manifest) = read_manifest(directory) else {
        return SegmentCheck::Missing;
    };
    for segment in &manifest.segments {
        for name in [&segment.header, &segment.rows, &segment.codes] {
            let Ok(metadata) = std::fs::metadata(directory.join(name)) else {
                return SegmentCheck::Missing;
            };
            let recorded = segment.files.iter().find(|file| &file.name == name);
            if recorded.is_some_and(|file| file.bytes != metadata.len()) {
                return SegmentCheck::Damaged;
            }
        }
    }
    SegmentCheck::Sound
}

/// Check every file the manifest names against its recorded checksum.
///
/// A segment from before checksums were recorded is checked for presence only;
/// its next merge records them.
///
/// The caller makes sure that no commit merges segments meanwhile, so a file
/// that the manifest names stays as it is during the pass.
pub(crate) fn verify_segments(directory: &Path, cancelled: &dyn Fn() -> bool) -> SegmentCheck {
    let present = segments_present(directory);
    let Ok(manifest) = read_manifest(directory) else {
        return SegmentCheck::Missing;
    };
    if present != SegmentCheck::Sound {
        return present;
    }
    for file in manifest.segments.iter().flat_map(|segment| &segment.files) {
        let path = directory.join(&file.name);
        match artifact_matches_unless(&path, file.bytes, &file.blake3, cancelled) {
            Some(true) => {}
            Some(false) => return SegmentCheck::Damaged,
            None => return SegmentCheck::Cancelled,
        }
    }
    SegmentCheck::Sound
}

/// [`artifact_matches`], or `None` when `cancelled` ended it.
fn artifact_matches_unless(
    path: &Path,
    bytes: u64,
    expected: &str,
    cancelled: &dyn Fn() -> bool,
) -> Option<bool> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return Some(false);
    };
    if metadata.len() != bytes {
        return Some(false);
    }
    let Ok(file) = std::fs::File::open(path) else {
        return Some(false);
    };
    let mut reader = BufReader::new(file);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancelled() {
            return None;
        }
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                hasher.update(&buffer[..read]);
            }
            Err(_) => return Some(false),
        }
    }
    Some(hasher.finalize().to_hex().as_str() == expected)
}

fn hash_file(path: &Path) -> Result<String> {
    let file = std::fs::File::open(path).map_err(|error| StoreError::Io(error.kind()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| StoreError::Io(error.kind()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// One write-side row waiting for the next commit.
#[derive(Clone, Debug)]
struct PendingRow {
    unit_id: i64,
    file_id: i64,
    scale: f32,
    norm: f32,
    codes: Vec<i8>,
}

/// Writer for one `flat-int8-mmap` component.
pub(crate) struct FlatInt8MmapWriter {
    directory: PathBuf,
    manifest: Manifest,
    space_key: String,
    next_seq: u64,
    total_rows: u64,
    live_count: u64,
    unit_rows: HashMap<i64, u64>,
    pending: Vec<PendingRow>,
    pending_positions: HashMap<i64, usize>,
}

impl FlatInt8MmapWriter {
    /// Open an existing component or create an empty one.
    pub(crate) fn open(directory: &Path, space: &VectorSpace) -> Result<Self> {
        Self::open_with_probe(directory, space, ProbeConfig::DEFAULT)
    }

    /// Open a component, recording `probe` when it has to be created or
    /// updating the in-memory manifest width when it differs from `probe` so
    /// the next commit persists the configured probe width.
    pub(crate) fn open_with_probe(
        directory: &Path,
        space: &VectorSpace,
        probe: ProbeConfig,
    ) -> Result<Self> {
        let manifest = match read_manifest(directory) {
            Ok(mut manifest) => {
                manifest.validate(space)?;
                if manifest.probe_multiplier != probe.multiplier
                    || manifest.probe_floor != probe.floor
                {
                    manifest.probe_multiplier = probe.multiplier;
                    manifest.probe_floor = probe.floor;
                }
                manifest
            }
            Err(StoreError::Io(std::io::ErrorKind::NotFound)) => Manifest::empty(space, probe),
            Err(error) => return Err(error),
        };
        let mut writer = Self {
            directory: directory.to_path_buf(),
            space_key: space.space_key.clone(),
            next_seq: manifest
                .segments
                .iter()
                .map(|segment| segment.seq.saturating_add(1))
                .max()
                .unwrap_or(0),
            total_rows: manifest
                .segments
                .iter()
                .map(|segment| segment.row_count)
                .sum(),
            live_count: 0,
            unit_rows: HashMap::new(),
            pending: Vec::new(),
            pending_positions: HashMap::new(),
            manifest,
        };
        writer.load_rows()?;
        writer.sweep_unreferenced();
        Ok(writer)
    }

    fn load_rows(&mut self) -> Result<()> {
        let tombstones: HashSet<u64> = self.manifest.tombstones.iter().copied().collect();
        let dimension = usize::try_from(self.manifest.dimension).unwrap_or(0);
        for segment in &self.manifest.segments {
            let rows_path = self.directory.join(&segment.rows);
            let codes_path = self.directory.join(&segment.codes);
            let expected_rows = usize::try_from(segment.row_count)
                .unwrap_or(0)
                .saturating_mul(ROW_BYTES);
            let expected_codes = usize::try_from(segment.row_count)
                .unwrap_or(0)
                .saturating_mul(dimension);
            let rows_len = std::fs::metadata(&rows_path)
                .map_err(|error| StoreError::Io(error.kind()))?
                .len();
            let codes_len = std::fs::metadata(&codes_path)
                .map_err(|error| StoreError::Io(error.kind()))?
                .len();
            if rows_len < u64::try_from(expected_rows).unwrap_or(u64::MAX)
                || codes_len < u64::try_from(expected_codes).unwrap_or(u64::MAX)
            {
                return Err(corrupt_index());
            }
            let mut reader = BufReader::new(
                std::fs::File::open(&rows_path).map_err(|error| StoreError::Io(error.kind()))?,
            );
            let mut record = [0_u8; ROW_BYTES];
            for local in 0..usize::try_from(segment.row_count).unwrap_or(0) {
                reader
                    .read_exact(&mut record)
                    .map_err(|error| StoreError::Io(error.kind()))?;
                let global = segment
                    .base_row
                    .saturating_add(u64::try_from(local).unwrap_or(u64::MAX));
                if tombstones.contains(&global) {
                    continue;
                }
                let row = Row::decode(&record)?;
                if row.tombstoned() {
                    continue;
                }
                self.unit_rows.insert(row.unit_id, global);
            }
        }
        self.live_count = u64::try_from(self.unit_rows.len()).unwrap_or(u64::MAX);
        Ok(())
    }

    /// Remove files a crashed or superseded manifest no longer references.
    ///
    /// A failed unlink (for example a Windows reader still mapping the old
    /// snapshot) is left for the next writer open instead of failing the commit.
    fn sweep_unreferenced(&self) {
        sweep_component_orphans(&self.directory);
    }

    /// Insert or replace one vector.
    pub(crate) fn upsert(
        &mut self,
        unit: UnitRef,
        file: FileId,
        values: &[f32],
        space_key: &str,
    ) -> Result<()> {
        if space_key != self.space_key {
            return Err(StoreError::Index(IndexError::SpaceMismatch));
        }
        let dimension = usize::try_from(self.manifest.dimension).unwrap_or(0);
        if values.len() != dimension {
            return Err(StoreError::Index(IndexError::DimensionMismatch {
                expected: self.manifest.dimension,
                got: u32::try_from(values.len()).unwrap_or(u32::MAX),
            }));
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(StoreError::Index(IndexError::NonFiniteVector));
        }
        let scale = quantization_scale(values);
        let pending = PendingRow {
            unit_id: unit.id(),
            file_id: file.0,
            scale,
            norm: norm(values),
            codes: quantize(values, scale),
        };
        // Replacing a row already buffered by this batch keeps its slot; the
        // position map makes a rebuild's million upserts O(1) each.
        if let Some(position) = self.pending_positions.get(&unit.id()).copied() {
            self.pending[position] = pending;
            return Ok(());
        }
        if let Some(previous) = self.unit_rows.remove(&unit.id()) {
            self.manifest.tombstones.push(previous);
            self.live_count = self.live_count.saturating_sub(1);
        }
        self.pending_positions.insert(unit.id(), self.pending.len());
        self.pending.push(pending);
        self.live_count = self.live_count.saturating_add(1);
        Ok(())
    }

    /// Tombstone one unit.
    pub(crate) fn delete(&mut self, unit: UnitRef) {
        if let Some(previous) = self.unit_rows.remove(&unit.id()) {
            self.manifest.tombstones.push(previous);
            self.live_count = self.live_count.saturating_sub(1);
        }
        if let Some(position) = self.pending_positions.remove(&unit.id()) {
            let _ = self.pending.swap_remove(position);
            if let Some(moved) = self.pending.get(position) {
                self.pending_positions.insert(moved.unit_id, position);
            }
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    /// Publish pending rows and tombstones through a new manifest.
    pub(crate) fn commit(&mut self, through: ChangeSeq) -> Result<()> {
        self.commit_inner(through, true)
    }

    /// Flush one bounded rebuild batch without paying for compaction yet.
    pub(crate) fn commit_batch(&mut self, through: ChangeSeq) -> Result<()> {
        self.commit_inner(through, false)
    }

    fn commit_inner(&mut self, through: ChangeSeq, allow_compaction: bool) -> Result<()> {
        if !self.pending.is_empty() {
            let seq = self.next_seq;
            self.next_seq = self.next_seq.saturating_add(1);
            let base = self.total_rows;
            let dimension = usize::try_from(self.manifest.dimension).unwrap_or(0);
            let mut rows = Vec::with_capacity(self.pending.len().saturating_mul(ROW_BYTES));
            let mut codes = Vec::with_capacity(self.pending.len().saturating_mul(dimension));
            let pending = std::mem::take(&mut self.pending);
            self.pending_positions.clear();
            for (index, pending) in pending.iter().enumerate() {
                let global = base.saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
                let row = Row {
                    unit_id: pending.unit_id,
                    file_id: pending.file_id,
                    scale: pending.scale,
                    norm: pending.norm,
                    flags: 0,
                };
                rows.extend_from_slice(&row.encode());
                codes.extend(pending.codes.iter().map(|value| *value as u8));
                self.unit_rows.insert(pending.unit_id, global);
            }
            let header = Header {
                dimension: self.manifest.dimension,
                metric: metric_from_str(&self.manifest.metric),
                modality: modality_from_str(&self.manifest.modality),
                applied_through: through.0,
                row_count: u64::try_from(pending.len()).unwrap_or(u64::MAX),
                live_count: self.live_count,
                space_key_hash: header_hash(&self.space_key),
            };
            let header_name = format!("v{seq}.header");
            let rows_name = format!("v{seq}.rows");
            let codes_name = format!("v{seq}.codes");
            let header_file = write_file(&self.directory, &header_name, &header.encode())?;
            let rows_file = write_file(&self.directory, &rows_name, &rows)?;
            let codes_file = write_file(&self.directory, &codes_name, &codes)?;
            let row_count = u64::try_from(pending.len()).unwrap_or(u64::MAX);
            self.manifest.segments.push(Segment {
                seq,
                header: header_name,
                rows: rows_name,
                codes: codes_name,
                row_count,
                base_row: base,
                files: vec![header_file, rows_file, codes_file],
            });
            self.total_rows = self.total_rows.saturating_add(row_count);
        }
        self.manifest.tombstones.sort_unstable();
        self.manifest.tombstones.dedup();
        self.manifest.applied_through = through.0;
        if allow_compaction {
            if self.should_collapse() {
                // Heavy tombstone pressure is worth one full rewrite; the
                // tiered merge below never removes enough dead rows alone.
                self.compact()?;
            } else {
                while self.should_merge_tier() {
                    if !self.merge_smallest_tier()? {
                        break;
                    }
                }
            }
        }
        write_manifest(&self.directory, &self.manifest)?;
        // The manifest is durable before any payload is unlinked; a crash leaves
        // only unreferenced files, which the next writer open sweeps.
        //
        // The cache lets go of the segments that this commit retired; live
        // readers hold their own `Arc`, and a later sweep deletes what they
        // still map.
        publish_to_snapshot_cache(&self.directory, &self.manifest);
        self.sweep_unreferenced();
        Ok(())
    }

    /// Whether a commit should merge one size tier: the segment count stays
    /// bounded while only the segments a merge rewrites cheaply are touched.
    fn should_merge_tier(&self) -> bool {
        self.manifest.segments.len() > MAX_SEGMENTS
    }

    /// Whether the dead rows dominate enough to rewrite the whole component.
    ///
    /// A collapse costs one full rewrite of the live set, so it is deferred
    /// until the tombstones are a fifth of the rows and either dominate a large
    /// component or already forced more segments than a tiered merge allows.
    fn should_collapse(&self) -> bool {
        let tombstones = u64::try_from(self.manifest.tombstones.len()).unwrap_or(u64::MAX);
        tombstones > 0
            && self.total_rows > 0
            && tombstones.saturating_mul(5) > self.total_rows
            && (tombstones >= MIN_COLLAPSE_TOMBSTONES || self.should_merge_tier())
    }

    /// Merge the contiguous run of smallest segments that share a size tier.
    ///
    /// Size-tiered compaction keeps a bulk load at O(N log N) payload bytes: a
    /// segment is only ever rewritten with others of about its own size, so no
    /// row is rewritten by every following commit. Returns whether a merge
    /// happened; the caller repeats while the count is above the bound.
    fn merge_smallest_tier(&mut self) -> Result<bool> {
        let segments = self.manifest.segments.len();
        if segments < 2 {
            return Ok(false);
        }
        let smallest = self
            .manifest
            .segments
            .iter()
            .enumerate()
            .min_by_key(|(_, segment)| segment.row_count)
            .map(|(index, _)| index)
            .unwrap_or(0);
        let smallest_rows = self.manifest.segments[smallest].row_count;
        let mut limit = smallest_rows
            .saturating_mul(TIER_FACTOR)
            .max(smallest_rows.saturating_add(1));
        loop {
            let (start, end) = self.tier_run(smallest, limit);
            if end > start {
                self.merge_segments(start, end)?;
                return Ok(true);
            }
            // Widen the tier until it holds a second segment, so the count
            // always falls; the last resort is the whole component.
            if limit >= self.total_rows {
                self.merge_segments(0, segments - 1)?;
                return Ok(true);
            }
            limit = limit.saturating_mul(TIER_FACTOR);
        }
    }

    /// The contiguous run around `anchor` whose rows stay below `limit`.
    fn tier_run(&self, anchor: usize, limit: u64) -> (usize, usize) {
        let mut start = anchor;
        while start > 0 && self.manifest.segments[start - 1].row_count < limit {
            start -= 1;
        }
        let mut end = anchor;
        while end + 1 < self.manifest.segments.len()
            && self.manifest.segments[end + 1].row_count < limit
        {
            end += 1;
        }
        (start, end)
    }

    /// Rewrite the live rows of `start..=end` into one segment in their place.
    ///
    /// The run is replaced in position, so the rows before it keep their global
    /// indexes; the merged rows take the run's first base and the segments
    /// after it shift by the dead rows the merge dropped. Unit positions and
    /// tombstones move with them.
    fn merge_segments(&mut self, start: usize, end: usize) -> Result<()> {
        let dimension = usize::try_from(self.manifest.dimension).unwrap_or(0);
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let rows_name = format!("v{seq}.rows");
        let codes_name = format!("v{seq}.codes");
        let base = self
            .manifest
            .segments
            .get(start)
            .map(|segment| segment.base_row)
            .ok_or_else(corrupt_index)?;
        let tombstones: HashSet<u64> = self.manifest.tombstones.iter().copied().collect();
        let mut rows_writer: Option<StreamingFile> = None;
        let mut codes_writer: Option<StreamingFile> = None;
        let mut live = 0_u64;
        let mut removed = 0_u64;
        let mut merged_units: Vec<(i64, u64)> = Vec::new();
        for index in start..=end {
            removed = removed.saturating_add(self.manifest.segments[index].row_count);
            let rows_path = self.directory.join(&self.manifest.segments[index].rows);
            let codes_path = self.directory.join(&self.manifest.segments[index].codes);
            let segment_base = self.manifest.segments[index].base_row;
            let row_count = usize::try_from(self.manifest.segments[index].row_count).unwrap_or(0);
            let mut rows = BufReader::new(
                std::fs::File::open(&rows_path).map_err(|error| StoreError::Io(error.kind()))?,
            );
            let mut codes = BufReader::new(
                std::fs::File::open(&codes_path).map_err(|error| StoreError::Io(error.kind()))?,
            );
            let mut record = [0_u8; ROW_BYTES];
            let mut code = vec![0_u8; dimension];
            for local in 0..row_count {
                rows.read_exact(&mut record)
                    .map_err(|error| StoreError::Io(error.kind()))?;
                codes
                    .read_exact(&mut code)
                    .map_err(|error| StoreError::Io(error.kind()))?;
                let global = segment_base.saturating_add(u64::try_from(local).unwrap_or(u64::MAX));
                if tombstones.contains(&global) {
                    continue;
                }
                let row = Row::decode(&record)?;
                if row.tombstoned() {
                    continue;
                }
                if rows_writer.is_none() {
                    rows_writer = Some(StreamingFile::new(&self.directory, &rows_name)?);
                    codes_writer = Some(StreamingFile::new(&self.directory, &codes_name)?);
                }
                if let Some(writer) = rows_writer.as_mut() {
                    writer.write(&record)?;
                }
                if let Some(writer) = codes_writer.as_mut() {
                    writer.write(&code)?;
                }
                merged_units.push((row.unit_id, base.saturating_add(live)));
                live = live.saturating_add(1);
            }
        }
        let mut replacement = Vec::new();
        if live > 0 {
            let rows_file = rows_writer.ok_or_else(corrupt_index)?.finish()?;
            let codes_file = codes_writer.ok_or_else(corrupt_index)?.finish()?;
            let header_name = format!("v{seq}.header");
            let header = Header {
                dimension: self.manifest.dimension,
                metric: metric_from_str(&self.manifest.metric),
                modality: modality_from_str(&self.manifest.modality),
                applied_through: self.manifest.applied_through,
                row_count: live,
                live_count: live,
                space_key_hash: header_hash(&self.space_key),
            };
            let header_file = write_file(&self.directory, &header_name, &header.encode())?;
            replacement.push(Segment {
                seq,
                header: header_name,
                rows: rows_name,
                codes: codes_name,
                row_count: live,
                base_row: base,
                files: vec![header_file, rows_file, codes_file],
            });
        }
        self.manifest.segments.splice(start..=end, replacement);
        let mut cursor = base;
        for segment in self.manifest.segments.iter_mut().skip(start) {
            segment.base_row = cursor;
            cursor = cursor.saturating_add(segment.row_count);
        }
        // Every row after the run moves down by the dead rows the merge
        // dropped; the merged rows already carry their new positions.
        let run_end = base.saturating_add(removed);
        let shift =
            i64::try_from(live).unwrap_or(i64::MAX) - i64::try_from(removed).unwrap_or(i64::MAX);
        for (unit, global) in merged_units {
            self.unit_rows.insert(unit, global);
        }
        if shift != 0 {
            for global in self.unit_rows.values_mut() {
                if *global >= run_end {
                    *global = shifted_global(*global, shift);
                }
            }
        }
        // A tombstone the merge consumed is gone; one after the run moves with
        // its row. Tombstones before the run are untouched.
        let mut remaining = Vec::with_capacity(self.manifest.tombstones.len());
        for row in &self.manifest.tombstones {
            if *row < base {
                remaining.push(*row);
            } else if *row >= run_end {
                remaining.push(shifted_global(*row, shift));
            }
        }
        self.manifest.tombstones = remaining;
        self.total_rows = self.total_rows.saturating_sub(removed).saturating_add(live);
        Ok(())
    }

    /// Rewrite live rows into one segment without holding the corpus in heap.
    ///
    /// Old payload files stay until the new manifest is written; the caller's
    /// post-manifest sweep removes them, and startup removes any that a Windows
    /// reader still had mapped.
    fn compact(&mut self) -> Result<()> {
        let dimension = usize::try_from(self.manifest.dimension).unwrap_or(0);
        let tombstones: HashSet<u64> = self.manifest.tombstones.iter().copied().collect();
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let rows_name = format!("v{seq}.rows");
        let codes_name = format!("v{seq}.codes");
        let mut rows_writer: Option<StreamingFile> = None;
        let mut codes_writer: Option<StreamingFile> = None;
        let mut live = 0_u64;
        let mut new_unit_rows = HashMap::new();
        for segment in &self.manifest.segments {
            let rows_path = self.directory.join(&segment.rows);
            let codes_path = self.directory.join(&segment.codes);
            let mut rows = BufReader::new(
                std::fs::File::open(&rows_path).map_err(|error| StoreError::Io(error.kind()))?,
            );
            let mut codes = BufReader::new(
                std::fs::File::open(&codes_path).map_err(|error| StoreError::Io(error.kind()))?,
            );
            let mut record = [0_u8; ROW_BYTES];
            let mut code = vec![0_u8; dimension];
            for local in 0..usize::try_from(segment.row_count).unwrap_or(0) {
                rows.read_exact(&mut record)
                    .map_err(|error| StoreError::Io(error.kind()))?;
                codes
                    .read_exact(&mut code)
                    .map_err(|error| StoreError::Io(error.kind()))?;
                let global = segment
                    .base_row
                    .saturating_add(u64::try_from(local).unwrap_or(u64::MAX));
                if tombstones.contains(&global) {
                    continue;
                }
                let row = Row::decode(&record)?;
                if row.tombstoned() {
                    continue;
                }
                if rows_writer.is_none() {
                    rows_writer = Some(StreamingFile::new(&self.directory, &rows_name)?);
                    codes_writer = Some(StreamingFile::new(&self.directory, &codes_name)?);
                }
                if let Some(writer) = rows_writer.as_mut() {
                    writer.write(&record)?;
                }
                if let Some(writer) = codes_writer.as_mut() {
                    writer.write(&code)?;
                }
                new_unit_rows.insert(row.unit_id, live);
                live = live.saturating_add(1);
            }
        }
        let mut new_segments = Vec::new();
        if live > 0 {
            let rows_file = rows_writer.ok_or_else(corrupt_index)?.finish()?;
            let codes_file = codes_writer.ok_or_else(corrupt_index)?.finish()?;
            let header_name = format!("v{seq}.header");
            let header = Header {
                dimension: self.manifest.dimension,
                metric: metric_from_str(&self.manifest.metric),
                modality: modality_from_str(&self.manifest.modality),
                applied_through: self.manifest.applied_through,
                row_count: live,
                live_count: live,
                space_key_hash: header_hash(&self.space_key),
            };
            let header_file = write_file(&self.directory, &header_name, &header.encode())?;
            new_segments.push(Segment {
                seq,
                header: header_name,
                rows: rows_name,
                codes: codes_name,
                row_count: live,
                base_row: 0,
                files: vec![header_file, rows_file, codes_file],
            });
        }
        self.manifest.segments = new_segments;
        self.unit_rows = new_unit_rows;
        self.manifest.tombstones.clear();
        self.total_rows = live;
        self.live_count = live;
        // Old payloads are intentionally not unlinked here; the caller sweeps
        // them only after the new manifest is durable.
        Ok(())
    }
}

fn metric_from_str(value: &str) -> Metric {
    if value == "cosine" {
        Metric::Cosine
    } else {
        Metric::Dot
    }
}

fn modality_from_str(value: &str) -> Modality {
    if value == "image" {
        Modality::Image
    } else {
        Modality::Text
    }
}

fn write_file(directory: &Path, name: &str, bytes: &[u8]) -> Result<SegmentArtifact> {
    std::fs::create_dir_all(directory).map_err(|error| StoreError::Io(error.kind()))?;
    let path = directory.join(name);
    let temporary = directory.join(format!("{name}.tmp"));
    std::fs::write(&temporary, bytes).map_err(|error| StoreError::Io(error.kind()))?;
    if let Ok(handle) = std::fs::File::open(&temporary) {
        let _ = handle.sync_all();
    }
    std::fs::rename(&temporary, &path).map_err(|error| StoreError::Io(error.kind()))?;
    Ok(SegmentArtifact {
        name: name.to_string(),
        bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        blake3: crate::hash_key(bytes),
    })
}

/// One streamed segment payload, hashed and synced before its final rename.
struct StreamingFile {
    directory: PathBuf,
    name: String,
    temporary: PathBuf,
    file: std::io::BufWriter<std::fs::File>,
    hasher: blake3::Hasher,
    bytes: u64,
}

impl StreamingFile {
    fn new(directory: &Path, name: &str) -> Result<Self> {
        std::fs::create_dir_all(directory).map_err(|error| StoreError::Io(error.kind()))?;
        let temporary = directory.join(format!("{name}.tmp"));
        let file = std::fs::File::create(&temporary)
            .map(std::io::BufWriter::new)
            .map_err(|error| StoreError::Io(error.kind()))?;
        Ok(Self {
            directory: directory.to_path_buf(),
            name: name.to_string(),
            temporary,
            file,
            hasher: blake3::Hasher::new(),
            bytes: 0,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.file
            .write_all(bytes)
            .map_err(|error| StoreError::Io(error.kind()))?;
        self.hasher.update(bytes);
        self.bytes = self
            .bytes
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        Ok(())
    }

    fn finish(mut self) -> Result<SegmentArtifact> {
        self.file
            .flush()
            .map_err(|error| StoreError::Io(error.kind()))?;
        self.file
            .get_ref()
            .sync_all()
            .map_err(|error| StoreError::Io(error.kind()))?;
        let path = self.directory.join(&self.name);
        std::fs::rename(&self.temporary, &path).map_err(|error| StoreError::Io(error.kind()))?;
        Ok(SegmentArtifact {
            name: self.name,
            bytes: self.bytes,
            blake3: self.hasher.finalize().to_hex().to_string(),
        })
    }
}

/// The store's external-applier implementation for `flat-int8-mmap`.
///
/// It owns one writer per instance, fetches exact vectors from
/// `embedding_cache`, and rebuilds a missing or corrupt component from SQLite.
type FetchedVectors = HashMap<(bool, i64), (FileId, Vec<f32>)>;

pub(crate) struct FlatInt8MmapApplier {
    index_dir: PathBuf,
    database: PathBuf,
    writers: Mutex<HashMap<i64, FlatInt8MmapWriter>>,
    /// One read connection reused by every commit batch. A fresh
    /// `Connection::open_with_flags` per batch rebuilt the WAL index and the
    /// schema cache on every semantic commit, which dominated the apply cost.
    reader: Mutex<Option<Connection>>,
    /// Whether commits may merge segments. A merge copies its inputs and gives
    /// the copy a fresh checksum, so it would hide damage that the checksum pass
    /// of this open has not looked for yet (SPEC-0006-R61).
    compaction: AtomicBool,
    /// Ends a running rebuild of an invalid instance.
    cancelled: AtomicBool,
}

impl FlatInt8MmapApplier {
    pub(crate) fn new(index_dir: PathBuf, database: PathBuf, verified: bool) -> Self {
        Self {
            index_dir,
            database,
            writers: Mutex::new(HashMap::new()),
            reader: Mutex::new(None),
            compaction: AtomicBool::new(verified),
            cancelled: AtomicBool::new(false),
        }
    }

    /// Run one read on the pooled connection, opening it on first use.
    ///
    /// The connection is read-only and each query is its own read transaction,
    /// so it sees every commit the writer has made since the last call.
    fn with_reader<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut slot = self.reader.lock().map_err(|_| StoreError::WriterClosed)?;
        if slot.is_none() {
            let connection =
                Connection::open_with_flags(&self.database, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(crate::error::sqlite_to_store_error)?;
            connection
                .busy_timeout(std::time::Duration::from_secs(5))
                .map_err(crate::error::sqlite_to_store_error)?;
            *slot = Some(connection);
        }
        let connection = slot.as_ref().ok_or(StoreError::WriterClosed)?;
        run(connection)
    }

    /// The probe width the instance's generation recipe declares.
    ///
    /// A missing or unreadable recipe keeps the shipped defaults instead of
    /// failing the apply: the recipe is only a tuning input here.
    fn probe_config(&self, conn: &Connection, instance_id: i64, modality: Modality) -> ProbeConfig {
        let recipe: Option<String> = conn
            .query_row(
                "SELECT g.recipe FROM generations g
                 JOIN generation_components gc ON gc.generation_id = g.id
                 WHERE gc.instance_id = ?1
                 ORDER BY g.id DESC LIMIT 1",
                params![instance_id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        let Some(recipe) = recipe else {
            return ProbeConfig::DEFAULT;
        };
        let Ok(recipe) = serde_json::from_str::<seeky_core::GenerationRecipe>(&recipe) else {
            return ProbeConfig::DEFAULT;
        };
        recipe
            .vectors
            .iter()
            .find(|choice| choice.backend.backend == FLAT_INT8_MMAP && choice.modality == modality)
            .or_else(|| {
                recipe
                    .vectors
                    .iter()
                    .find(|choice| choice.backend.backend == FLAT_INT8_MMAP)
            })
            .map_or(ProbeConfig::DEFAULT, |choice| {
                ProbeConfig::parse(&choice.backend.config)
            })
    }

    fn instance(&self, conn: &Connection, instance_id: i64) -> Result<InstanceMeta> {
        conn.query_row(
            "SELECT backend, dimension, encoding, metric, modality, space_key, parity_group,
                    location
             FROM index_instances WHERE id = ?1",
            params![instance_id],
            |row| {
                Ok(InstanceMeta {
                    backend: row.get(0)?,
                    dimension: row.get(1)?,
                    encoding: row.get(2)?,
                    metric: row.get(3)?,
                    modality: row.get(4)?,
                    space_key: row.get(5)?,
                    parity_group: row.get(6)?,
                    location: row.get(7)?,
                })
            },
        )
        .optional()
        .map_err(crate::error::sqlite_to_store_error)?
        .ok_or(StoreError::NotFound(seeky_core::EntityKind::Instance))
    }

    fn writer_for(
        &self,
        instance: &InstanceMeta,
        probe: ProbeConfig,
    ) -> Result<FlatInt8MmapWriter> {
        let space = instance.space();
        let directory = self.index_dir.join(&instance.location);
        FlatInt8MmapWriter::open_with_probe(&directory, &space, probe)
    }

    fn fetch_vectors(
        &self,
        conn: &Connection,
        instance_id: i64,
        entries: &[OutboxEntry],
        dimension: u32,
    ) -> Result<FetchedVectors> {
        let mut fetched = HashMap::new();
        for (kind, unit_kind, table) in [
            (UnitKind::Passage, "passage", "passages"),
            (UnitKind::Visual, "visual", "visual_units"),
        ] {
            let ids: Vec<i64> = entries
                .iter()
                .filter(|entry| entry.upsert && entry.unit_kind == kind)
                .map(|entry| entry.unit_id)
                .collect();
            for chunk in ids.chunks(500) {
                let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT ve.unit_id, c.encoding, c.vector, u.file_id
                     FROM vector_entries ve
                     JOIN embedding_cache c ON c.embed_key = ve.embed_key
                     JOIN {table} u ON u.id = ve.unit_id
                     WHERE ve.instance_id = ?1 AND ve.unit_kind = ?2
                       AND ve.unit_id IN ({placeholders})
                       AND c.space_key = (
                         SELECT space_key FROM index_instances WHERE id = ?1)"
                );
                let mut values: Vec<rusqlite::types::Value> = vec![
                    rusqlite::types::Value::Integer(instance_id),
                    rusqlite::types::Value::Text(unit_kind.to_string()),
                ];
                values.extend(
                    chunk
                        .iter()
                        .map(|unit| rusqlite::types::Value::Integer(*unit)),
                );
                let mut statement = conn
                    .prepare(&sql)
                    .map_err(crate::error::sqlite_to_store_error)?;
                let rows = statement
                    .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Vec<u8>>(2)?,
                            row.get::<_, i64>(3)?,
                        ))
                    })
                    .map_err(crate::error::sqlite_to_store_error)?;
                for row in rows {
                    let (unit, encoding, bytes, file) =
                        row.map_err(crate::error::sqlite_to_store_error)?;
                    let values = codec::decode_cached_vector(&encoding, &bytes, dimension)?;
                    fetched.insert((kind == UnitKind::Visual, unit), (FileId(file), values));
                }
            }
        }
        Ok(fetched)
    }

    fn rebuild(
        &self,
        conn: &Connection,
        instance_id: i64,
        meta: &InstanceMeta,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let space = meta.space();
        let probe = self.probe_config(conn, instance_id, space.modality);
        let directory = self.index_dir.join(&meta.location);
        invalidate_snapshot_cache(&directory);
        match std::fs::remove_dir_all(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(StoreError::Io(error.kind())),
        }
        let mut writer = FlatInt8MmapWriter::open_with_probe(&directory, &space, probe)?;
        let commit_seq: u64 = conn
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'commit_seq'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(crate::error::sqlite_to_store_error)?
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or(0);
        let mut statement = conn
            .prepare(
                "SELECT ve.unit_kind, ve.unit_id, c.encoding, c.vector,
                        CASE ve.unit_kind
                          WHEN 'visual' THEN (SELECT file_id FROM visual_units v
                                              WHERE v.id = ve.unit_id)
                          ELSE (SELECT file_id FROM passages p
                                WHERE p.id = ve.unit_id)
                        END
                 FROM vector_entries ve
                 JOIN embedding_cache c ON c.embed_key = ve.embed_key
                 WHERE ve.instance_id = ?1
                   AND c.space_key = (SELECT space_key FROM index_instances WHERE id = ?1)",
            )
            .map_err(crate::error::sqlite_to_store_error)?;
        let rows = statement
            .query_map(params![instance_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(crate::error::sqlite_to_store_error)?;
        let mut buffered = 0_usize;
        for row in rows {
            let (kind, unit, encoding, vector, file) =
                row.map_err(crate::error::sqlite_to_store_error)?;
            let values = codec::decode_cached_vector(&encoding, &vector, space.dimension)?;
            let unit_ref = if kind == "visual" {
                UnitRef::Visual(VisualUnitId(unit))
            } else {
                UnitRef::Passage(PassageId(unit))
            };
            writer.upsert(unit_ref, FileId(file), &values, &space.space_key)?;
            buffered += 1;
            if buffered == REBUILD_BATCH_ROWS {
                if cancelled() {
                    return Err(StoreError::WriterClosed);
                }
                writer.commit_batch(ChangeSeq(commit_seq))?;
                buffered = 0;
            }
        }
        writer.commit(ChangeSeq(commit_seq))?;
        invalidate_snapshot_cache(&directory);
        Ok(())
    }
}

struct InstanceMeta {
    backend: String,
    dimension: Option<i64>,
    encoding: Option<String>,
    metric: Option<String>,
    modality: Option<String>,
    space_key: Option<String>,
    parity_group: Option<String>,
    location: String,
}

impl InstanceMeta {
    fn space(&self) -> VectorSpace {
        VectorSpace {
            space_key: self.space_key.clone().unwrap_or_default(),
            parity_group: self.parity_group.clone().unwrap_or_default(),
            modality: {
                if self.modality.as_deref() == Some("image") {
                    Modality::Image
                } else {
                    Modality::Text
                }
            },
            dimension: self
                .dimension
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            encoding: self.encoding.clone().unwrap_or_else(|| "int8".to_string()),
            metric: if self.metric.as_deref() == Some("cosine") {
                Metric::Cosine
            } else {
                Metric::Dot
            },
        }
    }
}

fn store_error_to_index(error: StoreError) -> IndexError {
    crate::index::index_error(FLAT_INT8_MMAP, IndexKind::Vector, error)
}

impl FlatInt8MmapApplier {
    /// Resolve one instance's metadata or report it as unavailable.
    fn backend_meta(
        &self,
        conn: &Connection,
        instance_id: i64,
    ) -> std::result::Result<InstanceMeta, IndexError> {
        let meta = self
            .instance(conn, instance_id)
            .map_err(|_| IndexError::Unavailable {
                kind: IndexKind::Vector,
            })?;
        if meta.backend != FLAT_INT8_MMAP {
            return Err(IndexError::Unavailable {
                kind: IndexKind::Vector,
            });
        }
        Ok(meta)
    }
}

impl crate::ExternalIndexApplier for FlatInt8MmapApplier {
    fn rebuild(&self, instance_id: i64) -> std::result::Result<(), IndexError> {
        self.with_reader(|connection| {
            let meta = self.backend_meta(connection, instance_id)?;
            self.rebuild(connection, instance_id, &meta, &|| {
                self.cancelled.load(Ordering::SeqCst)
            })
            .map_err(store_error_to_index)?;
            if let Ok(mut writers) = self.writers.lock() {
                let _ = writers.remove(&instance_id);
            }
            Ok(())
        })
        .map_err(|error| match error {
            StoreError::Io(kind) => IndexError::Io(kind),
            _ => IndexError::Unavailable {
                kind: IndexKind::Vector,
            },
        })
    }

    fn apply(
        &self,
        instance_id: i64,
        entries: &[OutboxEntry],
    ) -> std::result::Result<(), IndexError> {
        if entries.is_empty() {
            return Ok(());
        }
        self.with_reader(|connection| apply_entries(self, connection, instance_id, entries))
            .map_err(|error| match error {
                StoreError::Index(error) => error,
                StoreError::Io(kind) => IndexError::Io(kind),
                _ => IndexError::Unavailable {
                    kind: IndexKind::Vector,
                },
            })
    }

    fn retain_live(&self, live: &[i64]) {
        if let Ok(mut writers) = self.writers.lock() {
            writers.retain(|instance, _| live.contains(instance));
        }
    }

    fn components_verified(&self) {
        self.compaction.store(true, Ordering::SeqCst);
    }

    /// An apply builds an index anew only when it has no writer for it yet.
    fn holds_open(&self, instance_id: i64) -> bool {
        self.writers
            .lock()
            .is_ok_and(|writers| writers.contains_key(&instance_id))
    }

    fn cancel_rebuild(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

/// Apply one outbox batch on the pooled read connection.
fn apply_entries(
    applier: &FlatInt8MmapApplier,
    connection: &Connection,
    instance_id: i64,
    entries: &[OutboxEntry],
) -> Result<()> {
    let meta = applier.backend_meta(connection, instance_id)?;
    let space = meta.space();
    let dimension = space.dimension;
    let probe = applier.probe_config(connection, instance_id, space.modality);
    let fetched = applier.fetch_vectors(connection, instance_id, entries, dimension)?;
    let mut writers = applier
        .writers
        .lock()
        .map_err(|_| IndexError::Unavailable {
            kind: IndexKind::Vector,
        })?;
    if let std::collections::hash_map::Entry::Vacant(entry) = writers.entry(instance_id) {
        let writer = match applier.writer_for(&meta, probe) {
            Ok(writer) => writer,
            Err(StoreError::Corrupt { .. } | StoreError::Io(std::io::ErrorKind::NotFound)) => {
                applier.rebuild(connection, instance_id, &meta, &|| false)?;
                applier.writer_for(&meta, probe)?
            }
            Err(error) => return Err(error),
        };
        let _ = entry.insert(writer);
    }
    let writer = writers
        .get_mut(&instance_id)
        .ok_or(IndexError::Unavailable {
            kind: IndexKind::Vector,
        })?;
    for entry in entries {
        let unit = match entry.unit_kind {
            UnitKind::Passage => UnitRef::Passage(PassageId(entry.unit_id)),
            UnitKind::Visual => UnitRef::Visual(VisualUnitId(entry.unit_id)),
        };
        if entry.upsert {
            let Some((file, values)) =
                fetched.get(&(entry.unit_kind == UnitKind::Visual, entry.unit_id))
            else {
                continue;
            };
            writer
                .upsert(unit, *file, values, &space.space_key)
                .map_err(store_error_to_index)?;
        } else {
            writer.delete(unit);
        }
    }
    let through = entries.iter().map(|entry| entry.seq.0).max().unwrap_or(0);
    if applier.compaction.load(Ordering::SeqCst) {
        writer.commit(ChangeSeq(through))
    } else {
        writer.commit_batch(ChangeSeq(through))
    }
    .map_err(store_error_to_index)?;
    Ok(())
}

/// A vector writer adapter for tests and diagnostics; the store's applier uses
/// [`FlatInt8MmapWriter`] directly because it also resolves file ids.
pub struct FlatInt8MmapVectorWriter {
    writer: FlatInt8MmapWriter,
    space_key: String,
    applied_through: ChangeSeq,
}

impl FlatInt8MmapVectorWriter {
    /// Open or create one component.
    ///
    /// # Errors
    ///
    /// Typed component failures.
    pub fn open(directory: &Path, space: &VectorSpace) -> Result<Self> {
        Ok(Self {
            writer: FlatInt8MmapWriter::open(directory, space)?,
            space_key: space.space_key.clone(),
            applied_through: ChangeSeq(0),
        })
    }
}

impl VectorIndexWriter for FlatInt8MmapVectorWriter {
    fn apply(&mut self, changes: &[VectorChange<'_>]) -> std::result::Result<(), IndexError> {
        for change in changes {
            match change {
                VectorChange::Upsert {
                    unit,
                    file,
                    space_key,
                    values,
                    ..
                } => {
                    if *space_key != self.space_key {
                        return Err(IndexError::SpaceMismatch);
                    }
                    self.writer
                        .upsert(*unit, *file, values, space_key)
                        .map_err(store_error_to_index)?;
                }
                VectorChange::Delete { unit } => self.writer.delete(*unit),
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> std::result::Result<(), IndexError> {
        self.writer.commit(through).map_err(store_error_to_index)?;
        self.applied_through = through;
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied_through
    }
}

/// Build one component from prepared rows; test helper.
#[doc(hidden)]
pub fn build_component(
    directory: &Path,
    space: &VectorSpace,
    rows: &[(UnitRef, FileId, Vec<f32>)],
) -> Result<()> {
    let mut writer = FlatInt8MmapWriter::open(directory, space)?;
    for (unit, file, values) in rows {
        writer.upsert(*unit, *file, values, &space.space_key)?;
    }
    writer.commit(ChangeSeq(1))
}

/// Read the component's recorded applied sequence, if a manifest exists.
pub(crate) fn applied_through(directory: &Path) -> Option<u64> {
    read_manifest(directory)
        .ok()
        .map(|manifest| manifest.applied_through)
}

/// The store's applier as the `ExternalIndexApplier` trait object.
///
/// `verified` says that the open checks every segment before the first commit.
pub(crate) fn applier(
    index_dir: PathBuf,
    database: PathBuf,
    verified: bool,
) -> Arc<FlatInt8MmapApplier> {
    Arc::new(FlatInt8MmapApplier::new(index_dir, database, verified))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

    use super::*;
    use proptest::prelude::any;

    fn space(dimension: u32) -> VectorSpace {
        VectorSpace {
            space_key: "space".into(),
            parity_group: "pg".into(),
            modality: Modality::Text,
            dimension,
            encoding: "int8".into(),
            metric: Metric::Dot,
        }
    }

    fn descriptor() -> BackendDescriptor {
        BackendDescriptor {
            kind: IndexKind::Vector,
            backend: FLAT_INT8_MMAP,
            backend_version: 1,
            build_key: "probe-test".into(),
            supports_pushdown: true,
        }
    }

    /// The tables that an apply and a search read, with one unit, of file 2,
    /// that has a vector.
    fn database_with_one_unit(kind: &str, table: &str) -> Connection {
        let database = Connection::open_in_memory().unwrap();
        database
            .execute_batch(&format!(
                "CREATE TABLE index_instances (
                     id INTEGER, backend TEXT, dimension INTEGER, encoding TEXT, metric TEXT,
                     modality TEXT, space_key TEXT, parity_group TEXT, location TEXT);
                 CREATE TABLE vector_entries (
                     instance_id INTEGER, unit_kind TEXT, unit_id INTEGER, embed_key TEXT);
                 CREATE TABLE embedding_cache (
                     embed_key TEXT, space_key TEXT, encoding TEXT, vector BLOB);
                 CREATE TABLE {table} (id INTEGER PRIMARY KEY, file_id INTEGER);
                 INSERT INTO index_instances VALUES (
                     1, '{FLAT_INT8_MMAP}', 8, 'int8', 'dot', 'text', 'space', 'pg', 'component');
                 INSERT INTO vector_entries VALUES (1, '{kind}', 1, 'key');
                 INSERT INTO {table} VALUES (1, 2);"
            ))
            .unwrap();
        let vector: Vec<u8> = [0.5_f32; 8]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        database
            .execute(
                "INSERT INTO embedding_cache VALUES ('key', 'space', 'f32le', ?1)",
                [vector],
            )
            .unwrap();
        database
    }

    // SPEC-0006-R83: a row of the files can name the file that had the number
    // of its unit before. SQLite says whose the unit is now.
    #[test]
    fn a_number_used_again_does_not_pass_the_filter_of_another_file() -> Result<()> {
        for (modality, kind, table) in [
            (Modality::Text, "passage", "passages"),
            (Modality::Image, "visual", "visual_units"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let space = VectorSpace {
                modality,
                ..space(8)
            };
            let unit = match modality {
                Modality::Text => UnitRef::Passage(PassageId(1)),
                Modality::Image => UnitRef::Visual(VisualUnitId(1)),
            };
            // The row is still the one of file 1.
            build_component(directory.path(), &space, &[(unit, FileId(1), vec![0.5; 8])])?;
            invalidate_snapshot_cache(directory.path());
            let index = FlatInt8MmapIndex::open(
                directory.path(),
                space,
                1,
                descriptor(),
                SharedConnection::new(database_with_one_unit(kind, table)),
            )
            .unwrap();
            let query = QueryVector {
                space_key: "space",
                values: &[0.5; 8],
            };
            let hits = |filter: UnitFilter<'_>| index.search(&query, filter, 10).unwrap().len();

            assert_eq!(hits(UnitFilter::All), 1);
            let of_the_old_file = FileSet::new(vec![FileId(1)]);
            assert_eq!(hits(UnitFilter::Files(&of_the_old_file)), 0, "{kind}");
            let of_both = FileSet::new(vec![FileId(1), FileId(2)]);
            assert_eq!(hits(UnitFilter::Files(&of_both)), 1, "{kind}");
            invalidate_snapshot_cache(directory.path());
        }
        Ok(())
    }

    // SPEC-0006-R83: an index that is held open is not built again by an apply.
    #[test]
    fn the_applier_holds_an_index_open_after_it_applied_to_it() -> Result<()> {
        let root = tempfile::tempdir().unwrap();
        let applier = FlatInt8MmapApplier::new(root.path().into(), PathBuf::new(), true);
        assert!(!crate::ExternalIndexApplier::holds_open(&applier, 1));

        let database = database_with_one_unit("passage", "passages");
        database
            .execute_batch("CREATE TABLE store_meta (key TEXT, value TEXT);")
            .unwrap();
        let added = OutboxEntry {
            seq: ChangeSeq(1),
            unit_kind: UnitKind::Passage,
            unit_id: 1,
            upsert: true,
        };
        apply_entries(&applier, &database, 1, &[added])?;
        assert!(crate::ExternalIndexApplier::holds_open(&applier, 1));
        assert!(!crate::ExternalIndexApplier::holds_open(&applier, 2));

        crate::ExternalIndexApplier::retain_live(&applier, &[]);
        assert!(!crate::ExternalIndexApplier::holds_open(&applier, 1));
        invalidate_snapshot_cache(&root.path().join("component"));
        Ok(())
    }

    #[test]
    fn repeated_opens_reuse_the_same_mapped_snapshot() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        build_component(
            directory.path(),
            &space,
            &[(UnitRef::Passage(PassageId(1)), FileId(1), vec![0.5; 8])],
        )?;
        invalidate_snapshot_cache(directory.path());
        let connection = SharedConnection::new(Connection::open_in_memory().unwrap());
        let descriptor = BackendDescriptor {
            kind: IndexKind::Vector,
            backend: FLAT_INT8_MMAP,
            backend_version: 1,
            build_key: "cache-test".into(),
            supports_pushdown: true,
        };
        let first = FlatInt8MmapIndex::open(
            directory.path(),
            space.clone(),
            1,
            descriptor.clone(),
            connection.clone(),
        )
        .unwrap();
        let second =
            FlatInt8MmapIndex::open(directory.path(), space, 1, descriptor, connection).unwrap();
        assert!(
            Arc::ptr_eq(&first.snapshot, &second.snapshot),
            "the second read snapshot reuses the cached mmaps"
        );
        Ok(())
    }

    #[test]
    fn has_vectors_answers_for_many_units_without_the_deleted() -> Result<()> {
        // SPEC-0010-R86: units of two segments, one deleted, one absent.
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let row = |id| (UnitRef::Passage(PassageId(id)), FileId(1), vec![0.5; 8]);
        build_component(directory.path(), &space, &[row(7), row(8)])?;
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        writer.upsert(
            UnitRef::Passage(PassageId(6)),
            FileId(1),
            &[0.5; 8],
            &space.space_key,
        )?;
        writer.delete(UnitRef::Passage(PassageId(8)));
        writer.commit(ChangeSeq(2))?;
        invalidate_snapshot_cache(directory.path());
        let index = FlatInt8MmapIndex::open(
            directory.path(),
            space,
            1,
            descriptor(),
            SharedConnection::new(Connection::open_in_memory().unwrap()),
        )
        .unwrap();
        let units = [9, 8, 7, 6, 7].map(|id| UnitRef::Passage(PassageId(id)));
        assert_eq!(
            index.has_vectors(&units).unwrap(),
            Some(vec![false, false, true, true, true])
        );
        assert_eq!(
            index.has_vectors(&[UnitRef::File(FileId(7))]).unwrap(),
            Some(vec![false])
        );
        Ok(())
    }

    #[test]
    fn a_cancelled_look_for_vectors_stops() -> Result<()> {
        // SPEC-0006-R78
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        add(&mut writer, &space, 0..3)?;
        let (snapshot, _) = committed(directory.path(), &space);
        let connection = no_database();
        let index = over(&space, snapshot, connection.clone());
        let token = seeky_core::CancelToken::new();
        connection.watch(&token)?;
        token.cancel();
        // Also a unit that no row has: no part of an answer is given.
        let units = [1, 9].map(|id| UnitRef::Passage(PassageId(id)));
        assert!(matches!(
            index.has_vectors(&units),
            Err(IndexError::Cancelled)
        ));
        invalidate_snapshot_cache(directory.path());
        Ok(())
    }

    #[test]
    fn disk_full_stays_typed_for_the_writer_pause() {
        assert!(matches!(
            store_error_to_index(StoreError::DiskFull),
            IndexError::DiskFull
        ));
    }

    #[test]
    fn dot_codes_accumulates_lanes_across_chunks_and_matches_scalar() {
        let stored: Vec<u8> = (0..65).map(|value| (value % 127) as u8).collect();
        let query: Vec<i8> = (0..65).map(|value| (value % 31) as i8).collect();
        let reference: i32 = stored
            .iter()
            .zip(&query)
            .map(|(left, right)| i32::from(*left as i8) * i32::from(*right))
            .sum();
        assert_eq!(dot_codes(&stored, &query), reference);
    }

    #[test]
    fn compaction_streams_a_large_component_without_losing_rows() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        for unit in 0..20_000_i64 {
            writer.upsert(
                UnitRef::Passage(PassageId(unit)),
                FileId(unit % 7),
                &[0.25_f32; 8],
                &space.space_key,
            )?;
        }
        writer.commit(ChangeSeq(1))?;
        assert_eq!(writer.manifest.segments.len(), 1);
        for unit in (0..20_000_i64).step_by(2) {
            writer.delete(UnitRef::Passage(PassageId(unit)));
        }
        writer.commit(ChangeSeq(2))?;
        assert_eq!(
            writer.manifest.segments.len(),
            1,
            "compacted to one segment"
        );
        assert_eq!(writer.live_count, 10_000);
        assert_eq!(writer.manifest.segments[0].row_count, 10_000);
        assert_eq!(writer.manifest.segments[0].files.len(), 3);
        Ok(())
    }

    #[test]
    fn manifest_artifacts_use_embedded_checksums() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        build_component(
            directory.path(),
            &space,
            &[(UnitRef::Passage(PassageId(1)), FileId(1), vec![0.5; 8])],
        )?;
        let manifest = read_manifest(directory.path())?;
        let recorded = manifest.segments[0].files.clone();
        assert_eq!(recorded.len(), 3);
        // Overwrite a payload; `manifest_artifacts` must still answer from the
        // manifest instead of hashing the file again (the startup verifier uses
        // `artifact_matches`, which does detect this corruption).
        std::fs::write(directory.path().join(&manifest.segments[0].codes), b"x").unwrap();
        let artifacts = manifest_artifacts(directory.path())?;
        assert_eq!(artifacts.len(), 3);
        for artifact in &recorded {
            assert!(artifacts.iter().any(|(name, bytes, hash)| {
                name == &artifact.name && *bytes == artifact.bytes && hash == &artifact.blake3
            }));
        }
        assert!(!artifact_matches(
            &directory.path().join(&manifest.segments[0].codes),
            recorded[2].bytes,
            &recorded[2].blake3,
        ));
        Ok(())
    }

    #[test]
    fn dot_i8_matches_scalar_reference() {
        let left: Vec<i8> = (0..65).map(|value| (value % 127) as i8).collect();
        let right: Vec<i8> = (0..65).map(|value| (value % 31) as i8).collect();
        let reference: i32 = left
            .iter()
            .zip(&right)
            .map(|(left, right)| i32::from(*left) * i32::from(*right))
            .sum();
        assert_eq!(dot_i8(&left, &right), reference);
    }

    #[test]
    #[ignore = "release microbenchmark; run with --release --ignored"]
    fn flat_int8_mmap_scan_microbenchmark() {
        use std::hint::black_box;
        use std::time::Instant;

        const DIMENSION: usize = 384;
        const QUERIES: usize = 20;
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as i8
        };
        for rows in [100_000_usize, 200_000, 1_000_000] {
            let codes: Vec<u8> = (0..rows * DIMENSION).map(|_| next() as u8).collect();
            let query: Vec<i8> = (0..DIMENSION).map(|_| next()).collect();
            let mut elapsed = Vec::with_capacity(QUERIES);
            for _ in 0..QUERIES {
                let start = Instant::now();
                let mut sum = 0_i64;
                for row in codes.as_chunks::<DIMENSION>().0 {
                    sum = sum.saturating_add(i64::from(dot_codes(row, &query)));
                }
                black_box(sum);
                elapsed.push(start.elapsed().as_secs_f64());
            }
            elapsed.sort_by(f64::total_cmp);
            println!(
                "flat_int8_mmap_scan rows={rows} dimensions={DIMENSION} p50_ms={:.3} p95_ms={:.3}",
                elapsed[QUERIES / 2] * 1_000.0,
                elapsed[QUERIES - 1] * 1_000.0
            );
        }
    }

    #[test]
    #[ignore = "release storage microbenchmark; run with --release --ignored"]
    fn flat_int8_mmap_storage_microbenchmark() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(384);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        let values = vec![0.25_f32; 384];
        for unit in 0..100_000_i64 {
            writer.upsert(
                UnitRef::Passage(PassageId(unit)),
                FileId(1),
                &values,
                &space.space_key,
            )?;
        }
        writer.commit(ChangeSeq(1))?;
        let mut component = 0_u64;
        for entry in std::fs::read_dir(directory.path()).unwrap() {
            let entry = entry.unwrap();
            component = component.saturating_add(entry.metadata().unwrap().len());
        }
        let cache_f16 = 100_000_u64 * 384 * 2;
        println!(
            "flat_int8_mmap_storage rows=100000 dimensions=384 component_bytes={component} cache_f16_bytes={cache_f16} total_vector_bytes={}",
            component.saturating_add(cache_f16)
        );
        Ok(())
    }

    #[test]
    fn flat_int8_mmap_compaction_reclaims_tombstones_while_readers_pinned() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(4);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        for unit in 0..1_100_i64 {
            writer.upsert(
                UnitRef::Passage(PassageId(unit)),
                FileId(1),
                &[1.0, 0.0, 0.0, 0.0],
                &space.space_key,
            )?;
        }
        writer.commit(ChangeSeq(1))?;
        let reader = ReadOnlyMap::open(&directory.path().join("v0.rows"), 1_100 * ROW_BYTES)?;
        for unit in 0..1_024_i64 {
            writer.delete(UnitRef::Passage(PassageId(unit)));
        }
        writer.commit(ChangeSeq(2))?;
        let manifest = read_manifest(directory.path())?;
        assert_eq!(
            manifest.segments.len(),
            1,
            "compaction rewrites the live set"
        );
        assert!(manifest.tombstones.is_empty());
        assert_eq!(manifest.segments[0].row_count, 76);
        assert_eq!(reader.bytes().len(), 1_100 * ROW_BYTES);
        Ok(())
    }

    proptest::proptest! {
        #[test]
        fn flat_int8_mmap_corrupt_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = Header::decode(&bytes);
            let _ = Row::decode(&bytes);
        }
    }

    #[test]
    fn flat_int8_mmap_per_vector_scale_survives_outlier_appends() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let rows = vec![
            (
                UnitRef::Passage(PassageId(1)),
                FileId(1),
                vec![1.0_f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
            (UnitRef::Passage(PassageId(2)), FileId(1), vec![0.5_f32; 8]),
        ];
        build_component(directory.path(), &space, &rows)?;
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        writer.upsert(
            UnitRef::Passage(PassageId(3)),
            FileId(2),
            &[100.0_f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            &space.space_key,
        )?;
        writer.commit(ChangeSeq(2))?;
        let manifest = read_manifest(directory.path())?;
        assert_eq!(manifest.segments.len(), 2);
        assert_eq!(manifest.segments[0].row_count, 2);
        assert_eq!(manifest.segments[1].row_count, 1);
        Ok(())
    }

    #[test]
    fn flat_int8_mmap_tiered_compaction_bounds_write_amplification() -> Result<()> {
        // SPEC-0006-R43: a bulk load must not rewrite the whole component every
        // few batches. 100 batches of 16 vectors stay below 3x the raw payload
        // bytes, the segment count stays inside the bound, and every live row
        // keeps exactly one global index after the merges.
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let dimension = 8_u64;
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        let mut seen = HashSet::new();
        let mut written_bytes = 0_u64;
        let mut max_segments = 0_usize;
        let mut unit = 0_i64;
        for batch in 0..100_u64 {
            for _ in 0..16 {
                writer.upsert(
                    UnitRef::Passage(PassageId(unit)),
                    FileId(1),
                    &[0.25_f32; 8],
                    &space.space_key,
                )?;
                unit = unit.saturating_add(1);
            }
            writer.commit(ChangeSeq(batch.saturating_add(1)))?;
            let manifest = read_manifest(directory.path())?;
            max_segments = max_segments.max(manifest.segments.len());
            for segment in &manifest.segments {
                if seen.insert(segment.seq) {
                    written_bytes = written_bytes.saturating_add(
                        u64::try_from(HEADER_BYTES).unwrap_or(0).saturating_add(
                            segment
                                .row_count
                                .saturating_mul(u64::try_from(ROW_BYTES).unwrap_or(0) + dimension),
                        ),
                    );
                }
            }
        }
        let raw_bytes = 100_u64
            .saturating_mul(16)
            .saturating_mul(u64::try_from(ROW_BYTES).unwrap_or(0) + dimension);
        assert!(
            written_bytes < raw_bytes.saturating_mul(3),
            "100 batches write {written_bytes} bytes for {raw_bytes} raw vector bytes"
        );
        assert!(
            max_segments <= MAX_SEGMENTS,
            "active segments stay bounded: {max_segments}"
        );
        let manifest = read_manifest(directory.path())?;
        let rows: u64 = manifest
            .segments
            .iter()
            .map(|segment| segment.row_count)
            .sum();
        assert_eq!(rows, 1_600, "every committed row is still live");
        let mut globals: Vec<u64> = writer.unit_rows.values().copied().collect();
        globals.sort_unstable();
        assert_eq!(globals.first().copied(), Some(0));
        assert_eq!(globals.last().copied(), Some(rows - 1));
        globals.dedup();
        assert_eq!(
            globals.len(),
            1_600,
            "each live row keeps its own global index across merges"
        );
        Ok(())
    }

    #[test]
    fn flat_int8_mmap_honors_manifest_probe_config() -> Result<()> {
        // SPEC-0006-R43: the probe width recorded in the manifest is the one the
        // read path uses, instead of a hardcoded pair.
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let probe = ProbeConfig::parse(r#"{"probe_floor":16,"probe_multiplier":8}"#);
        assert_eq!(
            probe,
            ProbeConfig {
                multiplier: 8,
                floor: 16
            }
        );
        let mut writer = FlatInt8MmapWriter::open_with_probe(directory.path(), &space, probe)?;
        writer.upsert(
            UnitRef::Passage(PassageId(1)),
            FileId(1),
            &[0.5_f32; 8],
            &space.space_key,
        )?;
        writer.commit(ChangeSeq(1))?;
        invalidate_snapshot_cache(directory.path());
        let manifest = read_manifest(directory.path())?;
        assert_eq!(
            (manifest.probe_multiplier, manifest.probe_floor),
            (8, 16),
            "the manifest records the recipe's probe width"
        );
        let index = FlatInt8MmapIndex::open(
            directory.path(),
            space.clone(),
            1,
            descriptor(),
            SharedConnection::new(Connection::open_in_memory().unwrap()),
        )
        .unwrap();
        assert_eq!(index.probe(10), 80, "8 candidates per requested hit");

        // A component the recipe built with a narrower width keeps that width.
        let narrow = tempfile::tempdir().unwrap();
        let narrow_probe = ProbeConfig::parse(r#"{"probe_floor":4,"probe_multiplier":1}"#);
        let mut writer = FlatInt8MmapWriter::open_with_probe(narrow.path(), &space, narrow_probe)?;
        writer.upsert(
            UnitRef::Passage(PassageId(1)),
            FileId(1),
            &[0.5_f32; 8],
            &space.space_key,
        )?;
        writer.commit(ChangeSeq(1))?;
        invalidate_snapshot_cache(narrow.path());
        let index = FlatInt8MmapIndex::open(
            narrow.path(),
            space,
            1,
            descriptor(),
            SharedConnection::new(Connection::open_in_memory().unwrap()),
        )
        .unwrap();
        assert_eq!(
            index.probe(10),
            14,
            "the shipped 4x/64 defaults no longer override the manifest"
        );
        Ok(())
    }

    /// The first search after a commit that added one small segment
    /// (SPEC-0006-R79): open the new manifest and scan it, with the segments of
    /// the one before already mapped and read.
    #[test]
    #[ignore = "release microbenchmark; run with --release --ignored"]
    fn flat_int8_mmap_first_search_microbenchmark() -> Result<()> {
        use std::hint::black_box;
        use std::time::Instant;

        const DIMENSION: u32 = 384;
        const ROWS: i64 = 62_000;
        const RUNS: usize = 200;
        let space = space(DIMENSION);
        let values: Vec<f32> = (0..DIMENSION).map(|at| (at % 7) as f32 - 3.0).collect();
        let codes = quantize(&values, quantization_scale(&values));
        for segments in [1_i64, 10, 31] {
            let directory = tempfile::tempdir().unwrap();
            let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
            let mut unit = 0_i64;
            for segment in 0..=segments {
                let rows = if segment == segments {
                    10
                } else {
                    ROWS / segments
                };
                for _ in 0..rows {
                    writer.upsert(
                        UnitRef::Passage(PassageId(unit)),
                        FileId(1),
                        &values,
                        &space.space_key,
                    )?;
                    unit += 1;
                }
                writer.commit(ChangeSeq(u64::try_from(segment).unwrap() + 1))?;
                if segment + 1 == segments {
                    std::fs::copy(
                        directory.path().join(MANIFEST),
                        directory.path().join("before.json"),
                    )
                    .unwrap();
                }
            }
            let before = std::fs::read(directory.path().join("before.json")).unwrap();
            let before = || -> Result<(Manifest, [u8; 32])> {
                Ok((
                    serde_json::from_slice(&before).unwrap(),
                    *blake3::hash(&before).as_bytes(),
                ))
            };
            let index = |snapshot| over(&space, snapshot, no_database());
            let scan = |index: &FlatInt8MmapIndex| {
                let total = index
                    .snapshot
                    .segments
                    .iter()
                    .map(|part| part.row_count)
                    .sum();
                black_box(index.collect_candidates(0..total, everything(&codes, 200), || false));
            };
            let mut open = Vec::with_capacity(RUNS);
            let mut first = Vec::with_capacity(RUNS);
            for _ in 0..RUNS {
                invalidate_snapshot_cache(directory.path());
                let primed = index(
                    current_snapshot(directory.path(), &space, before)
                        .unwrap()
                        .0,
                );
                scan(&primed);
                let start = Instant::now();
                let (snapshot, _) = current_snapshot(directory.path(), &space, || {
                    read_manifest_with_fingerprint(directory.path())
                })
                .unwrap();
                open.push(start.elapsed().as_secs_f64() * 1_000.0);
                let after = index(snapshot);
                let scan_start = Instant::now();
                scan(&after);
                first.push(open[open.len() - 1] + scan_start.elapsed().as_secs_f64() * 1_000.0);
                drop(primed);
            }
            open.sort_by(f64::total_cmp);
            first.sort_by(f64::total_cmp);
            println!(
                "first_search segments={segments} rows={ROWS} open_p50_ms={:.3} open_p95_ms={:.3} search_p50_ms={:.3} search_p95_ms={:.3}",
                open[RUNS / 2],
                open[RUNS * 95 / 100],
                first[RUNS / 2],
                first[RUNS * 95 / 100],
            );
            invalidate_snapshot_cache(directory.path());
        }
        Ok(())
    }

    /// A scan for `codes` over all files that keeps `probe` candidates.
    fn everything(codes: &[i8], probe: usize) -> Wanted<'_> {
        Wanted {
            codes,
            scale: 1.0,
            norm: 1.0,
            files: None,
            probe,
        }
    }

    /// The snapshot of the committed manifest, and how many segments it opened.
    fn committed(directory: &Path, space: &VectorSpace) -> (Arc<FlatSnapshot>, usize) {
        let before = OPENED_SEGMENTS.get();
        let (snapshot, _) = current_snapshot(directory, space, || {
            read_manifest_with_fingerprint(directory)
        })
        .unwrap();
        (snapshot, OPENED_SEGMENTS.get() - before)
    }

    /// An index over `snapshot` that reads with `connection`.
    fn over(
        space: &VectorSpace,
        snapshot: Arc<FlatSnapshot>,
        connection: SharedConnection,
    ) -> FlatInt8MmapIndex {
        FlatInt8MmapIndex {
            space: space.clone(),
            descriptor: descriptor(),
            connection,
            instance_id: 1,
            probe_config: ProbeConfig::DEFAULT,
            snapshot,
        }
    }

    fn no_database() -> SharedConnection {
        SharedConnection::new(Connection::open_in_memory().unwrap())
    }

    /// The units that a scan of `snapshot` finds, in order.
    fn scanned(space: &VectorSpace, snapshot: &Arc<FlatSnapshot>) -> Vec<i64> {
        let index = over(space, Arc::clone(snapshot), no_database());
        let total = snapshot.segments.iter().map(|part| part.row_count).sum();
        let codes = vec![1_i8; space.dimension as usize];
        let mut units: Vec<i64> = index
            .collect_candidates(0..total, everything(&codes, total), || false)
            .iter()
            .map(|candidate| candidate.unit_id)
            .collect();
        units.sort_unstable();
        units
    }

    /// One segment with a row for each of `units`.
    fn add(
        writer: &mut FlatInt8MmapWriter,
        space: &VectorSpace,
        units: std::ops::Range<i64>,
    ) -> Result<()> {
        for unit in units.clone() {
            writer.upsert(
                UnitRef::Passage(PassageId(unit)),
                FileId(1),
                &[0.5_f32; 8],
                &space.space_key,
            )?;
        }
        writer.commit(ChangeSeq(u64::try_from(units.end).unwrap()))
    }

    #[test]
    fn a_new_snapshot_takes_over_the_segments_it_has() -> Result<()> {
        // SPEC-0006-R79
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        for unit in 1..=30 {
            add(&mut writer, &space, unit..unit + 1)?;
        }
        add(&mut writer, &space, 100..110)?;
        add(&mut writer, &space, 200..210)?;
        let (first, opened) = committed(directory.path(), &space);
        assert_eq!(opened, 32);

        writer.delete(UnitRef::Passage(PassageId(1)));
        writer.commit(ChangeSeq(300))?;
        let (second, opened) = committed(directory.path(), &space);
        assert_eq!(opened, 0, "a commit of a removal alone adds no file");
        assert!(!scanned(&space, &second).contains(&1));

        // One more segment than the limit merges the thirty of one row. The
        // two larger ones stay, and start one row earlier than before.
        let retired = Arc::downgrade(&first.segments[0].files);
        let kept = Arc::clone(&second.segments[30].files);
        drop((first, second));
        add(&mut writer, &space, 301..302)?;
        assert!(retired.upgrade().is_none(), "a replaced segment is let go");
        let (third, opened) = committed(directory.path(), &space);
        assert_eq!(third.segments.len(), 4);
        assert_eq!(opened, 2, "the merged segment and the new one");
        assert!(Arc::ptr_eq(&third.segments[1].files, &kept));
        let bases: Vec<usize> = third.segments.iter().map(|part| part.base).collect();
        assert_eq!(bases, [0, 29, 39, 49]);

        // A tombstone counts from where the segment starts now.
        writer.delete(UnitRef::Passage(PassageId(200)));
        writer.commit(ChangeSeq(400))?;
        let (fourth, opened) = committed(directory.path(), &space);
        assert_eq!(opened, 0);
        let live: Vec<i64> = (2..=30)
            .chain(100..110)
            .chain(201..210)
            .chain([301])
            .collect();
        assert_eq!(scanned(&space, &fourth), live);
        Ok(())
    }

    #[test]
    fn a_rebuilt_component_takes_over_no_segment() -> Result<()> {
        // SPEC-0006-R79: a rebuild can use the same file names again.
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("component");
        let space = space(8);
        component(&directory, &space, 1)?;
        drop(committed(&directory, &space));

        let database = Connection::open_in_memory().unwrap();
        database
            .execute_batch(
                "CREATE TABLE store_meta (key TEXT, value TEXT);
                 CREATE TABLE index_instances (id INTEGER, space_key TEXT);
                 CREATE TABLE vector_entries (
                     instance_id INTEGER, unit_kind TEXT, unit_id INTEGER, embed_key TEXT);
                 CREATE TABLE embedding_cache (
                     embed_key TEXT, space_key TEXT, encoding TEXT, vector BLOB);
                 CREATE TABLE passages (id INTEGER, file_id INTEGER);
                 CREATE TABLE visual_units (id INTEGER, file_id INTEGER);
                 INSERT INTO index_instances VALUES (1, 'space');
                 INSERT INTO vector_entries VALUES (1, 'passage', 1, 'key');
                 INSERT INTO passages VALUES (1, 1);",
            )
            .unwrap();
        let other: Vec<u8> = [-0.5_f32; 8]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        database
            .execute(
                "INSERT INTO embedding_cache VALUES ('key', 'space', 'f32le', ?1)",
                [other],
            )
            .unwrap();
        let meta = InstanceMeta {
            backend: FLAT_INT8_MMAP.into(),
            dimension: Some(8),
            encoding: Some("int8".into()),
            metric: Some("dot".into()),
            modality: Some("text".into()),
            space_key: Some("space".into()),
            parity_group: Some("pg".into()),
            location: "component".into(),
        };
        let applier = FlatInt8MmapApplier::new(root.path().into(), PathBuf::new(), true);
        applier.rebuild(&database, 1, &meta, &|| false)?;

        let (rebuilt, opened) = committed(&directory, &space);
        assert_eq!(opened, 1);
        let codes = rebuilt.segments[0].files.codes.bytes();
        assert_eq!(codes[0] as i8, -127, "the vector of the rebuild");

        // Also a cache that still has a segment of that name takes it only
        // with the same checksums.
        let (mut manifest, _) = read_manifest_with_fingerprint(&directory)?;
        manifest.segments[0].files[2].blake3 = "other".into();
        let before = OPENED_SEGMENTS.get();
        current_snapshot(&directory, &space, || Ok((manifest.clone(), [1; 32]))).unwrap();
        assert_eq!(OPENED_SEGMENTS.get() - before, 1);
        invalidate_snapshot_cache(&directory);
        Ok(())
    }

    #[test]
    fn a_segment_without_checksums_is_mapped_again() -> Result<()> {
        // SPEC-0006-R79: nothing says that it is the same segment.
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        component(directory.path(), &space, 1)?;
        let (mut manifest, _) = read_manifest_with_fingerprint(directory.path())?;
        manifest.segments[0].files.clear();
        let before = OPENED_SEGMENTS.get();
        for fingerprint in [[1; 32], [2; 32]] {
            current_snapshot(directory.path(), &space, || {
                Ok((manifest.clone(), fingerprint))
            })
            .unwrap();
        }
        assert_eq!(OPENED_SEGMENTS.get() - before, 2);
        invalidate_snapshot_cache(directory.path());
        Ok(())
    }

    #[test]
    fn a_cancelled_scan_stops_at_the_next_block() -> Result<()> {
        // SPEC-0006-R78
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        add(&mut writer, &space, 0..10_000)?;
        add(&mut writer, &space, 10_000..10_100)?;
        let (snapshot, _) = committed(directory.path(), &space);
        let connection = no_database();
        let index = over(&space, snapshot, connection.clone());

        // The third look says stop: two blocks of the first segment are
        // compared, and nothing after them.
        let looks = std::sync::atomic::AtomicUsize::new(0);
        let found = index.collect_candidates(0..10_100, everything(&[1; 8], 10_100), || {
            looks.fetch_add(1, Ordering::SeqCst) == 2
        });
        assert_eq!(found.len(), 2 * 4_096);
        assert_eq!(looks.load(Ordering::SeqCst), 3);

        // A search whose token is cancelled says so and gives no part of a
        // list, also when it has nothing to rescore.
        let token = seeky_core::CancelToken::new();
        connection.watch(&token)?;
        token.cancel();
        let query = QueryVector {
            space_key: "space",
            values: &[0.5; 8],
        };
        assert!(matches!(
            index.search(&query, UnitFilter::All, 10),
            Err(IndexError::Cancelled)
        ));
        invalidate_snapshot_cache(directory.path());
        Ok(())
    }

    /// One component with `commits` commits of one row each.
    fn component(directory: &Path, space: &VectorSpace, commits: i64) -> Result<()> {
        let mut writer = FlatInt8MmapWriter::open(directory, space)?;
        for unit in 1..=commits {
            writer.upsert(
                UnitRef::Passage(PassageId(unit)),
                FileId(unit),
                &[0.5_f32; 8],
                &space.space_key,
            )?;
            writer.commit(ChangeSeq(u64::try_from(unit).unwrap()))?;
        }
        Ok(())
    }

    #[test]
    fn a_search_reads_the_manifest_again_when_a_commit_took_its_files() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        component(directory.path(), &space, 1)?;
        let old = read_manifest_with_fingerprint(directory.path())?;
        // Enough commits to merge the first segment into another file.
        let commits = i64::try_from(MAX_SEGMENTS).unwrap() + 2;
        component(directory.path(), &space, commits)?;
        assert!(!directory.path().join(&old.0.segments[0].rows).exists());

        let mut reads = 0;
        let mut old = Some(old);
        let (snapshot, _) = current_snapshot(directory.path(), &space, || {
            reads += 1;
            old.take()
                .map_or_else(|| read_manifest_with_fingerprint(directory.path()), Ok)
        })?;

        assert_eq!(reads, 2);
        let rows: usize = snapshot.segments.iter().map(|part| part.row_count).sum();
        let live = rows - snapshot.tombstones.len();
        assert_eq!(live, usize::try_from(commits).unwrap());
        Ok(())
    }

    #[test]
    fn a_vector_file_that_is_really_gone_is_an_error_and_not_a_loop() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        component(directory.path(), &space, 1)?;
        let (manifest, _) = read_manifest_with_fingerprint(directory.path())?;
        std::fs::remove_file(directory.path().join(&manifest.segments[0].codes)).unwrap();

        let mut reads = 0;
        let opened = current_snapshot(directory.path(), &space, || {
            reads += 1;
            read_manifest_with_fingerprint(directory.path())
        });

        assert!(matches!(opened, Err(IndexError::Corrupt { .. })));
        assert_eq!(reads, 2);
        Ok(())
    }

    #[test]
    fn snapshot_cache_epoch_rejects_stale_insert_after_invalidation() -> Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let space = space(8);
        let mut writer = FlatInt8MmapWriter::open(directory.path(), &space)?;
        writer.upsert(
            UnitRef::Passage(PassageId(1)),
            FileId(1),
            &[0.5_f32; 8],
            &space.space_key,
        )?;
        writer.commit(ChangeSeq(1))?;

        let (_, fingerprint) = read_manifest_with_fingerprint(directory.path())?;
        let snapshot = Arc::new(FlatSnapshot {
            segments: Vec::new(),
            tombstones: Vec::new(),
        });

        // Isolated cache state: invalidation, prefix invalidation, and clear
        // all advance the epoch for the affected directory and reject any
        // in-flight insert whose epoch was captured beforehand.
        let mut local = SnapshotCache::default();
        let epoch_before = local.epoch_for(directory.path());
        local.invalidate(directory.path());
        assert_ne!(local.epoch_for(directory.path()), epoch_before);
        assert!(
            !local.insert_if_current(directory.path(), fingerprint, &snapshot, epoch_before),
            "stale insert captured before invalidation must be rejected"
        );
        assert!(!local.entries.contains_key(directory.path()));

        let current_epoch = local.epoch_for(directory.path());
        assert!(
            local.insert_if_current(directory.path(), fingerprint, &snapshot, current_epoch),
            "insert with current epoch must succeed"
        );
        assert!(local.entries.contains_key(directory.path()));

        let parent = directory.path().parent().unwrap_or(directory.path());
        local.invalidate_under(parent);
        assert_ne!(local.epoch_for(directory.path()), current_epoch);
        assert!(
            !local.insert_if_current(directory.path(), fingerprint, &snapshot, current_epoch),
            "stale insert captured before ancestor invalidation must be rejected"
        );
        assert!(!local.entries.contains_key(directory.path()));

        let after_prefix = local.epoch_for(directory.path());
        assert!(local.insert_if_current(directory.path(), fingerprint, &snapshot, after_prefix));
        local.clear();
        assert_ne!(local.epoch_for(directory.path()), after_prefix);
        assert!(
            !local.insert_if_current(directory.path(), fingerprint, &snapshot, after_prefix),
            "stale insert captured before clear must be rejected"
        );
        assert!(!local.entries.contains_key(directory.path()));

        // Process-wide cache: capture epoch as `FlatInt8MmapIndex::open` does,
        // run `invalidate_snapshot_cache` while the open is in flight, and
        // verify the stale snapshot is rejected and not retained.
        let observed_epoch = snapshot_cache_epoch(directory.path()).expect("snapshot cache lock");
        invalidate_snapshot_cache(directory.path());
        assert!(
            !insert_cached_snapshot(directory.path(), fingerprint, &snapshot, observed_epoch),
            "process-wide cache must reject insert after concurrent invalidation"
        );
        assert!(
            !cached_snapshot_directories().contains(&directory.path().to_path_buf()),
            "rejected stale entry must not be retained in snapshot_cache()"
        );
        Ok(())
    }

    #[test]
    fn unrelated_directory_invalidation_keeps_cached_snapshot() -> Result<()> {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let snapshot = Arc::new(FlatSnapshot {
            segments: Vec::new(),
            tombstones: Vec::new(),
        });
        let fingerprint = [7_u8; 32];

        let mut local = SnapshotCache::default();
        let epoch_a = local.epoch_for(dir_a.path());
        // Invalidating an unrelated directory or store prefix must not poison
        // an in-flight open or evict an already-cached entry for `dir_a`.
        local.invalidate(dir_b.path());
        local.invalidate_under(dir_b.path());
        assert_eq!(local.epoch_for(dir_a.path()), epoch_a);
        assert!(
            local.insert_if_current(dir_a.path(), fingerprint, &snapshot, epoch_a),
            "in-flight open for dir_a succeeds after dir_b invalidation"
        );
        local.invalidate(dir_b.path());
        local.invalidate_under(dir_b.path());
        assert!(
            local.entries.contains_key(dir_a.path()),
            "cached snapshot for dir_a survives unrelated invalidations"
        );
        Ok(())
    }
}
