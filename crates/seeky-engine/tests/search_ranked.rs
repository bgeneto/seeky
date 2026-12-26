//! SPEC-0010-R58 and R4 acceptance tests for the evaluation-only ranked path.
//!
//! Hardware-free: a lexical engine and synthetic corpora only. The tests name
//! [`Engine::search_ranked`] through `seeky-engine`; the diagnostics types are
//! re-exported so a consumer never names `seeky-core` directly.

#![allow(clippy::unwrap_used)]

mod common;

use common::{TestDir, lexical_engine, repo_path};
use seeky_core::{RankingStage, RerankOutcome};
use seeky_engine::{RankedOutcome, SearchMode, SearchOptions, SearchRequest};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type TestResult = Result<(), Box<dyn Error>>;

const NEEDLE: &str =
    "The needle appears in this benchmark document so lexical retrieval can find it. ";

fn write(root: &Path, relative: &str, content: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)?;
    Ok(path)
}

fn index_corpus(
    test_dir: &TestDir,
    files: &[(&str, &str)],
) -> Result<(seeky_engine::Engine, PathBuf), Box<dyn Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for (relative, content) in files {
        write(&corpus, relative, content)?;
    }
    let engine = lexical_engine(test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    Ok((engine, corpus))
}

fn eval_request(query: &str, limit: usize) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(limit),
        utc_offset_minutes: None,
        typing: false,
    }
}

fn eval_options() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    }
}

/// SPEC-0010-R58: the bench reads signals, dedupe, rerank, stages, and
/// shortfall from the one evaluation entry point.
#[test]
fn bench_reads_ablation_signals_through_search_ranked() -> TestResult {
    let test_dir = TestDir::new("ranked-bench-reads")?;
    let files: Vec<(String, String)> = (0..6)
        .map(|index| (format!("doc-{index}.txt"), format!("{NEEDLE} body {index}")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let (engine, _corpus) = index_corpus(&test_dir, &refs)?;

    let ranked: RankedOutcome =
        engine.search_ranked(&eval_request("needle", 4), &eval_options())?;

    // The config provenance is the engine's authoritative ranking config.
    let config = engine.ranking_config();
    assert_eq!(ranked.ranking.config_version, config.version);
    assert_eq!(ranked.ranking.config_hash, config.config_hash());
    assert_eq!(ranked.ranking.config_hash.len(), 64);

    // Stage events, per-document signals, the dedupe report, and the rerank
    // outcome are exactly the fields seeky-bench records (SPEC-0010 §4.3).
    assert!(
        ranked
            .ranking
            .stages
            .iter()
            .any(|event| event.stage == RankingStage::Analyze)
    );
    assert!(
        ranked
            .ranking
            .stages
            .iter()
            .any(|event| event.stage == RankingStage::Retrieve)
    );
    assert!(
        ranked
            .ranking
            .stages
            .iter()
            .any(|event| event.stage == RankingStage::Fuse)
    );
    assert!(
        ranked
            .ranking
            .stages
            .iter()
            .any(|event| event.stage == RankingStage::Document)
    );
    assert!(!ranked.ranking.signals.is_empty());
    assert!(ranked.ranking.dedupe.is_some());
    assert!(matches!(ranked.ranking.rerank, RerankOutcome::Disabled));
    assert!(!ranked.ranking.hits.is_empty());
    assert!(ranked.ranking.hits.iter().all(|hit| hit.score.is_finite()));

    // The frozen v1 response keeps its shape and carries the same hits.
    let response = serde_json::to_value(&ranked.outcome.response)?;
    let keys: Vec<&str> = response
        .as_object()
        .expect("response object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["backend", "hits", "semantic_used", "took_ms"]);
    assert_eq!(
        ranked.outcome.response.hits.len(),
        ranked.ranking.hits.len()
    );
    assert_eq!(ranked.outcome.depth.requested_hits, 4);
    assert!(ranked.outcome.filter.is_none());

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R58 (inspection): the evaluation method never reaches the shell.
#[test]
fn search_ranked_is_not_a_shell_command() -> TestResult {
    let mut sources = String::new();
    for relative in ["apps/desktop/src-tauri/src", "apps/desktop/src"] {
        let dir = repo_path(relative);
        if !dir.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                for nested in std::fs::read_dir(&path)? {
                    let nested = nested?.path();
                    if matches!(
                        nested.extension().and_then(|value| value.to_str()),
                        Some("rs" | "ts" | "tsx")
                    ) {
                        sources.push_str(&std::fs::read_to_string(&nested)?);
                    }
                }
                continue;
            }
            if matches!(
                path.extension().and_then(|value| value.to_str()),
                Some("rs" | "ts" | "tsx")
            ) {
                sources.push_str(&std::fs::read_to_string(&path)?);
            }
        }
    }
    for forbidden in ["search_ranked", "RankedOutcome", "RankingDiagnostics"] {
        assert!(
            !sources.contains(forbidden),
            "{forbidden} leaked into the shell"
        );
    }
    Ok(())
}

/// SPEC-0010-R58: the diagnostics carry IDs, scores, and counts only — never
/// the query, a title, a file name, or a path.
#[test]
fn ranking_diagnostics_contain_no_content_or_paths() -> TestResult {
    let test_dir = TestDir::new("ranked-privacy")?;
    let (engine, corpus) = index_corpus(
        &test_dir,
        &[
            (
                "sentinel-file-name.txt",
                "sentinelcontenttoken sentinelbodytoken here",
            ),
            (
                "other-sentinel-name.txt",
                "sentinelcontenttoken appears again",
            ),
        ],
    )?;
    let ranked = engine.search_ranked(&eval_request("sentinelcontenttoken", 5), &eval_options())?;
    assert!(!ranked.ranking.hits.is_empty(), "the sentinel must match");

    let debug = format!("{:?}", ranked.ranking);
    let json = serde_json::to_string(&ranked.ranking)?;
    let corpus_text = corpus.to_string_lossy().to_string();
    for secret in [
        "sentinelcontenttoken",
        "sentinelbodytoken",
        "sentinel-file-name",
        "other-sentinel-name",
        corpus_text.as_str(),
    ] {
        assert!(!debug.contains(secret), "{secret} leaked into Debug");
        assert!(!json.contains(secret), "{secret} leaked into JSON");
    }
    // A rule identity, not query text, is what the diagnostics may carry.
    assert!(
        ranked
            .ranking
            .query_rules
            .iter()
            .all(|rule| !format!("{rule:?}").contains("sentinelcontenttoken"))
    );
    assert_eq!(ranked.ranking.config_hash.len(), 64);

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R4: the frozen v1 configuration snapshot fixture is byte-exact
/// and the declared schema-2 bump preserves every v1-owned search value.
#[test]
fn v1_config_snapshot_is_byte_identical() -> TestResult {
    use sha2::{Digest, Sha256};

    // The fixture is the frozen v1 document (SPEC-0002 §9.5.7, schema 1) with
    // a pinned `intra_op_threads`; it is never re-captured across the bump.
    const FROZEN_SHA256: &str = "9a6a48adcfc857efc7e2141e51b44009616633d61afa68b5f926bba254739ca7";
    let bytes = std::fs::read(repo_path(
        "crates/seeky-engine/tests/fixtures/config-snapshot-v1.json",
    ))?;
    let digest = Sha256::digest(&bytes);
    assert_eq!(format!("{digest:x}"), FROZEN_SHA256);

    // Canonical: re-serializing the parsed document reproduces the exact bytes.
    let frozen: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        serde_json::to_string(&frozen)?.as_bytes(),
        bytes.as_slice(),
        "the v1 fixture is not canonical"
    );
    assert_eq!(frozen["schema_version"], 1);
    assert!(frozen.get("ranking").is_none());

    // The current build emits the declared schema-2 document, but the v1-owned
    // limits and filters do not move.
    let test_dir = TestDir::new("ranked-v1-fixture")?;
    let (engine, _corpus) = index_corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let live: serde_json::Value =
        serde_json::from_str(&engine.config_snapshot()?.canonical_json())?;
    assert_eq!(live["schema_version"], 2);
    assert!(live["ranking"].is_object());
    for key in [
        "default_limit",
        "interactive_max_hits",
        "evaluation_max_hits",
        "filters",
    ] {
        assert_eq!(live["search"][key], frozen["search"][key], "{key} moved");
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R69 / ADR-0077: hidden `files.doc_context` indexed on passage 0
/// boosts bilingual month-name queries against numeric dates (while suppressing
/// due dates) and never leaks into returned extractive snippets.
#[test]
fn doc_context_boosts_retrieval_without_leaking_into_snippets() -> TestResult {
    let test_dir = TestDir::new("doc-context-snippet-isolation")?;
    let march_bill = "LUZNORTE DISTRIBUIDORA S.A.\n\
                      FATURA ELETRONICA - GRUPO B RESIDENCIAL\n\
                      Instalacao: 77102944   Referencia: 03/2026   Vencimento: 14/04/2026\n\
                      Consumo Ativo kWh: 342   Total Fatura: R$ 279,29\n";
    let oct_bill = "SOLARGRID REGIONAL DISTRIBUICAO\n\
                    NOTA FISCAL DE CONSUMO ELETRICO\n\
                    Mes/Ano Ref: 10/2026   Vencimento: 18/11/2026\n\
                    Consumo Medido: 395 kWh   Valor Total: R$ 344,70\n";
    let (engine, _corpus) = index_corpus(
        &test_dir,
        &[
            ("scan_7419.txt", march_bill),
            ("download_991.txt", oct_bill),
        ],
    )?;

    // Portuguese month-name query matches the 03/2026 bill at rank #1.
    let pt_res = engine.search_ranked(
        &eval_request("fatura luznorte março 2026", 5),
        &eval_options(),
    )?;
    assert!(
        !pt_res.outcome.response.hits.is_empty(),
        "PT query must match"
    );
    assert!(
        pt_res.outcome.response.hits[0]
            .path
            .ends_with("scan_7419.txt"),
        "expected March 2026 bill first, got {}",
        pt_res.outcome.response.hits[0].path
    );
    // English month-name query also matches the 03/2026 bill at rank #1.
    let en_res = engine.search_ranked(&eval_request("luznorte march 2026", 5), &eval_options())?;
    assert!(
        !en_res.outcome.response.hits.is_empty(),
        "EN query must match"
    );
    assert!(
        en_res.outcome.response.hits[0]
            .path
            .ends_with("scan_7419.txt"),
        "expected March 2026 bill first for EN query, got {}",
        en_res.outcome.response.hits[0].path
    );
    // Due date (14/04/2026) must NOT pollute April queries.
    let apr_res = engine.search_ranked(&eval_request("abril", 5), &eval_options())?;
    assert!(
        apr_res.outcome.response.hits.is_empty(),
        "due date 14/04/2026 must not match 'abril'"
    );
    // Hidden doc_context string must NEVER leak into user-visible snippets.
    for hit in pt_res
        .outcome
        .response
        .hits
        .iter()
        .chain(en_res.outcome.response.hits.iter())
    {
        assert!(
            !hit.snippet.contains("2026-03"),
            "hidden doc_context leaked into snippet: {}",
            hit.snippet
        );
        assert!(
            !hit.snippet.to_lowercase().contains("march"),
            "hidden EN month leaked into PT bill snippet: {}",
            hit.snippet
        );
    }

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0007-R60 / SPEC-0010-R69 / ADR-0081: OCR-populated `files.doc_context`
/// boosts bilingual retrieval without leaking into user-visible snippets.
#[test]
fn ocr_doc_context_boosts_retrieval_and_rerank_without_leaking_into_snippets() -> TestResult {
    let test_dir = TestDir::new("ocr-doc-context-retrieval")?;
    let (engine, _corpus) = index_corpus(
        &test_dir,
        &[(
            "fatura_energia_ocr.txt",
            "DANFE NOTA FISCAL DE ENERGIA ELETRICA\nReferencia: 10/2026\nVencimento: 09/11/2026\n",
        )],
    )?;

    let res = engine.search_ranked(&eval_request("energia outubro 2026", 5), &eval_options())?;
    assert!(
        !res.outcome.response.hits.is_empty(),
        "bilingual date context must match 'outubro' for numeric 10/2026 bill"
    );
    assert!(
        res.outcome.response.hits[0]
            .path
            .ends_with("fatura_energia_ocr.txt")
    );
    assert!(
        !res.outcome.response.hits[0].snippet.contains("2026-10"),
        "doc_context must never leak into snippet: {}",
        res.outcome.response.hits[0].snippet
    );

    engine.shutdown()?;
    Ok(())
}

/// SPEC-0006-R45 / ADR-0083: the store's shared filename fold (`fold::fold_into`)
/// agrees with the query analyzer's fold (`seeky_search::analyze`) on Latin
/// fixtures in both NFC and NFD forms.
#[test]
fn filename_fold_agrees_with_query_fold_on_latin_fixtures() {
    let fixtures = [
        "Renovação",
        "PRESTAÇÃO",
        "Orçamento",
        "Relatório",
        "manutenção",
        "cópia",
        "idêntica",
        "café",
        "naïve",
        "über",
        "résumé",
        "São",
        "Fornecimento",
        "a\u{0303}o",
        "e\u{0301}tica",
        "c\u{0327}a\u{0303}o",
        "Crème",
        "Español",
        "Łódź",
    ];
    let config = seeky_core::QueryConfig::default();
    let env = seeky_search::QueryEnvironment::default();
    for fixture in fixtures {
        let filename_folded = seeky_store::fold_filename_text(fixture);
        let analysis = seeky_search::analyze(fixture, &config, &env);
        assert_eq!(
            analysis.lexical_keys.len(),
            1,
            "single-token fixture {fixture:?} should produce one analyzed lexical key"
        );
        assert_eq!(
            filename_folded, analysis.lexical_keys[0],
            "filename fold must match query fold for {fixture:?}"
        );
    }
}
