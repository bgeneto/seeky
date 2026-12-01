//! Canonical, privacy-safe engine configuration snapshot (SPEC-0002 R24,
//! schema 2 of §10.4.6).
//!
//! Only engine-owned settings that can change ranking, filter behavior, or a
//! measured search latency are included. Paths, credentials, timestamps,
//! logging destinations, and host/user identity are excluded. The authoritative
//! `RankingConfig` document is the single source for every ranking and snippet
//! knob; `search` carries only delivery, limits, filters, and the query cache.

use crate::Result;
use seeky_core::{ActiveModelDescriptor, Backend, QueryCacheConfig, RankingConfig};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Canonical semantic configuration plus its digest.
#[derive(Clone, Debug)]
pub struct EngineConfigSnapshot {
    value: Value,
}

impl EngineConfigSnapshot {
    /// Schema version this build emits; the declared v1.1 bump of R41.
    pub const SCHEMA_VERSION: u32 = 2;

    /// Canonical JSON: sorted keys, compact separators, UTF-8, no trailing
    /// newline, shortest round-trippable numbers.
    #[must_use]
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(&self.value).expect("canonical JSON of a value cannot fail")
    }

    /// Lowercase SHA-256 of `canonical_json()`'s UTF-8 bytes.
    #[must_use]
    pub fn sha256(&self) -> String {
        let digest = Sha256::digest(self.canonical_json().as_bytes());
        format!("{digest:x}")
    }

    /// The schema version of this snapshot (always [`Self::SCHEMA_VERSION`]).
    #[must_use]
    pub fn schema_version(&self) -> u32 {
        Self::SCHEMA_VERSION
    }

    pub(crate) fn build(
        backend: &Backend,
        model: Option<&ActiveModelDescriptor>,
        intra_op_threads: u32,
        ranking: &RankingConfig,
        query_cache: QueryCacheConfig,
    ) -> Result<Self> {
        let provider = match backend {
            Backend::Auto | Backend::Cpu => "cpu",
            Backend::WebGpu => "webgpu",
            Backend::Npu => "npu",
        };
        let models = match model {
            Some(model) => json!([{
                "task": model.role.task(),
                "id": model.id,
                "revision": model.revision,
                "variant": model.variant_id,
                "dimension": model.dimension,
                "sha256": model.sha256,
                "provider": model.provider.label(),
                "preprocessing": model.preprocessing,
            }]),
            None => json!([]),
        };
        // The ranking document is the single source for every ranking and
        // snippet knob; re-parsing its canonical JSON keeps keys and numbers
        // identical to `RankingConfig::sha256()`.
        let ranking_document: Value =
            serde_json::from_str(&ranking.canonical_json()).unwrap_or(Value::Null);
        let query_cache_capacity = if query_cache.enabled {
            Value::from(query_cache.capacity)
        } else {
            Value::Null
        };
        let value = json!({
            "schema_version": Self::SCHEMA_VERSION,
            "search": {
                "default_limit": 20,
                "interactive_max_hits": 50,
                "evaluation_max_hits": 1000,
                "delivery": {
                    "emissions": ["instant", "hybrid", "refined", "reranked"],
                    "max_active_sessions": crate::session::MAX_VISIBLE_SESSIONS,
                },
                "filters": {
                    "pushdown": ["extension", "modified", "folder", "size"],
                    "post_fallback": true,
                    "metadata_fields": ["extension", "modified", "folder", "size"],
                },
                "query_cache": {
                    "enabled": query_cache.enabled,
                    "capacity": query_cache_capacity,
                },
            },
            "models": models,
            "execution": {
                "provider": provider,
                "intra_op_threads": intra_op_threads,
                "inter_op_threads": 1,
                "query_batch": 1,
            },
            "ranking": {
                "config": ranking_document,
                "sha256": ranking.sha256(),
                "version": ranking.version,
            },
        });
        Ok(Self { value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_json_is_compact_and_sorted() {
        let snapshot = EngineConfigSnapshot::build(
            &Backend::Cpu,
            None,
            4,
            &RankingConfig::default(),
            QueryCacheConfig::default(),
        )
        .expect("snapshot");
        let json = snapshot.canonical_json();
        assert!(!json.contains('\n'));
        assert!(!json.contains(": "));
        assert!(json.starts_with("{\"execution\":"));
        assert!(json.contains("\"models\":[]"));
        assert!(json.contains("\"schema_version\":2"));
        assert_eq!(snapshot.sha256().len(), 64);
        assert!(snapshot.sha256().chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn snapshot_embedding_the_ranking_document_matches_its_hash() {
        // SPEC-0002-R42: `ranking.sha256` equals the ranking document's digest.
        let ranking = RankingConfig::default();
        let snapshot = EngineConfigSnapshot::build(
            &Backend::Cpu,
            None,
            2,
            &ranking,
            QueryCacheConfig::default(),
        )
        .expect("snapshot");
        let value: Value = serde_json::from_str(&snapshot.canonical_json()).expect("json");
        assert_eq!(value["ranking"]["sha256"], ranking.sha256());
        assert_eq!(
            value["ranking"]["version"].as_u64(),
            Some(u64::from(ranking.version))
        );
        assert_eq!(
            value["ranking"]["config"],
            serde_json::from_str::<Value>(&ranking.canonical_json()).expect("canonical")
        );
    }
}
