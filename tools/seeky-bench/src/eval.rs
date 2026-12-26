//! `eval` execution (SPEC-0003 R18, R32; SPEC-0004 R32).

use crate::corpus::{self, BenchPaths, Corpus};
use crate::desk_questions::is_function_word;
use crate::engine::{self, EngineAdapter, MeasuredSystem};
use crate::environment::{self, EvaluationSettings};
use crate::{EvalInput, Failure, Result};
use seeky_engine::{
    FilterMode, HitUnit, MetadataFilter, SearchHit, SearchMode, SearchOptions, SearchOutcome,
    SearchRequest, fold,
};
use seeky_eval::{
    Artifacts, ChunkHit, Dataset, Decision, DecisionStatus, Document, EvaluationResult,
    MetricSelection, QualityReport, Query, Report, ReportKind, Run, RunRow, RunTarget,
    SCHEMA_VERSION, Split, ToolInfo, UnansweredList, WithoutAnswer,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn execute(
    paths: &BenchPaths,
    corpus: &Corpus,
    dataset: &Dataset,
    config: &environment::RunConfig,
    input: &EvalInput,
) -> Result<()> {
    let sidecar = engine::sidecar_path(&input.data_dir);
    if !sidecar.is_file() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: no index metadata; run `seeky-bench index` first",
        ));
    }
    let adapter = EngineAdapter::open(&input.data_dir, config)?;
    let index = engine::verify_index(
        adapter.engine(),
        &sidecar,
        corpus,
        &dataset.corpus_hash,
        input.code_enabled,
    )?;

    let settings = EvaluationSettings {
        split: input.split,
        configuration: dataset.configuration,
        limit: input.limit,
        metrics: crate::metric_ids(),
        seed: input.seed.clone(),
    };
    let MeasuredSystem {
        snapshot_json,
        info: mut system,
    } = adapter.measured_system(config, Some(&settings), index.readers)?;
    let dataset_info = seeky_eval::DatasetInfo::of(dataset, &corpus.visibility);
    // A baseline that cannot be compared stops the run before it measures, and
    // before the one exposure of a test split.
    let baseline = input
        .baseline
        .as_deref()
        .map(crate::gate::read_report)
        .transpose()?;
    if let Some(baseline) = &baseline {
        crate::gate::same_questions(&baseline.dataset, &dataset_info)?;
        crate::gate::same_search(&baseline.system, &system, None)?;
    }
    // D-0030 (SPEC-0010-R4): the run record names the executed ranking
    // configuration as its own fields too, read from the schema-2 snapshot.
    let ranking = environment::snapshot_ranking(&snapshot_json).ok_or_else(|| {
        Failure::report("REPORT_INVALID: the engine config snapshot has no ranking identity")
    })?;
    if !input.system_id.trim().is_empty() {
        system.system_id.clone_from(&input.system_id);
    }

    let mut exposure_started = None;
    if input.split == Split::Test {
        let started = crate::gate::begin_test_run(
            paths,
            corpus,
            dataset,
            input
                .confirmation
                .as_deref()
                .ok_or_else(|| Failure::usage("test split requires --confirmation"))?,
            &input.config_path,
            &system.config_hash,
            &settings,
            &input.output,
        )?;
        system.system_id = started.system_id().to_string();
        exposure_started = Some(started);
    }

    let roots = adapter.corpus_roots(corpus)?;

    let selection = crate::selection()?;
    let max_cutoff = selection.max_cutoff() as usize;
    let query_filters = corpus::query_filters(corpus, input.split)?;

    let mut document_rows: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    let mut chunk_hits: Vec<ChunkHit> = Vec::new();
    let mut mapped_documents: BTreeSet<String> = BTreeSet::new();
    let mut saw_filter = false;
    let mut saw_post = false;
    let mut cut_before_filter = 0_u64;

    // Every question of a run is searched in this one way.
    let search = |query: &str, filters: Option<MetadataFilter>| {
        adapter.final_list(
            &SearchRequest {
                query: query.to_owned(),
                limit: Some(input.limit),
                utc_offset_minutes: None,
                typing: false,
            },
            SearchOptions {
                mode: SearchMode::Evaluation,
                filters,
                telemetry: false,
            },
        )
    };

    // The evaluator averages over every question of the data set, so the run
    // asks them all, in the order of their IDs.
    for query in dataset.queries() {
        let filter = filter_of(query, &query_filters, &roots.ids)?;
        let declared_filter = filter.is_some();
        let outcome = search(&query.text, filter)?;
        if let Some(report) = &outcome.filter {
            saw_filter = true;
            saw_post |= report.mode == FilterMode::Post;
        }
        cut_before_filter += u64::from(was_cut_before_filter(&outcome, max_cutoff));
        if engine::depth_is_insufficient(
            &outcome.depth,
            outcome.filter.as_ref(),
            max_cutoff,
            declared_filter,
        ) {
            return Err(Failure::report(format!(
                "INSUFFICIENT_DEPTH: query {} returned {} hits below the {max_cutoff} cutoff",
                query.id, outcome.depth.returned_hits
            )));
        }

        let mut seen = BTreeSet::new();
        for (index, hit) in outcome.response.hits.iter().enumerate() {
            let document_id = engine::hit_document(dataset, hit, &roots.prefixes)
                .map_err(|error| Failure::dataset(error.to_string()))?;
            let rank = u32::try_from(index + 1).unwrap_or(u32::MAX);
            let place = place_of(hit)?;
            if seen.insert(document_id.clone()) {
                document_rows
                    .entry(query.id.clone())
                    .or_default()
                    .push((document_id.clone(), hit.score));
            }
            mapped_documents.insert(document_id.clone());
            let Some((start, end, page)) = place else {
                continue;
            };
            chunk_hits.push(ChunkHit {
                query_id: query.id.clone(),
                document_id,
                start_char: start,
                end_char: end,
                page,
                rank,
                score: hit.score,
            });
        }
    }

    // The questions that no file answers come last. Only the count of what is
    // shown for them reaches the record: no row, no run, and no mean has them.
    let mut unanswered = Vec::new();
    for question in dataset.questions_without_answer() {
        let mut files = BTreeSet::new();
        for hit in &search(&question.text, None)?.response.hits {
            let id = engine::hit_document(dataset, hit, &roots.prefixes)
                .map_err(|error| Failure::dataset(error.to_string()))?;
            files.insert(id);
        }
        let files = files.iter().filter_map(|id| dataset.document(id));
        unanswered.push(unanswered_list(&question.text, files));
    }

    // Deterministic so a repeated eval produces a byte-identical TREC run.
    let run_id = format!("seekybench{}", &system.config_hash[..12]);
    let mut rows = Vec::new();
    for (query_id, documents) in &document_rows {
        for (index, (document_id, score)) in documents.iter().enumerate() {
            rows.push(RunRow {
                query_id: query_id.clone(),
                target: RunTarget::Document(document_id.clone()),
                rank: u32::try_from(index + 1).unwrap_or(u32::MAX),
                score: *score,
            });
        }
    }
    let document_run = Run {
        run_id: run_id.clone(),
        system_id: system.system_id.clone(),
        rows,
    };

    let mut result = seeky_eval::evaluate(dataset, &document_run, &selection)
        .map_err(|error| Failure::report(error.to_string()))?;

    let passage_supported = mapped_documents
        .iter()
        .any(|document| !dataset.passages_for_document(document).is_empty())
        && chunk_offsets_address_canonical_text(&corpus.root, dataset, &mapped_documents);
    let mut passage_run = None;
    let mut unmapped_chunks = 0_usize;
    if passage_supported {
        let mapped = seeky_eval::map_chunk_run(
            dataset,
            &run_id,
            &system.system_id,
            &chunk_hits,
            input.limit as u32,
        )
        .map_err(|error| Failure::report(error.to_string()))?;
        unmapped_chunks = mapped.unmapped_chunks;
        let passage_metrics = MetricSelection::from_ids(&[
            "passage_ndcg_10",
            "passage_mrr_10",
            "passage_recall_100",
            "passage_success_1",
        ])
        .map_err(|error| Failure::report(error.to_string()))?;
        let passage_result = seeky_eval::evaluate(dataset, &mapped.run, &passage_metrics)
            .map_err(|error| Failure::report(error.to_string()))?;
        merge_results(&mut result, passage_result);
        passage_run = Some(mapped.run);
    }

    let filter_mode = engine::aggregate_filter_mode(saw_filter, saw_post);
    let mut quality =
        QualityReport::from_evaluation(dataset, &result, filter_mode, unmapped_chunks as u64);
    quality.cut_before_filter = cut_before_filter;
    quality.without_answer = WithoutAnswer::of(&unanswered);

    let commit = crate::commit_info(&paths.root)?;
    let environment = environment::capture("T2", None, None);
    let mut comparisons = Vec::new();
    if let Some(baseline) = &baseline {
        let baseline_result = crate::gate::result_from_report(baseline)?;
        let comparison = seeky_eval::compare(
            &baseline_result,
            &result,
            &crate::stats_options(&input.seed),
        )
        .map_err(|error| Failure::report(error.to_string()))?;
        let mut comparison = seeky_eval::ComparisonReport::from_comparison(&comparison);
        comparison.show_without_answer(
            &dataset_info.judgment_set_id,
            baseline.quality.as_ref(),
            Some(&quality),
        );
        crate::gate::name_the_change(
            &mut comparison,
            (&baseline.commit, &baseline.system),
            (&commit, &system),
        );
        comparisons.push(comparison);
    }

    let exposure_completed = match exposure_started.as_ref() {
        Some(started) => Some(crate::gate::complete_test_run(
            paths,
            started,
            &system.config_hash,
        )?),
        None => None,
    };

    let artifacts = Artifacts {
        run: Some("run.trec".to_string()),
        passage_run: passage_run
            .as_ref()
            .map(|_| "run.passages.trec".to_string()),
        config_snapshot: Some("config.snapshot.json".to_string()),
        environment: Some("environment.json".to_string()),
        checksums: Some("checksums.sha256".to_string()),
        index: None,
        exposure: exposure_completed
            .as_ref()
            .map(|_| "exposure.json".to_string()),
        pareto: None,
    };
    let report = Report {
        schema_version: SCHEMA_VERSION,
        run_id: run_id.clone(),
        kind: ReportKind::Quality,
        generated_at: environment::rfc3339_now(),
        report: input.metadata.clone(),
        tool: ToolInfo {
            name: "seeky-bench".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            eval_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        commit,
        environment,
        dataset: dataset_info,
        system,
        command: crate::command_display(
            paths,
            &[(&input.data_dir, "<data-dir>"), (&input.output, "<output>")],
            &input.command,
        ),
        quality: Some(quality),
        performance: None,
        comparisons,
        gates: Vec::new(),
        decision: Decision {
            status: DecisionStatus::NotApplicable,
            text: "Benchmark evidence only".to_string(),
        },
        artifacts,
    };
    report
        .validate()
        .map_err(|error| Failure::report(error.to_string()))?;

    let artifact_dir = crate::artifact::ArtifactDir::new(&input.output)?;
    artifact_dir.write_run("run.trec", &document_run)?;
    if let Some(run) = &passage_run {
        artifact_dir.write_run("run.passages.trec", run)?;
    }
    artifact_dir.write_run_record("results.json", &report, ranking.version, &ranking.sha256)?;
    artifact_dir.write_text("summary.md", &seeky_eval::render_markdown(&report))?;
    artifact_dir.write_text("config.snapshot.json", &snapshot_json)?;
    artifact_dir.write_json("environment.json", &report.environment)?;
    if let Some(exposure) = &exposure_completed {
        artifact_dir.write_json("exposure.json", exposure)?;
    }
    artifact_dir.commit()?;

    adapter.shutdown()?;
    println!(
        "eval {} {:?}: {} queries, {} hits (filter mode {})",
        corpus.id,
        input.split,
        dataset.queries().len(),
        document_run.rows.len(),
        filter_mode
    );
    Ok(())
}

/// The structured filter that a question declares (SPEC-0003-R32).
pub(crate) fn filter_of(
    query: &Query,
    declared: &BTreeMap<String, serde_json::Value>,
    roots: &[(String, String)],
) -> Result<Option<MetadataFilter>> {
    query
        .filters
        .as_ref()
        .or_else(|| declared.get(&query.id))
        .map(|value| {
            engine::parse_query_filter(value, roots)
                .map_err(|error| Failure::dataset(error.to_string()))
        })
        .transpose()
}

/// Whether a filter acted on the hits of a list after its candidates had been
/// cut, and the list is shorter than the largest cutoff (SPEC-0003-R32). Each
/// run that searches counts these lists with this.
pub(crate) fn was_cut_before_filter(outcome: &SearchOutcome, max_cutoff: usize) -> bool {
    outcome.filter.as_ref().is_some_and(|report| {
        report.mode == FilterMode::Post
            && report.possibly_incomplete
            && outcome.depth.returned_hits < max_cutoff
    })
}

/// What the list of a question without an answer shows (SPEC-0004-R32): its
/// files, and those of them that have none of its words.
fn unanswered_list<'a>(
    question: &str,
    files: impl Iterator<Item = &'a Document>,
) -> UnansweredList {
    let asked = question_words(question);
    let mut list = UnansweredList::default();
    for file in files {
        let name = file.relative_path.rsplit('/').next().unwrap_or_default();
        let has_one = [name, &file.title, &file.text]
            .into_iter()
            .any(|text| words(&fold(text)).any(|word| asked.contains(word)));
        list.files += 1;
        list.files_without_a_word += u64::from(!has_one);
    }
    list
}

/// The words of a folded text: runs of letters and digits of three characters
/// or more.
fn words(folded: &str) -> impl Iterator<Item = &str> {
    folded
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
}

/// The words that a question asks a file for. A typed filter (`ext:`, `in:`)
/// and a word or phrase with a minus are not among them. A function word is in
/// most files, so it is not among them either, unless the question has no other
/// word.
fn question_words(question: &str) -> BTreeSet<String> {
    let opens_or_closes = |character| matches!(character, '"' | '\u{201c}' | '\u{201d}');
    let mut quoted = false;
    // A space inside quotes does not part a filter or a minus from its value.
    let tokens = question.split(|character: char| {
        quoted ^= opens_or_closes(character);
        character.is_whitespace() && !quoted
    });
    let mut asked = BTreeSet::new();
    let mut is_folder = false;
    for token in tokens.filter(|token| !token.is_empty()) {
        let token = fold(token);
        // `in: notes` is one filter in two tokens.
        if std::mem::replace(&mut is_folder, token == "in:") {
            continue;
        }
        let excluded = token.strip_prefix('-').is_some_and(|rest| {
            rest.starts_with(|first: char| first.is_alphanumeric() || opens_or_closes(first))
        });
        if excluded || token.starts_with("ext:") || token.starts_with("in:") {
            continue;
        }
        asked.extend(words(&token).map(str::to_owned));
    }
    let content: BTreeSet<String> = asked
        .iter()
        .filter(|word| !is_function_word(word))
        .cloned()
        .collect();
    if content.is_empty() { asked } else { content }
}

fn merge_results(base: &mut EvaluationResult, extra: EvaluationResult) {
    for (metric, value) in extra.macro_metrics {
        base.macro_metrics.insert(metric.clone(), value);
        base.unavailable_metrics.remove(&metric);
    }
    for metric in extra.unavailable_metrics {
        if !base.macro_metrics.contains_key(&metric) {
            base.unavailable_metrics.insert(metric);
        }
    }
    for (query_id, metrics) in extra.per_query {
        base.per_query.entry(query_id).or_default().extend(metrics);
    }
    if base.weighted_primary.is_none() {
        base.weighted_primary = extra.weighted_primary;
    }
}

/// SPEC-0003 §5.1: engine chunk offsets map exactly onto canonical passages
/// only when every retrieved file holds exactly the canonical text (after
/// CRLF -> LF). Rendered files (HTML, DOCX, PDF, ...) add titles, markup, or
/// layout, so their offsets address the engine's extracted text instead; the
/// passage run is then unsupported and only document metrics are reported,
/// rather than failing on an out-of-bounds offset or mapping a shifted chunk
/// to the wrong passage.
fn chunk_offsets_address_canonical_text(
    corpus_root: &std::path::Path,
    dataset: &seeky_eval::Dataset,
    documents: &BTreeSet<String>,
) -> bool {
    documents.iter().all(|id| {
        let Some(document) = dataset.document(id) else {
            return false;
        };
        let Ok(bytes) = std::fs::read(corpus_root.join(&document.relative_path)) else {
            return false;
        };
        match std::str::from_utf8(&bytes) {
            Ok(text) if text.contains('\r') => text.replace("\r\n", "\n") == document.text,
            Ok(text) => text == document.text,
            Err(_) => false,
        }
    })
}

/// Where a hit stands in the text of its document: start, end, and page. A
/// file without text has no place, and counts as a found document only.
fn place_of(hit: &SearchHit) -> Result<Option<(u64, u64, Option<u32>)>> {
    if hit.unit == Some(HitUnit::File) {
        return Ok(None);
    }
    let offset = |value| {
        u64::try_from(value).map_err(|_| Failure::dataset("engine contract: negative chunk offset"))
    };
    let (start, end) = (offset(hit.start)?, offset(hit.end)?);
    if start >= end {
        return Err(Failure::dataset(
            "engine contract: chunk start must precede end",
        ));
    }
    let page = hit
        .page
        .map(u32::try_from)
        .transpose()
        .map_err(|_| Failure::dataset("engine contract: chunk page is out of range"))?;
    Ok(Some((start, end, page)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0002-R71: a file without text is a hit without a place in a text.
    // A passage without one is still a broken contract.
    #[test]
    fn a_file_without_text_counts_as_a_document_and_not_as_a_passage() {
        let mut hit = SearchHit {
            chunk_id: 7,
            doc_id: "doc-7".into(),
            title: "scan".into(),
            path: "scan.pdf".into(),
            ext: "pdf".into(),
            snippet: String::new(),
            score: 0.5,
            page: Some(2),
            start: 10,
            end: 20,
            partial: false,
            partial_reason: None,
            matched: Vec::new(),
            unit: None,
            no_text: None,
            copies: None,
        };
        assert_eq!(place_of(&hit).ok(), Some(Some((10, 20, Some(2)))));
        (hit.page, hit.start, hit.end) = (None, 0, 0);
        assert!(place_of(&hit).is_err());
        hit.unit = Some(HitUnit::File);
        assert_eq!(place_of(&hit).ok(), Some(None));
    }

    // SPEC-0003-R32: the application never filters after the cut. A backend
    // that cannot take a set of files does, and its cut lists are counted.
    #[test]
    fn a_short_list_that_was_filtered_after_the_cut_is_counted() {
        let outcome = |mode, possibly_incomplete, returned_hits| SearchOutcome {
            response: seeky_engine::SearchResponse {
                hits: Vec::new(),
                backend: String::new(),
                semantic_used: false,
                took_ms: 0,
            },
            depth: seeky_engine::DepthReport {
                requested_hits: 100,
                returned_hits,
                distinct_documents: returned_hits,
                candidate_depths: seeky_engine::CandidateDepths::default(),
                candidate_cap_reached: true,
            },
            filter: Some(seeky_engine::FilterReport {
                mode,
                applications: Vec::new(),
                examined: 100,
                matched: returned_hits,
                returned: returned_hits,
                possibly_incomplete,
            }),
            telemetry: None,
        };
        assert!(was_cut_before_filter(
            &outcome(FilterMode::Post, true, 5),
            10
        ));
        for complete in [
            outcome(FilterMode::Pushdown, true, 5),
            outcome(FilterMode::Post, false, 5),
            outcome(FilterMode::Post, true, 10),
        ] {
            assert!(!was_cut_before_filter(&complete, 10));
        }
    }

    fn file(relative_path: &str, title: &str, text: &str) -> Document {
        Document {
            id: relative_path.to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            relative_path: relative_path.to_owned(),
            source_code: false,
            metadata: serde_json::Value::Null,
        }
    }

    /// SPEC-0004-R32
    #[test]
    fn a_shown_file_has_a_word_of_the_question_in_its_name_title_or_text() {
        let files = [
            file("files/documents/Relat\u{f3}rio_final.pdf", "Notes", ""),
            file("files/documents/a.txt", "Relatorio anual", ""),
            file(
                "files/documents/b.txt",
                "Notes",
                "O RELATO\u{301}RIO de maio.",
            ),
            file("files/documents/relatorio/c.txt", "Notes", "Nothing here."),
        ];
        for (question, without) in [
            // Without case and accents. A folder is not the name.
            ("relat\u{f3}rio", 1),
            // Whole words only.
            ("relatorios", 4),
            // A word has three characters or more.
            ("de o maio", 3),
            ("de o", 4),
            // Letters and digits run together; everything else parts words.
            ("zebra,pdf?", 3),
            // A typed filter is not a word to look for.
            ("zebra ext:pdf", 4),
            ("zebra EXT:pdf", 4),
            ("zebra in:notes", 4),
            ("zebra in: notes", 4),
            ("zebra in:\"relatorio anual\"", 4),
            // Nor is a word or a phrase with a minus.
            ("zebra -relatorio", 4),
            ("zebra -\"relatorio anual\"", 4),
            ("zebra -\u{201c}relatorio anual\u{201d}", 4),
            // A hyphen inside a word is not a minus.
            ("zebra e-relatorio", 1),
        ] {
            assert_eq!(
                unanswered_list(question, files.iter()),
                UnansweredList {
                    files: 4,
                    files_without_a_word: without,
                },
                "{question}"
            );
        }
        assert_eq!(
            unanswered_list("relatorio", [].into_iter()),
            UnansweredList::default()
        );
    }

    /// SPEC-0004-R32: a file that shares only a word such as `para` with the
    /// question has no word of it.
    #[test]
    fn a_function_word_of_a_question_is_no_word_of_a_file() {
        let files = [file(
            "files/documents/a.txt",
            "Notes",
            "Para que com the and.",
        )];
        for (question, without) in [
            ("zebra para", 1),
            ("zebra com the and", 1),
            // A question that has only function words keeps them.
            ("para com", 0),
        ] {
            assert_eq!(
                unanswered_list(question, files.iter()).files_without_a_word,
                without,
                "{question}"
            );
        }
    }
}
