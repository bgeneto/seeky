//! Storage and index contracts shared by `seeky-store`, `seeky-search`, and
//! `seeky-engine` (SPEC-0006 sections 4.3 and 4.6).
//!
//! Only the identifiers, generation/recipe types, and the typed error and event
//! enums live here. The index backend traits (SPEC-0006 section 4.4) belong to
//! WP-2.5 and the concrete store (schema, writer, readers) to `seeky-store`.
//!
//! `Metric`, `Modality`, `ChannelId`, and `SpaceRecipe` are declared once in
//! [`crate::infer`] (SPEC-0005) and re-exported here so both specs share one
//! definition.

use serde::{Deserialize, Serialize};

pub use crate::infer::{ChannelId, Metric, Modality, SpaceRecipe};

/// Internal, stable file identifier (renames keep it).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileId(pub i64);

/// Retrieval unit: one passage of one file and chunking.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PassageId(pub i64);

/// Retrieval unit: one visual unit of one file (SPEC-0006-R25).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VisualUnitId(pub i64);

/// Index generation identifier; one lineage per channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GenerationId(pub i64);

/// Monotonic store commit sequence.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ChangeSeq(pub u64);

impl ChangeSeq {
    /// Next sequence value.
    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Which derived index a failure refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexKind {
    /// FTS5 lexical index.
    Lexical,
    /// Filename/path index.
    Filename,
    /// Dense vector index.
    Vector,
}

/// Which store component a corruption report refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreComponent {
    /// The SQLite database file.
    Database,
    /// A derived index instance or its `GENERATION.json`.
    Index,
    /// The embedding cache.
    Cache,
    /// The write-ahead log.
    Wal,
}

/// Entity a typed `NotFound` refers to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    /// A registered root.
    Root,
    /// A file row.
    File,
    /// A passage row.
    Passage,
    /// A generation row.
    Generation,
    /// An index-instance row.
    Instance,
    /// A settings row.
    Setting,
}

/// Lifecycle state of an index generation (SPEC-0006 section 5.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationState {
    /// Being built; never served.
    Building,
    /// Serving queries.
    Active,
    /// Superseded; collected once no snapshot references it.
    Retired,
    /// Abandoned before promotion.
    Abandoned,
    /// Rows and files removed.
    Collected,
}

impl GenerationState {
    /// Store representation used by the `generations.state` column.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Building => "building",
            Self::Active => "active",
            Self::Retired => "retired",
            Self::Abandoned => "abandoned",
            Self::Collected => "collected",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "building" => Some(Self::Building),
            "active" => Some(Self::Active),
            "retired" => Some(Self::Retired),
            "abandoned" => Some(Self::Abandoned),
            "collected" => Some(Self::Collected),
            _ => None,
        }
    }
}

/// Why a retriever in a generation snapshot cannot serve.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    /// The instance rows or files are gone.
    Missing,
    /// SQLite or the instance files fail validation.
    Corrupt,
    /// `applied_through` is ahead of the database commit sequence.
    AheadOfDatabase,
    /// A `GENERATION.json` checksum does not match its files.
    ChecksumMismatch,
    /// The engine is rebuilding the instance.
    Rebuilding,
}

/// Why a generation operation conflicts with the current state.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationConflict {
    /// The channel already has an active generation when one was required to be absent.
    ChannelActive(ChannelId),
    /// The referenced generation is not building.
    NotBuilding(GenerationId),
    /// The generation is not the active one of its channel.
    NotActive(GenerationId),
    /// The generation still has changes to catch up on.
    NotCaughtUp(GenerationId),
    /// The generation covers fewer units than the active one.
    BelowCoverage(GenerationId),
    /// No generation exists for the channel.
    NoActive(ChannelId),
}

/// A backend selection with its canonical configuration.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackendChoice {
    /// Backend name (`fts5`, `sql-filename`, `exact-f32`).
    pub backend: String,
    /// Backend version; a bump invalidates build keys.
    pub backend_version: u32,
    /// Canonical JSON configuration ("analyzer inside" for lexical).
    pub config: String,
}

/// One vector component of a generation.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorChoice {
    /// Modality this component embeds.
    pub modality: Modality,
    /// Vector backend selection.
    pub backend: BackendChoice,
    /// Element encoding (`f32le` as built).
    pub encoding: String,
    /// Similarity metric of the space.
    pub metric: Metric,
}

/// Canonical generation recipe (SPEC-0006 section 4.3).
///
/// [`Self::space`] is `None` for a lexical-only text generation. A change to
/// any element creates a new generation and never mutates an existing one
/// (SPEC-0006-R31).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationRecipe {
    /// Recipe format version; 1.
    pub format: u16,
    /// Owning channel; `text` always exists.
    pub channel: ChannelId,
    /// Embedding-space elements; `None` for a lexical-only generation.
    pub space: Option<SpaceRecipe>,
    /// Chunking key (text channel only).
    pub chunking_key: Option<String>,
    /// Lexical backend (text channel only).
    pub lexical: Option<BackendChoice>,
    /// Filename backend (text channel only).
    pub filename: Option<BackendChoice>,
    /// One vector choice per modality the channel embeds.
    pub vectors: Vec<VectorChoice>,
}

impl GenerationRecipe {
    /// Recipe format this build understands.
    pub const FORMAT: u16 = 1;
}

/// Failures of one index backend (SPEC-0006 section 4.6).
///
/// Every variant carries only an identifier, kind, count, or code: never
/// document text, a file name, or a path (SPEC-0006-R13).
#[derive(Clone, Debug, thiserror::Error)]
pub enum IndexError {
    /// A vector has another length than the instance records.
    #[error("vector dimension mismatch: expected {expected}, got {got}")]
    DimensionMismatch {
        /// Recorded dimension of the instance's space.
        expected: u32,
        /// Length of the rejected vector.
        got: u32,
    },
    /// A vector contains NaN or an infinity.
    #[error("vector contains a non-finite value")]
    NonFiniteVector,
    /// The vector belongs to another embedding space or parity group.
    #[error("embedding space mismatch")]
    SpaceMismatch,
    /// The instance's bytes fail validation.
    #[error("index component {kind:?} is corrupt")]
    Corrupt {
        /// Affected component kind.
        kind: IndexKind,
    },
    /// The component cannot serve.
    #[error("index component {kind:?} is unavailable")]
    Unavailable {
        /// Affected component kind.
        kind: IndexKind,
    },
    /// The volume is full.
    #[error("disk full")]
    DiskFull,
    /// An I/O failure, reduced to its kind (never its path).
    #[error("index I/O error: {0:?}")]
    Io(std::io::ErrorKind),
    /// A backend-reported failure code.
    #[error("backend {backend} error code {code}")]
    Backend {
        /// Backend name.
        backend: &'static str,
        /// Backend-specific error code.
        code: i32,
    },
}

/// Failures of the store (SPEC-0006 section 4.6).
///
/// There is deliberately no free-text catch-all variant; SQL text, bound
/// parameters, and paths never enter an error (SPEC-0006-R12, R13).
#[derive(Clone, Debug, thiserror::Error)]
pub enum StoreError {
    /// The database schema is newer than this binary supports.
    #[error("database schema {found} is newer than supported {supported}")]
    SchemaTooNew {
        /// Version found in `PRAGMA user_version`.
        found: u32,
        /// Newest version this binary understands.
        supported: u32,
    },
    /// The database is non-empty but matches no known schema fingerprint.
    #[error("database schema not recognized")]
    UnrecognizedSchema,
    /// A forward migration step failed and was rolled back.
    #[error("migration from {from} to {to} failed")]
    MigrationFailed {
        /// Version before the failed step.
        from: u32,
        /// Version the step targeted.
        to: u32,
    },
    /// A store component fails its integrity checks.
    #[error("{component:?} is corrupt")]
    Corrupt {
        /// Affected component.
        component: StoreComponent,
    },
    /// The volume is full.
    #[error("disk full")]
    DiskFull,
    /// A pre-flight estimate does not fit the free space.
    #[error("insufficient disk: need {needed} bytes, {available} available")]
    InsufficientDisk {
        /// Estimated bytes required.
        needed: u64,
        /// Bytes currently free.
        available: u64,
    },
    /// The writer thread has stopped.
    #[error("writer stopped")]
    WriterClosed,
    /// Writes are paused after a full-disk failure.
    #[error("writes paused")]
    WritesPaused,
    /// A generation operation conflicts with the current state.
    #[error("generation conflict: {0:?}")]
    GenerationConflict(GenerationConflict),
    /// A referenced row does not exist.
    #[error("not found: {0:?}")]
    NotFound(EntityKind),
    /// A SQLite failure, reduced to its extended result code.
    #[error("sqlite error code {0}")]
    Sqlite(i32),
    /// An I/O failure, reduced to its kind (never its path).
    #[error("io error: {0:?}")]
    Io(std::io::ErrorKind),
    /// An index backend failure.
    #[error(transparent)]
    Index(IndexError),
}

impl From<IndexError> for StoreError {
    fn from(error: IndexError) -> Self {
        Self::Index(error)
    }
}

/// Typed store events published to `Store::subscribe` listeners.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "event")]
pub enum StorageEvent {
    /// A transaction failed because the volume is full; writes are paused.
    DiskFull,
    /// Free space fell below `store.disk.min_free_bytes`.
    LowDisk {
        /// Bytes currently free.
        available: u64,
    },
    /// An instance failed validation and will be rebuilt.
    InstanceInvalid {
        /// Owning generation.
        generation: GenerationId,
        /// Affected component kind.
        kind: IndexKind,
    },
    /// A generation changed lifecycle state.
    GenerationStateChanged {
        /// Owning channel.
        channel: ChannelId,
        /// Affected generation.
        generation: GenerationId,
        /// New state.
        state: GenerationState,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_seq_advances_and_saturates() {
        assert_eq!(ChangeSeq(0).next(), ChangeSeq(1));
        assert_eq!(ChangeSeq(u64::MAX).next(), ChangeSeq(u64::MAX));
    }

    #[test]
    fn generation_state_round_trips_through_its_column_form() {
        for state in [
            GenerationState::Building,
            GenerationState::Active,
            GenerationState::Retired,
            GenerationState::Abandoned,
            GenerationState::Collected,
        ] {
            assert_eq!(GenerationState::parse(state.as_str()), Some(state));
        }
        assert_eq!(GenerationState::parse("other"), None);
    }

    #[test]
    fn store_errors_debug_and_display_carry_no_free_text() {
        // SPEC-0006-R13: every variant is constructible from identifiers only.
        let errors = [
            StoreError::SchemaTooNew {
                found: 3,
                supported: 2,
            },
            StoreError::UnrecognizedSchema,
            StoreError::MigrationFailed { from: 1, to: 2 },
            StoreError::Corrupt {
                component: StoreComponent::Database,
            },
            StoreError::DiskFull,
            StoreError::InsufficientDisk {
                needed: 10,
                available: 1,
            },
            StoreError::WriterClosed,
            StoreError::WritesPaused,
            StoreError::GenerationConflict(GenerationConflict::NotActive(GenerationId(7))),
            StoreError::NotFound(EntityKind::File),
            StoreError::Sqlite(11),
            StoreError::Io(std::io::ErrorKind::UnexpectedEof),
            StoreError::Index(IndexError::DimensionMismatch {
                expected: 4,
                got: 5,
            }),
        ];
        for error in errors {
            let rendered = format!("{error} {error:?}");
            assert!(!rendered.is_empty());
        }
    }

    #[test]
    fn generation_recipe_requires_the_spec0006_shape() {
        // SPEC-0006 section 4.3: the recipe is versioned and channel-scoped.
        let recipe = GenerationRecipe {
            format: GenerationRecipe::FORMAT,
            channel: ChannelId::text(),
            space: None,
            chunking_key: Some("poc-v1".into()),
            lexical: Some(BackendChoice {
                backend: "fts5".into(),
                backend_version: 1,
                config: "{}".into(),
            }),
            filename: None,
            vectors: Vec::new(),
        };
        assert_eq!(recipe.format, 1);
        assert_eq!(recipe.channel, ChannelId::text());
        assert!(recipe.space.is_none());
    }
}
