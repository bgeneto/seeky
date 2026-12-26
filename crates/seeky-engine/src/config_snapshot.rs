//! Canonical, privacy-safe engine configuration snapshot (SPEC-0002 R24,
//! schema 2 of §10.4.6).
//!
//! Only engine-owned settings that can change ranking, filter behavior, or a
//! measured search latency are included. Paths, credentials, timestamps,
//! logging destinations, and host/user identity are excluded. The authoritative
//! `RankingConfig` document is the single source for every ranking and snippet
//! knob; `search` carries only delivery, limits, filters, and the query cache.

use crate::Result;
use seeky_core::{
    ActiveModelDescriptor, Backend, ComponentRoutingEntry, QueryCacheConfig, RankingConfig,
};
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
        models: &[ActiveModelDescriptor],
        intra_op_threads: u32,
        ranking: &RankingConfig,
        query_cache: QueryCacheConfig,
        routing: &[ComponentRoutingEntry],
    ) -> Result<Self> {
        let provider = match backend {
            Backend::Auto | Backend::Cpu => "cpu",
            Backend::WebGpu => "webgpu",
            Backend::Npu => "npu",
        };
        // The effective provider of each neural role, in fixed role order. A
        // backend of `Auto` resolves per role (for example a WebGPU query
        // session and a CPU indexing session), so the single `provider` key
        // above cannot describe it; this array can (SPEC-0012-R62). Only the
        // role and the provider label are recorded: model identity, GPU names,
        // and driver versions are host or asset facts with their own single
        // source, and a role with no provider (disabled or not installed)
        // records `null` instead of a fabricated CPU label. The entry is
        // configuration, not runtime state, so a session moving `Ready` to
        // `Active` does not change the digest.
        let routing = routing
            .iter()
            .map(|entry| {
                json!({
                    "role": entry.role,
                    "provider": entry.provider.as_ref().map(seeky_core::ProviderId::label),
                })
            })
            .collect::<Vec<_>>();
        let mut models: Vec<&ActiveModelDescriptor> = models.iter().collect();
        models.sort_by_key(|model| (model.role.task(), model.id.as_str()));
        let models = models
            .into_iter()
            .map(|model| {
                json!({
                    "task": model.role.task(),
                    "id": model.id,
                    "revision": model.revision,
                    "variant": model.variant_id,
                    "dimension": model.dimension,
                    "sha256": model.sha256,
                    "provider": model.provider.label(),
                    "preprocessing": model.preprocessing,
                })
            })
            .collect::<Vec<_>>();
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
                "routing": routing,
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

    fn routing_entry(
        role: seeky_core::ComponentRole,
        status: seeky_core::ComponentStatus,
        provider: Option<seeky_core::ProviderId>,
    ) -> ComponentRoutingEntry {
        ComponentRoutingEntry {
            role,
            status,
            model_id: Some("model".into()),
            variant_id: Some("int8".into()),
            provider,
            gpu_device: None,
        }
    }

    #[test]
    fn snapshot_json_is_compact_and_sorted() {
        let snapshot = EngineConfigSnapshot::build(
            &Backend::Cpu,
            &[],
            4,
            &RankingConfig::default(),
            QueryCacheConfig::default(),
            &[],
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
            &[],
            2,
            &ranking,
            QueryCacheConfig::default(),
            &[],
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

    #[test]
    fn config_snapshot_records_per_role_hybrid_routing() {
        // SPEC-0002-R42 (routing), SPEC-0012-R62: an `Auto` backend that routes
        // the query role to WebGPU and the others to CPU must not read as one
        // flattened `cpu` provider, and the array is additive to schema 2.
        let webgpu = seeky_core::ProviderId {
            kind: seeky_core::ProviderKind::WebGpu,
            supplier: seeky_core::EpSupplier::Native,
            device_index: 0,
        };
        let cpu = seeky_core::ProviderId::cpu();
        let routing = vec![
            routing_entry(
                seeky_core::ComponentRole::QueryEmbedding,
                seeky_core::ComponentStatus::Active,
                Some(webgpu),
            ),
            routing_entry(
                seeky_core::ComponentRole::IndexingEmbedding,
                seeky_core::ComponentStatus::Active,
                Some(cpu),
            ),
            routing_entry(
                seeky_core::ComponentRole::Reranking,
                seeky_core::ComponentStatus::Disabled,
                None,
            ),
            routing_entry(
                seeky_core::ComponentRole::Ocr,
                seeky_core::ComponentStatus::Ready,
                Some(webgpu),
            ),
        ];
        let snapshot = EngineConfigSnapshot::build(
            &Backend::Auto,
            &[],
            8,
            &RankingConfig::default(),
            QueryCacheConfig::default(),
            &routing,
        )
        .expect("snapshot");
        let value: Value = serde_json::from_str(&snapshot.canonical_json()).expect("json");
        // The requested policy key is unchanged (additive change only).
        assert_eq!(value["execution"]["provider"], "cpu");
        assert_eq!(value["schema_version"], 2);
        let entries = value["execution"]["routing"]
            .as_array()
            .expect("routing array");
        assert_eq!(entries.len(), 4);
        let roles: Vec<&str> = entries
            .iter()
            .map(|entry| entry["role"].as_str().expect("role"))
            .collect();
        assert_eq!(
            roles,
            ["query_embedding", "indexing_embedding", "reranking", "ocr"]
        );
        assert_eq!(entries[0]["provider"], "webgpu/native/0");
        assert_eq!(entries[1]["provider"], "cpu/native/0");
        // A disabled or not-installed role has no effective provider: the key
        // is null rather than a fabricated CPU label.
        assert!(entries[2]["provider"].is_null());
        assert_eq!(entries[3]["provider"], "webgpu/native/0");
        // No model identity, GPU name, or driver version leaks into the digest.
        let json = snapshot.canonical_json();
        assert!(!json.contains("\"model_id\""));
        assert!(!json.contains("gpu_device"));
        // A role's runtime status (`ready` versus `active`) is not
        // configuration, so it must not change the digest.
        let loaded = vec![routing_entry(
            seeky_core::ComponentRole::Ocr,
            seeky_core::ComponentStatus::Active,
            Some(webgpu),
        )];
        let ready = vec![routing_entry(
            seeky_core::ComponentRole::Ocr,
            seeky_core::ComponentStatus::Ready,
            Some(webgpu),
        )];
        let build = |routing: &[ComponentRoutingEntry]| {
            EngineConfigSnapshot::build(
                &Backend::Auto,
                &[],
                8,
                &RankingConfig::default(),
                QueryCacheConfig::default(),
                routing,
            )
            .expect("snapshot")
            .sha256()
        };
        assert_eq!(build(&loaded), build(&ready));
        // The routing is part of the hashed configuration.
        assert_ne!(snapshot.sha256(), build(&[]));
    }
}
