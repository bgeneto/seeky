//! WP-3.9 language routing and the analyzer-only rebuild (SPEC-0008-R15, R16;
//! SPEC-0006-R31).
//!
//! A text generation keeps exactly one analyzer configuration. Changing that
//! configuration — here by routing the corpus language (English) to the English
//! analyzer — creates a new text generation with a different lexical build key
//! while the embedding space, the vector instance, and every cached vector stay
//! the same, so no passage is embedded again.
//!
//! Hardware-free: the corpus is synthetic, vectors are fabricated, and the
//! cache-first embedder counts only the passages it had to embed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{PassageId, UnitRef};
use seeky_store::{
    AnalyzerPolicy, AnalyzerRouting, CacheLookup, EmbedRequest, EmbeddedUnit, GenerationId,
    GenerationRecipe, Store, StoreError, WriteCommand,
};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

const DIMENSION: usize = 4;

/// Three English documents: the language router sees one supported language.
const CORPUS: [(&str, &str, &str); 3] = [
    (
        "renewal.txt",
        "renewal",
        "The contract renewal terms and renewals",
    ),
    (
        "notice.txt",
        "notice",
        "Either party may give written notice of termination",
    ),
    (
        "budget.md",
        "budget",
        "The annual budget covers local search",
    ),
];

/// A cache-first embedder: it counts only the passages it has to embed, exactly
/// as the engine's semantic lane does (SPEC-0007 §4.6).
#[derive(Default)]
struct CacheFirstEmbedder {
    embedded: AtomicUsize,
}

impl CacheFirstEmbedder {
    fn embedded(&self) -> usize {
        self.embedded.load(Ordering::SeqCst)
    }

    fn value(&self, input: &str) -> Vec<f32> {
        let mut values = vec![0.0_f32; DIMENSION];
        for (index, byte) in input.bytes().enumerate() {
            values[index % DIMENSION] += f32::from(byte);
        }
        values
    }

    /// Embed every unit of `generation` through the cache of its space.
    fn embed_all(
        &self,
        store: &Store,
        generation: GenerationId,
        units: &[(PassageId, String)],
    ) -> Result<(), StoreError> {
        if units.is_empty() {
            return Ok(());
        }
        let snapshot = store.read()?;
        let space_key = snapshot
            .generation_space(generation)?
            .and_then(|space| space.space_key)
            .ok_or(StoreError::NotFound(seeky_core::EntityKind::Instance))?;
        let requests: Vec<EmbedRequest> = units
            .iter()
            .map(|(unit, input)| EmbedRequest {
                unit: UnitRef::Passage(*unit),
                input: input.clone(),
            })
            .collect();
        let lookups = snapshot.lookup_embeddings(&space_key, &requests)?;
        drop(snapshot);
        let entries: Vec<EmbeddedUnit> = units
            .iter()
            .zip(lookups)
            .map(|((unit, input), lookup)| {
                let values = match lookup {
                    CacheLookup::Hit(values) => values.to_vec(),
                    CacheLookup::Miss => {
                        self.embedded.fetch_add(1, Ordering::SeqCst);
                        self.value(input)
                    }
                };
                EmbeddedUnit {
                    unit: UnitRef::Passage(*unit),
                    parity_group: "pg-test".to_string(),
                    input: input.clone(),
                    values,
                }
            })
            .collect();
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries,
                jobs_done: Vec::new(),
            })?
            .wait()
            .map(|_| ())
    }
}

/// The passages of one committed file, with the input their vector is keyed by
/// (the text itself in these fixtures).
fn units_of(store: &Store, root: &str, path: &Path) -> Vec<(PassageId, String)> {
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .file_ids_under_path(root, path)
        .expect("file ids")
        .into_iter()
        .next()
        .expect("a file row");
    snapshot
        .passages_for_file(file)
        .expect("passages")
        .into_iter()
        .map(|passage| (PassageId(passage.id), passage.text))
        .collect()
}

/// `(kind, modality, instance id, build key, space key)` of one generation.
fn components(test_dir: &TestDir, generation: GenerationId) -> Vec<(String, i64, String, String)> {
    let connection = common::raw(test_dir);
    let mut statement = connection
        .prepare(
            "SELECT i.kind, i.id, i.build_key, COALESCE(i.space_key, '')
             FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             WHERE gc.generation_id = ?1 ORDER BY i.id",
        )
        .expect("prepare");
    statement
        .query_map([generation.0], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("rows")
}

fn component<'a>(
    components: &'a [(String, i64, String, String)],
    kind: &str,
) -> &'a (String, i64, String, String) {
    components
        .iter()
        .find(|(kind_of, _, _, _)| kind_of == kind)
        .expect("a component of the kind")
}

fn cache_rows(test_dir: &TestDir) -> i64 {
    common::raw(test_dir)
        .query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))
        .expect("cache rows")
}

fn building_of(store: &Store) -> Option<GenerationId> {
    store
        .generation_status()
        .expect("status")
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
}

// SPEC-0008-R16: an analyzer change rebuilds the lexical component only.
#[test]
fn analyzer_change_rebuilds_lexical_only() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    let recipe = common::semantic_recipe(DIMENSION as u32);
    let generation_a = store.ensure_text_generation(recipe.clone())?;
    let root = common::add_root(&store, test_dir.path())?;
    let mut units = Vec::new();
    for (name, title, content) in CORPUS {
        let path = test_dir.join(&format!("corpus/{name}"));
        common::write_file(&store, &root, &path, title, content)?;
        units.extend(units_of(&store, &root, &path));
    }
    assert!(!units.is_empty(), "the corpus has passages");
    let embedder = CacheFirstEmbedder::default();
    embedder.embed_all(&store, generation_a, &units)?;
    assert_eq!(
        embedder.embedded(),
        units.len(),
        "the first build embeds every passage once"
    );
    let cache_after_first = cache_rows(&test_dir);
    assert_eq!(cache_after_first as usize, units.len());
    let before = components(&test_dir, generation_a);
    let vectors_before: i64 = common::raw(&test_dir)
        .query_row(
            "SELECT COUNT(*) FROM vector_entries WHERE instance_id = ?1",
            [component(&before, "vector").1],
            |row| row.get(0),
        )
        .expect("vector entries");

    // Route the English corpus and rebuild with only the analyzer changed.
    let routed = AnalyzerPolicy::ByDocumentLanguage.route(&["en", "en", "en"]);
    assert_eq!(
        routed.language().map(seeky_store::AnalyzerLanguage::as_str),
        Some("en")
    );
    let mut changed = recipe.clone();
    changed.lexical = Some(routed.backend_choice());
    let generation_b = store.ensure_text_generation(changed)?;
    assert_ne!(
        generation_b, generation_a,
        "the analyzer change is a new generation"
    );
    assert!(
        building_of(&store).is_none(),
        "the new lexical table is rebuilt from the passages in one step"
    );
    assert_eq!(
        store
            .generation_status()?
            .into_iter()
            .find(|status| status.channel.0 == "text")
            .and_then(|status| status.active),
        Some(generation_b),
        "the routed generation is active"
    );

    let after = components(&test_dir, generation_b);
    assert_eq!(
        before.len(),
        after.len(),
        "both generations own the same components"
    );
    assert_ne!(
        component(&before, "lexical").1,
        component(&after, "lexical").1,
        "a different analyzer configuration is a different lexical component"
    );
    assert_ne!(
        component(&before, "lexical").2,
        component(&after, "lexical").2,
        "the lexical build key differs, so a new FTS5 table is built"
    );
    assert_eq!(
        component(&before, "vector").1,
        component(&after, "vector").1,
        "the vector instance is shared, so its vectors are reused"
    );
    assert_eq!(
        component(&before, "vector").2,
        component(&after, "vector").2,
        "the vector build key is unchanged"
    );
    assert_eq!(
        component(&before, "vector").3,
        component(&after, "vector").3,
        "the embedding space is unchanged"
    );
    assert_eq!(
        component(&before, "filename").1,
        component(&after, "filename").1,
        "the filename component is shared too"
    );

    // Every passage of the new generation still resolves from the cache: the
    // analyzer change never re-embeds a passage.
    let snapshot = store.read()?;
    let space_key = snapshot
        .generation_space(generation_b)?
        .and_then(|space| space.space_key)
        .expect("a space");
    let requests: Vec<EmbedRequest> = units
        .iter()
        .map(|(unit, input)| EmbedRequest {
            unit: UnitRef::Passage(*unit),
            input: input.clone(),
        })
        .collect();
    let lookups = snapshot.lookup_embeddings(&space_key, &requests)?;
    assert_eq!(lookups.len(), units.len());
    assert!(
        lookups
            .iter()
            .all(|lookup| matches!(lookup, CacheLookup::Hit(_))),
        "the routed generation reuses every cached vector"
    );
    assert_eq!(
        embedder.embedded(),
        units.len(),
        "no passage was embedded again"
    );
    assert_eq!(
        cache_rows(&test_dir),
        cache_after_first,
        "an analyzer change writes no new cache row"
    );
    drop(snapshot);
    let vectors_after: i64 = common::raw(&test_dir)
        .query_row(
            "SELECT COUNT(*) FROM vector_entries WHERE instance_id = ?1",
            [component(&after, "vector").1],
            |row| row.get(0),
        )
        .expect("vector entries");
    assert_eq!(
        vectors_after, vectors_before,
        "the vector instance is untouched"
    );

    // The routed analyzer is the one serving, and English stemming is the
    // observable difference: the uniform analyzer kept renewal/renewing apart.
    let snapshot = store.read()?;
    let index = snapshot.lexical()?.expect("a lexical instance");
    assert_eq!(
        &index.descriptor().build_key,
        &component(&after, "lexical").2,
        "the promoted lexical component is the routed one"
    );
    let stemmed = common::lexical_ids(&snapshot, "\"renewing\"*", 10)?;
    assert_eq!(
        stemmed.len(),
        1,
        "the routed English analyzer stems the passage: {stemmed:?}"
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0008 §5.6: an unknown or unsupported language never blocks indexing and
// never selects a wrong-language analyzer.
#[test]
fn unknown_language_routes_to_the_neutral_analyzer() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    let recipe = common::semantic_recipe(DIMENSION as u32);
    let generation = store.ensure_text_generation(recipe.clone())?;
    let root = common::add_root(&store, test_dir.path())?;
    let path = test_dir.join("corpus/und.txt");
    common::write_file(
        &store,
        &root,
        &path,
        "und",
        "日本語のテキストがここにありますが、これは対応していません。",
    )?;
    let units = units_of(&store, &root, &path);
    CacheFirstEmbedder::default().embed_all(&store, generation, &units)?;

    for languages in [&["und"][..], &["ja", "ja"][..], &[][..], &["pt"][..]] {
        let routing: AnalyzerRouting = AnalyzerPolicy::ByDocumentLanguage.route(languages);
        assert_eq!(routing, AnalyzerRouting::Uniform, "{languages:?}");
        assert_eq!(
            routing.backend_choice().config,
            seeky_store::DEFAULT_ANALYZER_CONFIG,
            "the neutral analyzer is recorded unchanged"
        );
        // Requesting the same recipe again starts no build at all.
        let mut candidate: GenerationRecipe = recipe.clone();
        candidate.lexical = Some(routing.backend_choice());
        assert_eq!(store.ensure_text_generation(candidate)?, generation);
        assert!(building_of(&store).is_none(), "{languages:?}");
    }
    store.shutdown()?;
    Ok(())
}

/// Commit one file with an explicit document language tag.
fn write_language_file(
    store: &Store,
    root: &str,
    path: &Path,
    title: &str,
    content: &str,
    language: Option<&str>,
) -> Result<(), StoreError> {
    let mut file = common::file_record(root, path, title, content);
    file.language = language.map(str::to_string);
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file,
            passages: common::passages(content),
            jobs_done: Vec::new(),
        })?
        .wait()
        .map(|_| ())
}

// SPEC-0008-R16: the store API the engine calls rewrites only the recipe's
// lexical member, so the rebuild stays lexical-only.
#[test]
fn ensure_text_analyzer_rewrites_only_the_lexical_member() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    let recipe = common::semantic_recipe(DIMENSION as u32);
    let generation = store.ensure_text_generation(recipe.clone())?;
    let root = common::add_root(&store, test_dir.path())?;
    common::write_file(
        &store,
        &root,
        &test_dir.join("corpus/renewal.txt"),
        "renewal",
        "The renewal contract was not signed by the company.",
    )?;

    // The as-built neutral route returns the active generation unchanged.
    assert_eq!(
        store.ensure_text_analyzer(AnalyzerRouting::Uniform)?,
        generation
    );
    assert!(building_of(&store).is_none(), "uniform starts no build");

    let before = components(&test_dir, generation);
    let routed =
        store.ensure_text_analyzer(AnalyzerRouting::Language(seeky_store::AnalyzerLanguage::En))?;
    assert_ne!(
        routed, generation,
        "the analyzer change is a new generation"
    );
    let after = components(&test_dir, routed);
    assert_ne!(
        component(&before, "lexical").2,
        component(&after, "lexical").2,
        "only the lexical build key changes"
    );
    for kind in ["vector", "filename"] {
        assert_eq!(
            component(&before, kind).1,
            component(&after, kind).1,
            "the {kind} component is shared"
        );
    }
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R15/R16: the corpus language tags a router consumes come from the
// store, so the engine never queries SQLite itself and never sees a path.
#[test]
fn corpus_language_tags_feed_the_router() -> common::TestResult {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::semantic_recipe(DIMENSION as u32))?;
    let root = common::add_root(&store, test_dir.path())?;
    write_language_file(
        &store,
        &root,
        &test_dir.join("corpus/a.txt"),
        "a",
        "The contract renewal terms are twelve months.",
        Some("en"),
    )?;
    write_language_file(
        &store,
        &root,
        &test_dir.join("corpus/b.txt"),
        "b",
        "Either party may give written notice of termination.",
        Some("en"),
    )?;
    // An unknown tag and an unset language are not evidence, not a blocker.
    write_language_file(
        &store,
        &root,
        &test_dir.join("corpus/c.txt"),
        "c",
        "日本語のテキスト。",
        Some("und"),
    )?;
    write_language_file(
        &store,
        &root,
        &test_dir.join("corpus/d.txt"),
        "d",
        "No language was recorded for this file.",
        None,
    )?;

    let languages = store.read()?.document_languages()?;
    assert_eq!(languages, vec!["en".to_string(), "und".to_string()]);
    let tags: Vec<&str> = languages.iter().map(String::as_str).collect();
    assert_eq!(
        AnalyzerPolicy::ByDocumentLanguage.route(&tags),
        AnalyzerRouting::Language(seeky_store::AnalyzerLanguage::En),
        "unknown tags do not break a unanimous English corpus"
    );

    // One Portuguese document makes it a mixed corpus: one analyzer for every
    // passage means the neutral one (SPEC-0008 §5.6, §7 Q15).
    write_language_file(
        &store,
        &root,
        &test_dir.join("corpus/e.txt"),
        "e",
        "O contrato de renovação não foi assinado pela empresa.",
        Some("pt"),
    )?;
    let languages = store.read()?.document_languages()?;
    let tags: Vec<&str> = languages.iter().map(String::as_str).collect();
    assert_eq!(
        AnalyzerPolicy::ByDocumentLanguage.route(&tags),
        AnalyzerRouting::Uniform
    );
    store.shutdown()?;
    Ok(())
}
