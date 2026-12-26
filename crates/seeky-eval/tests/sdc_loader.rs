//! SDC loader acceptance tests (SPEC-0003 R3/R4).

#![allow(clippy::unwrap_used)] // Test helpers are outside #[test] functions.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use seeky_eval::{
    AnswerUnit, EvaluationConfiguration, QueryCategory, QueryKind, Split, load_sdc,
    replaced_judgment_sets,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct SdcFixture {
    _dir: TempDir,
    corpus: PathBuf,
    qrels: PathBuf,
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn json_line(value: &Value) -> String {
    format!("{}\n", serde_json::to_string(value).unwrap())
}

fn provenance() -> Value {
    json!({
        "drafted_by": "human:reviewer-a",
        "verified_by": ["human:reviewer-a"],
        "state": "verified",
        "adjudicated_by": null
    })
}

#[allow(clippy::too_many_lines)]
fn make_fixture() -> SdcFixture {
    let dir = TempDir::new().unwrap();
    let corpus = dir.path().join("corpus");
    let qrels = dir.path().join("qrels");
    let d1_text = "alpha beta gamma";
    let d2_text = "alpha beta";
    let d3_text = "fn main";
    let docs = [
        (
            "doc-1",
            "files/documents/doc-1.txt",
            d1_text,
            "document",
            "1",
            "false",
            Some(("ver-1", 1, false)),
        ),
        (
            "doc-2",
            "files/documents/doc-2.txt",
            d2_text,
            "document",
            "2",
            "true",
            Some(("ver-1", 2, true)),
        ),
        (
            "doc-3",
            "files/code/code-1.txt",
            d3_text,
            "source_code",
            "3",
            "false",
            None,
        ),
    ];
    let mut file_entries = Vec::new();
    let mut corpus_rows = Vec::new();
    for (id, path, text, class, source, _is_latest_str, version) in &docs {
        write(&corpus.join(*path), text);
        let content = fs::read(corpus.join(*path)).unwrap();
        file_entries.push(json!({
            "path": path,
            "byte_count": content.len(),
            "sha256": sha256(&content)
        }));
        let (version_group_id, version_number, is_latest) = (*version)
            .map_or((None, None, None), |(group, number, latest)| {
                (Some(group), Some(number), Some(latest))
            });
        corpus_rows.push(json!({
            "_id": id,
            "title": id,
            "text": text,
            "metadata": {
                "relative_path": path,
                "media_type": "text/plain",
                "format": "txt",
                "languages": ["en"],
                "file_class": class,
                "source_set_id": "fixture",
                "source_item_id": source,
                "source_sha256": "a".repeat(64),
                "content_sha256": sha256(&content),
                "text_sha256": sha256(text.as_bytes()),
                "byte_count": content.len(),
                "modified_at": "2024-01-01T00:00:00Z",
                "render_recipe_id": "txt-v1",
                "duplicate_cluster_ids": if *id == "doc-3" { json!([]) } else { json!(["ver-1"]) },
                "version_group_id": version_group_id,
                "version_number": version_number,
                "is_latest": is_latest,
                "boilerplate_family_ids": []
            }
        }));
    }
    let passages = [
        ("doc-1:p:1", "doc-1", "alpha beta", 0, 10, "paragraph"),
        ("doc-2:p:1", "doc-2", "alpha beta", 0, 10, "paragraph"),
        ("doc-3:p:1", "doc-3", "fn main", 0, 7, "code"),
    ];
    let mut passage_rows = Vec::new();
    for (id, document_id, text, start, end, kind) in passages {
        passage_rows.push(json!({
            "_id": id,
            "document_id": document_id,
            "text": text,
            "start_utf8": start,
            "end_utf8": end,
            "text_sha256": sha256(text.as_bytes()),
            "kind": kind,
            "locator": {"page": 1, "block_id": id},
            "boilerplate_family_id": null
        }));
    }
    let extraction_truth = docs.iter().map(|(id, _, text, _, _, _, _)| {
        json!({
            "document_id": id,
            "locator": {"page": 1},
            "text": text,
            "text_sha256": sha256(text.as_bytes()),
            "truth_origin": "generator-known"
        })
    });
    let duplicate_clusters = json!({
        "cluster_id": "ver-1",
        "kind": "version",
        "canonical_document_id": "doc-2",
        "member_document_ids": ["doc-1", "doc-2"]
    });
    let versions = json!({
        "version_group_id": "ver-1",
        "members": [
            {"document_id": "doc-1", "version_number": 1, "is_latest": false, "changed_passages": []},
            {"document_id": "doc-2", "version_number": 2, "is_latest": true, "changed_passages": [
                {"change": "modified", "from_passage_id": "doc-1:p:1", "to_passage_id": "doc-2:p:1"}
            ]}
        ]
    });
    write_jsonl(&corpus.join("corpus.jsonl"), &corpus_rows);
    write_jsonl(&corpus.join("passages.jsonl"), &passage_rows);
    write_jsonl(
        &corpus.join("extraction-truth.jsonl"),
        &extraction_truth.collect::<Vec<_>>(),
    );
    write(
        &corpus.join("duplicate-clusters.jsonl"),
        &json_line(&duplicate_clusters),
    );
    write(&corpus.join("versions.jsonl"), &json_line(&versions));

    let queries = [
        ("q1", "alpha", "en", "en", "conceptual", "default"),
        ("q2", "alpha", "pt", "pt", "conceptual", "default"),
        ("q3", "main", "en", "en", "code_search", "code_enabled"),
        ("q4", "nothing", "en", "en", "conceptual", "default"),
    ];
    let query_rows: Vec<_> = queries
        .iter()
        .map(|(id, text, language, slice, category, configuration)| {
            json!({
                "_id": id,
                "text": text,
                "language": language,
                "target_languages": [language],
                "language_slice": slice,
                "category": category,
                "configuration": configuration,
                "split": "dev",
                "filters": null,
                "provenance": provenance()
            })
        })
        .collect();
    let document_qrels = [
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q1", "document_id": "doc-1",
            "document_text_sha256": sha256(d1_text.as_bytes()), "grade": 3,
            "evidence_passage_ids": ["doc-1:p:1"], "subtopic_labels": [],
            "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q1", "document_id": "doc-2",
            "document_text_sha256": sha256(d2_text.as_bytes()), "grade": 2,
            "evidence_passage_ids": ["doc-2:p:1"], "subtopic_labels": [],
            "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q2", "document_id": "doc-2",
            "document_text_sha256": sha256(d2_text.as_bytes()), "grade": 1,
            "evidence_passage_ids": [], "subtopic_labels": [],
            "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q3", "document_id": "doc-3",
            "document_text_sha256": sha256(d3_text.as_bytes()), "grade": 3,
            "evidence_passage_ids": ["doc-3:p:1"], "subtopic_labels": [],
            "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q4", "document_id": "doc-1",
            "document_text_sha256": sha256(d1_text.as_bytes()), "grade": 0,
            "evidence_passage_ids": [], "subtopic_labels": [],
            "provenance": provenance()
        }),
    ];
    let passage_qrels = [
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q1", "document_id": "doc-1",
            "passage_id": "doc-1:p:1", "passage_text_sha256": sha256(b"alpha beta"),
            "grade": 3, "evidence_spans": [], "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q1", "document_id": "doc-2",
            "passage_id": "doc-2:p:1", "passage_text_sha256": sha256(b"alpha beta"),
            "grade": 2, "evidence_spans": [], "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q2", "document_id": "doc-2",
            "passage_id": "doc-2:p:1", "passage_text_sha256": sha256(b"alpha beta"),
            "grade": 1, "evidence_spans": [], "provenance": provenance()
        }),
        json!({
            "judgment_set_id": "sdc-smoke-v1", "query_id": "q3", "document_id": "doc-3",
            "passage_id": "doc-3:p:1", "passage_text_sha256": sha256(b"fn main"),
            "grade": 3, "evidence_spans": [], "provenance": provenance()
        }),
    ];
    write_jsonl(&qrels.join("queries.dev.jsonl"), &query_rows);
    write_jsonl(&qrels.join("qrels.dev.documents.jsonl"), &document_qrels);
    write_jsonl(&qrels.join("qrels.dev.passages.jsonl"), &passage_qrels);
    write(
        &qrels.join("reviewers.json"),
        "{\"reviewer-a\":\"verifier\"}\n",
    );

    write_manifest(&corpus, file_entries);
    write_judgment_manifest(&qrels);
    SdcFixture {
        _dir: dir,
        corpus,
        qrels,
    }
}

fn write_jsonl(path: &Path, rows: &[Value]) {
    let content: String = rows
        .iter()
        .map(|row| format!("{}\n", serde_json::to_string(row).unwrap()))
        .collect();
    write(path, &content);
}

fn write_manifest(corpus: &Path, mut file_entries: Vec<Value>) {
    file_entries.sort_by(|left, right| {
        left["path"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["path"].as_str().unwrap_or_default())
    });
    let sidecars = [
        "corpus.jsonl",
        "passages.jsonl",
        "extraction-truth.jsonl",
        "duplicate-clusters.jsonl",
        "versions.jsonl",
    ]
    .into_iter()
    .map(|name| {
        (
            name.to_owned(),
            sha256(&fs::read(corpus.join(name)).unwrap()),
        )
    })
    .collect::<BTreeMap<_, _>>();
    let default_roots = vec!["files/documents".to_owned()];
    let code_enabled_roots = vec!["files/documents".to_owned(), "files/code".to_owned()];
    let corpus_hash = sha256(
        &serde_json::to_vec(&json!({
            "files": &file_entries,
            "sidecars": &sidecars,
            "default_roots": &default_roots,
            "code_enabled_roots": &code_enabled_roots
        }))
        .unwrap(),
    );
    let manifest = json!({
        "schema_version": 1,
        "corpus_id": "sdc-smoke",
        "profile_sha256": "a".repeat(64),
        "source_set_sha256": "b".repeat(64),
        "seed": "sdc-smoke-v1",
        "generator_version": "0.1.0",
        "renderer_lock_sha256": "c".repeat(64),
        "document_count": 3,
        "passage_count": 3,
        "default_roots": default_roots,
        "code_enabled_roots": code_enabled_roots,
        "files": file_entries,
        "sidecars": sidecars,
        "corpus_hash": corpus_hash
    });
    write(
        &corpus.join("manifest.json"),
        &serde_json::to_string_pretty(&manifest).unwrap(),
    );
}

fn write_judgment_manifest(qrels: &Path) {
    let mut file_sha256 = BTreeMap::new();
    for name in [
        "queries.dev.jsonl",
        "qrels.dev.documents.jsonl",
        "qrels.dev.passages.jsonl",
    ] {
        file_sha256.insert(
            name.to_owned(),
            sha256(&fs::read(qrels.join(name)).unwrap()),
        );
    }
    let query_hash = file_sha256["queries.dev.jsonl"].clone();
    let manifest = json!({
        "schema_version": 1,
        "judgment_set_id": "sdc-smoke-v1",
        "state": "frozen",
        "split_seed": "sdc-smoke-v1",
        "compatible_corpus_hashes": [corpus_hash(qrels)],
        "query_counts": {"dev": 4, "test": 0},
        "query_file_sha256": {"dev": query_hash},
        "file_sha256": file_sha256,
        "test_pool_system_ids": [],
        "supersedes": null,
        "test_exposure": "not-applicable"
    });
    write(
        &qrels.join("judgment-set.json"),
        &serde_json::to_string_pretty(&manifest).unwrap(),
    );
}

fn corpus_hash(qrels: &Path) -> String {
    let corpus = qrels.parent().unwrap().join("corpus");
    let manifest: Value =
        serde_json::from_slice(&fs::read(corpus.join("manifest.json")).unwrap()).unwrap();
    manifest["corpus_hash"].as_str().unwrap().to_owned()
}

#[test]
fn sdc_smoke_loads_with_all_sidecars() {
    let fixture = make_fixture();
    let dataset = load_sdc(
        &fixture.corpus,
        &fixture.qrels,
        Split::Dev,
        EvaluationConfiguration::Default,
    )
    .unwrap();
    assert_eq!(dataset.id, "sdc-smoke");
    assert_eq!(dataset.queries().len(), 3);
    assert!(dataset.document("doc-3").is_none());
    assert_eq!(dataset.duplicate_family("doc-1"), Some("doc-1"));
    assert_eq!(dataset.document_judgments("q1").len(), 2);
    assert_eq!(dataset.document_judgments("q4")[0].grade, 0);
    assert!(dataset.document_judgments("q3").is_empty());
}

#[test]
fn sdc_configuration_filters_documents_and_queries() {
    let fixture = make_fixture();
    let dataset = load_sdc(
        &fixture.corpus,
        &fixture.qrels,
        Split::Dev,
        EvaluationConfiguration::CodeEnabled,
    )
    .unwrap();
    assert_eq!(dataset.queries().len(), 4);
    assert!(dataset.document("doc-3").is_some());
    assert_eq!(dataset.document_judgments("q3").len(), 1);
}

#[test]
fn sdc_rejects_stale_corpus_and_qrel_hashes() {
    let fixture = make_fixture();
    fs::write(fixture.corpus.join("files/documents/doc-1.txt"), "changed").unwrap();
    assert_eq!(
        load_sdc(
            &fixture.corpus,
            &fixture.qrels,
            Split::Dev,
            EvaluationConfiguration::Default
        )
        .unwrap_err()
        .code(),
        "HASH_MISMATCH"
    );

    let fixture = make_fixture();
    let path = fixture.qrels.join("qrels.dev.documents.jsonl");
    let content = fs::read_to_string(&path)
        .unwrap()
        .replace(&sha256(b"alpha beta gamma"), &sha256(b"stale"));
    fs::write(&path, content).unwrap();
    write_judgment_manifest(&fixture.qrels);
    assert_eq!(
        load_sdc(
            &fixture.corpus,
            &fixture.qrels,
            Split::Dev,
            EvaluationConfiguration::Default
        )
        .unwrap_err()
        .code(),
        "HASH_MISMATCH"
    );
}

#[test]
fn sdc_rejects_draft_or_unverified_judgments() {
    let fixture = make_fixture();
    let path = fixture.qrels.join("queries.dev.jsonl");
    let content = fs::read_to_string(&path).unwrap().replacen(
        "\"state\":\"verified\"",
        "\"state\":\"draft\"",
        1,
    );
    fs::write(&path, content).unwrap();
    write_judgment_manifest(&fixture.qrels);
    assert_eq!(
        load_sdc(
            &fixture.corpus,
            &fixture.qrels,
            Split::Dev,
            EvaluationConfiguration::Default
        )
        .unwrap_err()
        .code(),
        "FROZEN_REQUIRED"
    );
}

/// SPEC-0004-R22: no set that is still a draft, and no set that holds one
/// draft record, reaches a benchmark.
#[test]
fn draft_judgment_set_is_not_benchmark_eligible() {
    let refusal = |fixture: &SdcFixture| load_dev(fixture).unwrap_err().code();
    for state in ["draft", "split_frozen"] {
        let fixture = make_fixture();
        let path = fixture.qrels.join("judgment-set.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["state"] = json!(state);
        fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        assert_eq!(refusal(&fixture), "FROZEN_REQUIRED", "{state}");
    }
    for name in [
        "queries.dev.jsonl",
        "qrels.dev.documents.jsonl",
        "qrels.dev.passages.jsonl",
    ] {
        let fixture = make_fixture();
        let path = fixture.qrels.join(name);
        let content = fs::read_to_string(&path).unwrap().replacen(
            "\"state\":\"verified\"",
            "\"state\":\"draft\"",
            1,
        );
        fs::write(&path, content).unwrap();
        write_judgment_manifest(&fixture.qrels);
        assert_eq!(refusal(&fixture), "FROZEN_REQUIRED", "{name}");
    }
}

#[test]
fn sdc_rejects_partial_or_extra_output_files() {
    let fixture = make_fixture();
    write(&fixture.corpus.join("files/documents/extra.txt"), "extra");
    assert_eq!(
        load_sdc(
            &fixture.corpus,
            &fixture.qrels,
            Split::Dev,
            EvaluationConfiguration::Default
        )
        .unwrap_err()
        .code(),
        "SCHEMA"
    );
}

#[test]
fn graded_qrels_validate_evidence_and_hashes() {
    let fixture = make_fixture();
    let path = fixture.qrels.join("qrels.dev.documents.jsonl");
    let content = fs::read_to_string(&path)
        .unwrap()
        .replacen("doc-1:p:1", "missing:p:1", 1);
    fs::write(&path, content).unwrap();
    write_judgment_manifest(&fixture.qrels);
    assert_eq!(
        load_sdc(
            &fixture.corpus,
            &fixture.qrels,
            Split::Dev,
            EvaluationConfiguration::Default
        )
        .unwrap_err()
        .code(),
        "DANGLING_REFERENCE"
    );
}

/// Regression: `sdc-generator judgments freeze-split` keys
/// `query_file_sha256` by split name (`dev`), and the loader used to look it
/// up by file name, so the first published set failed with
/// `FROZEN_REQUIRED`. Loads the committed `sdc-smoke-v1` set as published
/// (SPEC-0003 R3, SPEC-0004 §5.4).
#[test]
fn committed_sdc_smoke_v1_loads_as_published() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dataset = load_sdc(
        &root.join("bench/corpora/sdc/sdc-smoke"),
        &root.join("bench/qrels/sdc/sdc-smoke-v1"),
        Split::Dev,
        EvaluationConfiguration::Default,
    )
    .unwrap();
    assert_eq!(dataset.id, "sdc-smoke");
    assert!(!dataset.queries().is_empty());
}

/// SPEC-0004-R12, R26: the default run of the committed smoke set asks its
/// eight categories without code; only a code-enabled run reads source code
/// and asks the questions about it.
#[test]
fn smoke_default_and_code_runs_use_disjoint_configurations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let load = |configuration| {
        load_sdc(
            &root.join("bench/corpora/sdc/sdc-smoke"),
            &root.join("bench/qrels/sdc/sdc-smoke-v1"),
            Split::Dev,
            configuration,
        )
        .unwrap()
    };
    let count = |dataset: &seeky_eval::Dataset| {
        let mut counts = BTreeMap::new();
        for query in dataset.queries() {
            *counts.entry(query.category.as_str()).or_insert(0) += 1;
        }
        counts
    };

    let default = load(EvaluationConfiguration::Default);
    let categories = count(&default);
    assert_eq!(categories.len(), 8, "{categories:?}");
    assert!(categories.values().all(|&queries| queries >= 5));
    for query in default.queries() {
        assert_eq!(query.configuration, EvaluationConfiguration::Default);
        assert_ne!(query.category, QueryCategory::CodeSearch);
    }

    let code = load(EvaluationConfiguration::CodeEnabled);
    assert!(count(&code)["code_search"] >= 5);
    for query in code.queries() {
        assert_eq!(
            query.category == QueryCategory::CodeSearch,
            query.configuration == EvaluationConfiguration::CodeEnabled,
            "{}",
            query.id
        );
    }

    let corpus = fs::read_to_string(root.join("bench/corpora/sdc/sdc-smoke/corpus.jsonl")).unwrap();
    let source_code: Vec<String> = corpus
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["metadata"]["file_class"] == "source_code")
        .map(|row| row["_id"].as_str().unwrap().to_owned())
        .collect();
    assert!(!source_code.is_empty());
    for id in &source_code {
        assert!(default.document(id).is_none(), "{id}");
        assert!(code.document(id).is_some(), "{id}");
    }
}

/// SPEC-0004-R30: a published set has no kinds. The fields that it does not
/// have must not change the hash that its records carry.
#[test]
fn a_set_without_kinds_keeps_its_hash() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let load = |configuration| {
        load_sdc(
            &root.join("bench/corpora/sdc/sdc-smoke"),
            &root.join("bench/qrels/sdc/sdc-smoke-v1"),
            Split::Dev,
            configuration,
        )
        .unwrap()
        .query_set_sha256()
        .to_owned()
    };
    assert_eq!(
        load(EvaluationConfiguration::Default),
        "7fdbaa702fb1da39b65d17f52f46047d6f17785d3816c88af100d3005543eba3"
    );
    assert_eq!(
        load(EvaluationConfiguration::CodeEnabled),
        "9a4d3ff94eeb2fa7c874a9618f2f44b0225901f5e902ff889692586fe4aa3e9b"
    );
}

/// Change one query of the fixture and publish the set again.
fn edit_query(fixture: &SdcFixture, id: &str, edit: impl Fn(&mut Value)) {
    let path = fixture.qrels.join("queries.dev.jsonl");
    let rows: Vec<Value> = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["_id"] == id {
                edit(&mut row);
            }
            row
        })
        .collect();
    write_jsonl(&path, &rows);
    write_judgment_manifest(&fixture.qrels);
}

fn load_dev(fixture: &SdcFixture) -> seeky_eval::Result<seeky_eval::Dataset> {
    load_sdc(
        &fixture.corpus,
        &fixture.qrels,
        Split::Dev,
        EvaluationConfiguration::Default,
    )
}

/// SPEC-0004-R30: the loader reads the kind and the answer of a question, and
/// refuses what the closed list of §4.5 does not have.
#[test]
fn a_kind_goes_with_its_category_and_its_answer() {
    let with = |category: &str, kind: &str, answer: Option<&str>| {
        let fixture = make_fixture();
        edit_query(&fixture, "q1", |row| {
            row["category"] = json!(category);
            row["kind"] = json!(kind);
            row["answer"] = json!(answer);
        });
        load_dev(&fixture)
    };
    let query = |dataset: &seeky_eval::Dataset| {
        let query = &dataset.queries()[0];
        assert_eq!(query.id, "q1");
        (query.kind, query.answer)
    };

    let dataset = with("known_item", "title", Some("family")).unwrap();
    assert_eq!(
        query(&dataset),
        (Some(QueryKind::Title), Some(AnswerUnit::Family))
    );
    let dataset = with("known_item", "folder", None).unwrap();
    assert_eq!(query(&dataset), (Some(QueryKind::Folder), None));
    let dataset = load_dev(&make_fixture()).unwrap();
    assert_eq!(query(&dataset), (None, None));

    for (category, kind, answer, word) in [
        ("conceptual", "title", Some("family"), "known_item"),
        ("known_item", "poem", Some("family"), "poem"),
        ("known_item", "title", Some("any"), "any"),
        ("known_item", "title", None, "family"),
        ("known_item", "folder", Some("family"), "file"),
        ("known_item", "no_answer", None, "negative_queries"),
    ] {
        let error = with(category, kind, answer).unwrap_err();
        assert_eq!(error.code(), "SCHEMA", "{category} {kind} {answer:?}");
        assert!(error.to_string().contains(word), "{error}");
    }
}

/// SPEC-0003-R44: a line of judgment sets, the newest first.
#[test]
fn a_set_names_every_set_that_it_replaces() {
    let fixture = make_fixture();
    let sets = fixture.qrels.parent().unwrap().join("sets");
    let publish = |name: &str, replaces: Option<&str>| {
        let target = sets.join(name);
        fs::create_dir_all(&target).unwrap();
        for entry in fs::read_dir(&fixture.qrels).unwrap() {
            let entry = entry.unwrap();
            let text = fs::read_to_string(entry.path())
                .unwrap()
                .replace("sdc-smoke-v1", name);
            fs::write(target.join(entry.file_name()), text).unwrap();
        }
        let manifest = target.join("judgment-set.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        value["supersedes"] = json!(replaces);
        for (file, hash) in value["file_sha256"].as_object_mut().unwrap() {
            *hash = json!(sha256(&fs::read(target.join(file)).unwrap()));
        }
        value["query_file_sha256"]["dev"] = value["file_sha256"]["queries.dev.jsonl"].clone();
        fs::write(&manifest, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    };
    let load = |name: &str| {
        load_sdc(
            &fixture.corpus,
            &sets.join(name),
            Split::Dev,
            EvaluationConfiguration::Default,
        )
    };
    publish("desk-v1", None);
    publish("desk-v2", Some("desk-v1"));
    publish("desk-v3", Some("desk-v2"));
    assert!(load("desk-v1").unwrap().supersedes.is_empty());
    assert_eq!(load("desk-v2").unwrap().supersedes, ["desk-v1"]);
    assert_eq!(load("desk-v3").unwrap().supersedes, ["desk-v2", "desk-v1"]);

    // A line with a hole would count one question twice.
    publish("lost-v2", Some("lost-v1"));
    let error = load("lost-v2").unwrap_err();
    assert_eq!(error.code(), "DANGLING_REFERENCE");
    assert!(error.to_string().contains("lost-v1"), "{error}");

    publish("ring-v1", Some("ring-v2"));
    publish("ring-v2", Some("ring-v1"));
    assert_eq!(load("ring-v2").unwrap_err().code(), "SCHEMA");
}

/// SPEC-0003-R44: the three published sets of the first corpus are one line.
#[test]
fn the_published_line_of_judgment_sets_is_known() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/qrels/sdc");
    for (set, replaced) in [
        ("sdc-v1", &[][..]),
        ("sdc-v2", &["sdc-v1"][..]),
        ("sdc-v3", &["sdc-v2", "sdc-v1"][..]),
    ] {
        assert_eq!(replaced_judgment_sets(&root.join(set)).unwrap(), replaced);
    }
}

fn read_rows(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Put one more document, `doc-4`, into the corpus and publish both again.
fn add_document(
    fixture: &SdcFixture,
    format: &str,
    text: &str,
    passage: Option<&str>,
    truth: Option<&str>,
) {
    let path = "files/documents/doc-4.bin";
    let content = b"the bytes of doc-4";
    write(&fixture.corpus.join(path), "the bytes of doc-4");
    let corpus = fixture.corpus.join("corpus.jsonl");
    let mut rows = read_rows(&corpus);
    let mut row = rows[0].clone();
    row["_id"] = json!("doc-4");
    row["title"] = json!("doc-4");
    row["text"] = json!(text);
    let metadata = &mut row["metadata"];
    metadata["relative_path"] = json!(path);
    metadata["format"] = json!(format);
    metadata["content_sha256"] = json!(sha256(content));
    metadata["byte_count"] = json!(content.len());
    metadata["text_sha256"] = json!(sha256(text.as_bytes()));
    metadata["duplicate_cluster_ids"] = json!([]);
    metadata["version_group_id"] = Value::Null;
    metadata["version_number"] = Value::Null;
    metadata["is_latest"] = Value::Null;
    rows.push(row);
    write_jsonl(&corpus, &rows);

    let passages = fixture.corpus.join("passages.jsonl");
    let mut passage_rows = read_rows(&passages);
    if let Some(passage) = passage {
        let mut row = passage_rows[0].clone();
        row["_id"] = json!("doc-4:p:1");
        row["document_id"] = json!("doc-4");
        row["text"] = json!(passage);
        row["start_utf8"] = json!(0);
        row["end_utf8"] = json!(passage.len());
        row["text_sha256"] = json!(sha256(passage.as_bytes()));
        passage_rows.push(row);
        write_jsonl(&passages, &passage_rows);
    }
    if let Some(truth) = truth {
        let path = fixture.corpus.join("extraction-truth.jsonl");
        let mut rows = read_rows(&path);
        rows.push(json!({
            "document_id": "doc-4",
            "locator": {"page": 1},
            "text": truth,
            "text_sha256": sha256(truth.as_bytes()),
            "truth_origin": "generator-known"
        }));
        write_jsonl(&path, &rows);
    }

    let manifest: Value =
        serde_json::from_slice(&fs::read(fixture.corpus.join("manifest.json")).unwrap()).unwrap();
    let mut files = manifest["files"].as_array().unwrap().clone();
    files.push(json!({"path": path, "byte_count": content.len(), "sha256": sha256(content)}));
    write_manifest(&fixture.corpus, files);
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.corpus.join("manifest.json")).unwrap()).unwrap();
    manifest["document_count"] = json!(rows.len());
    manifest["passage_count"] = json!(passage_rows.len());
    write(
        &fixture.corpus.join("manifest.json"),
        &serde_json::to_string_pretty(&manifest).unwrap(),
    );
    write_judgment_manifest(&fixture.qrels);
}

/// Judge `doc-4` for the question `q1` and publish the set again.
fn judge_doc_4(fixture: &SdcFixture, text: &str, grade: u8, evidence: &[&str]) {
    let path = fixture.qrels.join("qrels.dev.documents.jsonl");
    let mut rows = read_rows(&path);
    rows.retain(|row| row["document_id"] != "doc-4");
    let mut row = rows[0].clone();
    row["document_id"] = json!("doc-4");
    row["document_text_sha256"] = json!(sha256(text.as_bytes()));
    row["grade"] = json!(grade);
    row["evidence_passage_ids"] = json!(evidence);
    rows.push(row);
    write_jsonl(&path, &rows);
    write_judgment_manifest(&fixture.qrels);
}

// SPEC-0004-R28
#[test]
fn only_a_file_without_text_may_have_an_empty_text() {
    let refused = |format: &str, text: &str, passage: Option<&str>, truth: Option<&str>| {
        let fixture = make_fixture();
        add_document(&fixture, format, text, passage, truth);
        load_dev(&fixture).unwrap_err().code()
    };
    for format in ["picture", "empty-pdf"] {
        let fixture = make_fixture();
        add_document(&fixture, format, "", None, None);
        let dataset = load_dev(&fixture).unwrap();
        assert_eq!(dataset.document("doc-4").unwrap().text, "", "{format}");

        assert_eq!(refused(format, "words", None, None), "SCHEMA", "{format}");
        assert_eq!(
            refused(format, "", Some("words"), None),
            "SCHEMA",
            "{format}"
        );
        assert_eq!(
            refused(format, "", None, Some("words")),
            "SCHEMA",
            "{format}"
        );
    }
    for format in ["txt", "pdf", "json"] {
        assert_eq!(refused(format, "", None, None), "SCHEMA", "{format}");
    }
}

// SPEC-0004-R28
#[test]
fn a_file_without_text_is_judged_by_its_name() {
    let fixture = make_fixture();
    add_document(&fixture, "picture", "", None, None);
    for grade in 0..=3 {
        judge_doc_4(&fixture, "", grade, &[]);
        let dataset = load_dev(&fixture).unwrap();
        assert!(
            dataset
                .document_judgments("q1")
                .iter()
                .any(|judgment| judgment.document_id == "doc-4" && judgment.grade == grade),
            "{grade}"
        );
    }
    for grade in 1..=3 {
        judge_doc_4(&fixture, "", grade, &["doc-1:p:1"]);
        let error = load_dev(&fixture).unwrap_err();
        assert_eq!(error.code(), "SCHEMA", "{grade}");
        assert!(error.to_string().contains("without text"), "{error}");
    }

    // A file with text still needs its evidence.
    let fixture = make_fixture();
    add_document(&fixture, "txt", "words", Some("words"), None);
    judge_doc_4(&fixture, "words", 2, &[]);
    assert_eq!(load_dev(&fixture).unwrap_err().code(), "SCHEMA");
}

/// SPEC-0003-R21: the hash names the judgments, not whether the test split was
/// read. Only the top-level marker is left out of it.
#[test]
fn the_exposure_marker_does_not_change_the_judgment_hash() {
    let fixture = make_fixture();
    let path = fixture.qrels.join("judgment-set.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["test_exposure"] = json!("unexposed");
    // The same words elsewhere are part of the judgments.
    manifest["comment"] = json!(r#""test_exposure": "exposed""#);
    manifest["nested"] = json!({"test_exposure": "exposed"});
    let unexposed = serde_json::to_string_pretty(&manifest).unwrap();
    let load = |text: &str| {
        write(&path, text);
        load_dev(&fixture).unwrap().judgment_set_hash
    };
    // A set that was not read keeps the hash of its bytes.
    let declared = load(&unexposed);
    assert_eq!(declared, sha256(unexposed.as_bytes()));

    let marker = "\n  \"test_exposure\": \"unexposed\"";
    assert_eq!(unexposed.matches(marker).count(), 1);
    let exposed = unexposed.replace(marker, "\n  \"test_exposure\": \"exposed\"");
    assert_eq!(load(&exposed), declared);

    for changed in [
        format!("{exposed}\n"),
        exposed.replace("\"split_seed\": ", "\"split_seed\":  "),
        // The first match is the one inside `nested`.
        exposed.replacen(
            "\"test_exposure\": \"exposed\"",
            "\"test_exposure\": \"unexposed\"",
            1,
        ),
    ] {
        assert_ne!(changed, exposed);
        assert_ne!(load(&changed), declared, "{changed}");
    }
}

/// A row of `negative_queries.<split>.jsonl`.
fn unanswered(id: &str, split: &str) -> Value {
    json!({
        "_id": id,
        "text": "epsilon zeta",
        "language": "en",
        "kind": "no_answer",
        "reason": "subject_missing",
        "split": split,
        "provenance": provenance()
    })
}

/// Publish the fixture with questions without an answer in `dev`, then apply
/// `update` to the manifest of the set.
fn publish_unanswered(fixture: &SdcFixture, rows: &[Value], update: impl FnOnce(&mut Value)) {
    write_jsonl(&fixture.qrels.join("negative_queries.dev.jsonl"), rows);
    write_jsonl(&fixture.qrels.join("negative_queries.test.jsonl"), &[]);
    let path = fixture.qrels.join("judgment-set.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["negative_query_counts"] = json!({"dev": rows.len(), "test": 0});
    for name in ["negative_queries.dev.jsonl", "negative_queries.test.jsonl"] {
        let digest = sha256(&fs::read(fixture.qrels.join(name)).unwrap());
        manifest["file_sha256"][name] = json!(digest);
    }
    update(&mut manifest);
    write(&path, &serde_json::to_string_pretty(&manifest).unwrap());
}

/// SPEC-0004-R32: the questions have a place of their own. The queries of the
/// set and their hash stay what they are.
#[test]
fn questions_without_an_answer_are_read_beside_the_queries() {
    let plain = load_dev(&make_fixture()).unwrap();
    assert!(plain.questions_without_answer().is_empty());

    let fixture = make_fixture();
    let mut changed = unanswered("none-2", "dev");
    changed["reason"] = json!("value_changed");
    publish_unanswered(&fixture, &[changed, unanswered("none-1", "dev")], |_| {});
    let dataset = load_dev(&fixture).unwrap();
    let ids: Vec<_> = dataset
        .questions_without_answer()
        .iter()
        .map(|question| (question.id.as_str(), question.text.as_str()))
        .collect();
    assert_eq!(
        ids,
        [("none-1", "epsilon zeta"), ("none-2", "epsilon zeta")]
    );
    assert_eq!(dataset.queries().len(), plain.queries().len());
    assert_eq!(dataset.query_set_sha256(), plain.query_set_sha256());
    assert!(!dataset.contains_query("none-1"));
    assert_ne!(dataset.judgment_set_hash, plain.judgment_set_hash);
}

/// SPEC-0004-R32: an older set has a file with this name that no hash pins. A
/// set without the counts is read as before.
#[test]
fn a_set_without_the_counts_leaves_the_file_unread() {
    let fixture = make_fixture();
    write(
        &fixture.qrels.join("negative_queries.dev.jsonl"),
        "not even JSON\n",
    );
    let dataset = load_dev(&fixture).unwrap();
    assert!(dataset.questions_without_answer().is_empty());
}

/// SPEC-0004-R32
#[test]
fn the_hash_and_the_count_of_questions_without_an_answer_are_checked() {
    let load = |update: &dyn Fn(&mut Value)| {
        let fixture = make_fixture();
        publish_unanswered(&fixture, &[unanswered("none-1", "dev")], |manifest| {
            update(manifest);
        });
        load_dev(&fixture).map(|_| ())
    };
    load(&|_| {}).unwrap();

    let error = load(&|manifest| {
        manifest["file_sha256"]["negative_queries.dev.jsonl"] = json!("0".repeat(64));
    })
    .unwrap_err();
    assert_eq!(error.code(), "HASH_MISMATCH", "{error}");

    let error = load(&|manifest| manifest["negative_query_counts"]["dev"] = json!(2)).unwrap_err();
    assert_eq!(error.code(), "SCHEMA", "{error}");
    assert!(
        error.to_string().contains("negative_query_counts.dev"),
        "{error}"
    );

    // The set has both files or it is not published, whichever split is read.
    for name in ["negative_queries.dev.jsonl", "negative_queries.test.jsonl"] {
        let error = load(&|manifest| {
            manifest["file_sha256"]
                .as_object_mut()
                .unwrap()
                .remove(name);
        })
        .unwrap_err();
        assert_eq!(error.code(), "FROZEN_REQUIRED", "{name}: {error}");
        assert!(error.to_string().contains(name), "{error}");
    }
}

/// SPEC-0004-R32
#[test]
fn a_question_without_an_answer_that_is_not_publishable_is_refused() {
    let refused = |edit: &dyn Fn(&mut Value)| {
        let fixture = make_fixture();
        let mut row = unanswered("none-1", "dev");
        edit(&mut row);
        publish_unanswered(&fixture, &[row], |_| {});
        load_dev(&fixture).unwrap_err()
    };
    for (field, value, code, word) in [
        ("_id", json!(""), "SCHEMA", "nonempty"),
        ("text", json!(""), "SCHEMA", "nonempty"),
        ("language", json!(" "), "SCHEMA", "language"),
        ("kind", json!("title"), "SCHEMA", "no_answer"),
        ("reason", json!("forgotten"), "SCHEMA", "forgotten"),
        ("split", json!("test"), "SCHEMA", "split"),
        ("split", json!("train"), "SCHEMA", "split"),
        ("_id", json!("q1"), "DUPLICATE_ID", "also a query"),
    ] {
        let error = refused(&|row| row[field] = value.clone());
        assert_eq!(error.code(), code, "{field} {value}: {error}");
        assert!(error.to_string().contains(word), "{error}");
    }

    let error = refused(&|row| row["provenance"]["state"] = json!("draft"));
    assert_eq!(error.code(), "FROZEN_REQUIRED", "{error}");
    let error = refused(&|row| row["provenance"]["verified_by"] = json!([]));
    assert_eq!(error.code(), "PROVENANCE_INCOMPLETE", "{error}");

    let fixture = make_fixture();
    let row = unanswered("none-1", "dev");
    publish_unanswered(&fixture, &[row.clone(), row], |_| {});
    assert_eq!(load_dev(&fixture).unwrap_err().code(), "DUPLICATE_ID");
}

/// SPEC-0004-R32: a question without an answer has no judgment of any grade.
#[test]
fn a_judgment_of_a_question_without_an_answer_is_refused() {
    for name in ["qrels.dev.documents.jsonl", "qrels.dev.passages.jsonl"] {
        let fixture = make_fixture();
        let path = fixture.qrels.join(name);
        let mut rows = read_rows(&path);
        let mut row = rows[0].clone();
        row["query_id"] = json!("none-1");
        row["grade"] = json!(0);
        if name == "qrels.dev.documents.jsonl" {
            row["evidence_passage_ids"] = json!([]);
        }
        rows.push(row);
        write_jsonl(&path, &rows);
        write_judgment_manifest(&fixture.qrels);
        publish_unanswered(&fixture, &[unanswered("none-1", "dev")], |_| {});
        let error = load_dev(&fixture).unwrap_err();
        assert_eq!(error.code(), "DANGLING_REFERENCE", "{name}: {error}");
        assert!(error.to_string().contains(name), "{error}");
    }
}
