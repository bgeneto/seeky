//! Snippet engine tests (SPEC-0011 §6.1).
//!
//! Every test names the requirement it proves. Fixtures are synthetic and
//! committed under `crates/seeky-search/tests/fixtures/snippet/`; model scorers
//! are recording fakes, so nothing here needs a model, a real clock, or a
//! network.

use super::*;
use crate::query::normalize::fold;
use seeky_core::{
    ActiveModelDescriptor, Concept, ConceptKind, HighlightKind, Locator, Modality, ModelRole,
    Precision, ProviderKind, QueryWords, SnippetEngineKind, SnippetScorerId, WordStart,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

// ---------------------------------------------------------------------------
// Fixtures and helpers
// ---------------------------------------------------------------------------

/// One concept with one form for each key: the words of a query as the matcher
/// gets them.
fn words_of(keys: &[String]) -> QueryWords {
    let concepts: Vec<Concept> = keys
        .iter()
        .map(|key| Concept {
            word: key.clone(),
            forms: vec![key.clone()],
            kind: ConceptKind::Word,
            start: WordStart::Never,
        })
        .collect();
    QueryWords::new(&concepts, &[])
}

/// The query as the analyzer reads it, without an index that was asked.
fn analyzed(query: &str) -> (QueryWords, Vec<String>) {
    let analysis = crate::query::analyze(
        query,
        &seeky_core::QueryConfig::default(),
        &crate::query::QueryEnvironment::default(),
    );
    (QueryWords::new(&analysis.concepts, &[]), analysis.phrases)
}

/// One extraction case: a document text, a character span, and folded keys.
struct Case {
    text: String,
    start: u32,
    end: u32,
    keys: Vec<String>,
}

impl Case {
    fn new(text: &str, start: u32, end: u32, keys: &[&str]) -> Self {
        Self {
            text: text.to_string(),
            start,
            end,
            keys: keys.iter().map(|key| (*key).to_string()).collect(),
        }
    }

    fn whole(text: &str, keys: &[&str]) -> Self {
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        Self::new(text, 0, chars, keys)
    }

    fn span(&self) -> PassageSpan {
        PassageSpan {
            start_char: self.start,
            end_char: self.end,
            locator: Locator::Page { page: 1 },
        }
    }

    fn run(&self, query: &str) -> Result<ExtractOutcome, SnippetError> {
        let config = SnippetConfig::default();
        self.run_with(query, &config)
    }

    fn run_with(
        &self,
        query: &str,
        config: &SnippetConfig,
    ) -> Result<ExtractOutcome, SnippetError> {
        let clock = SnippetPassClock::default();
        let passage = self.span();
        let words = words_of(&self.keys);
        extract(
            &SnippetRequest {
                query: SnippetQuery {
                    text: query,
                    words: &words,
                    phrases: &[],
                },
                document_text: &self.text,
                passage: &passage,
                passage_rank: 0,
            },
            &ExtractOptions {
                config,
                scorer: None,
                clock: &clock,
                headroom_ms: None,
                cancel: None,
            },
        )
    }

    /// Byte range of the passage's character span, computed from scratch.
    fn passage_bytes(&self) -> (usize, usize) {
        let start = self
            .text
            .char_indices()
            .nth(self.start as usize)
            .map_or(self.text.len(), |(byte, _)| byte);
        let end = self
            .text
            .char_indices()
            .nth(self.end as usize)
            .map_or(self.text.len(), |(byte, _)| byte);
        (start, end)
    }

    fn passage(&self) -> &str {
        let (start, end) = self.passage_bytes();
        &self.text[start..end]
    }
}

/// A model-backed scorer double: fixed scores, a call counter, and optional
/// failure, cancellation, or slowness.
struct FakeScorer {
    id: SnippetScorerId,
    scores: Vec<f32>,
    calls: AtomicUsize,
    seen: Mutex<Vec<usize>>,
    failure: Failure,
    cancel: Option<CancelToken>,
}

enum Failure {
    None,
    Cancel,
    Runtime,
    WrongLength,
}

impl FakeScorer {
    fn new(scores: Vec<f32>) -> Self {
        Self {
            id: SnippetScorerId::Model(Box::new(descriptor())),
            scores,
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            failure: Failure::None,
            cancel: None,
        }
    }

    fn failing(failure: Failure) -> Self {
        let mut scorer = Self::new(Vec::new());
        scorer.failure = failure;
        scorer
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn examined(&self) -> Vec<usize> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl SnippetScorer for FakeScorer {
    fn id(&self) -> &SnippetScorerId {
        &self.id
    }

    fn score_sentences(
        &self,
        _query: &SnippetQuery<'_>,
        sentences: &[&str],
        options: SnippetOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(sentences.len());
        assert!(sentences.len() <= options.max_sentences);
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        match self.failure {
            Failure::Cancel => {
                if let Some(token) = &self.cancel {
                    token.cancel();
                }
                Ok(vec![0.5; sentences.len()])
            }
            Failure::Runtime => Err(InferError::NonFiniteOutput),
            Failure::WrongLength => Ok(vec![0.5; sentences.len() + 1]),
            Failure::None => {
                // Fixed scores for the first entries; the rest keep a flat 0.5,
                // so the outcome is still a fixed vector for a given input.
                let mut out = vec![0.5_f32; sentences.len()];
                for (slot, score) in out.iter_mut().zip(&self.scores) {
                    *slot = *score;
                }
                Ok(out)
            }
        }
    }
}

fn descriptor() -> ActiveModelDescriptor {
    ActiveModelDescriptor {
        role: ModelRole::Snippet,
        id: "snippet-fake".to_string(),
        revision: "r1".to_string(),
        component: "snippet".to_string(),
        modality: Modality::Text,
        variant_id: "fp32".to_string(),
        precision: Precision::Fp32,
        provider: ProviderKind::Cpu,
        dimension: None,
        space_id: None,
        parity_group: None,
        tokenizer_revision: Some("t1".to_string()),
        preprocessing: "plain".to_string(),
        sha256: "0".repeat(64),
    }
}

/// A clock that advances a fixed step on every reading.
struct StepClock {
    now: Mutex<u64>,
    step: u64,
}

impl StepClock {
    fn new(step: u64) -> Self {
        Self {
            now: Mutex::new(0),
            step,
        }
    }
}

impl SnippetClock for StepClock {
    fn now_ms(&self) -> u64 {
        let mut now = self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let value = *now;
        *now = now.saturating_add(self.step);
        value
    }
}

fn model_config(engine: SnippetEngineKind) -> SnippetConfig {
    SnippetConfig {
        engine,
        ..SnippetConfig::default()
    }
}

/// Extraction with a model engine and an explicit scorer/clock.
fn run_model(
    case: &Case,
    query: &str,
    config: &SnippetConfig,
    scorer: &dyn SnippetScorer,
    clock: &dyn SnippetClock,
    headroom_ms: Option<u64>,
    cancel: Option<&CancelToken>,
) -> Result<ExtractOutcome, SnippetError> {
    let passage = case.span();
    let words = words_of(&case.keys);
    extract(
        &SnippetRequest {
            query: SnippetQuery {
                text: query,
                words: &words,
                phrases: &[],
            },
            document_text: &case.text,
            passage: &passage,
            passage_rank: 0,
        },
        &ExtractOptions {
            config,
            scorer: Some(scorer),
            clock,
            headroom_ms,
            cancel,
        },
    )
}

/// A three-paragraph Portuguese document used by several tests.
const REPORT: &str = "Introdução ao relatório anual. O orçamento cresceu 12 % no ano. \
A renovação do contrato foi aprovada pelo conselho.\n\
A equipa de engenharia entregou três módulos. O prazo foi cumprido sem incidentes.\n\
Conclusão: a renovação do orçamento segue o plano. Fim.";

// ---------------------------------------------------------------------------
// Extraction contract (R1-R5, R33)
// ---------------------------------------------------------------------------

#[test]
fn snippet_extraction_is_pure_over_its_inputs() {
    // SPEC-0011-R1: the engine reads no file, store, or index; the signature
    // takes only the request, the config, a scorer, and a clock.
    let source = include_str!("mod.rs");
    for forbidden in [
        "std::fs",
        "File::open",
        "seeky_store",
        "seeky_infer",
        "TcpStream",
        "SystemTime",
    ] {
        assert!(
            !source.contains(forbidden),
            "snippet engine uses {forbidden}"
        );
    }
    let case = Case::whole(REPORT, &["orcamento"]);
    let first = case.run("orçamento").expect("snippet");
    let second = case.run("orçamento").expect("snippet");
    assert_eq!(first, second);
}

#[test]
fn snippet_text_is_the_exact_document_slice() {
    // SPEC-0011-R2: `text == document_text[start_utf8..end_utf8]`, byte for
    // byte, for ASCII, accents, CJK, Thai, and combining marks.
    let fixtures = [
        ("plain ascii passage about a renewal", &["renewal"][..]),
        ("A renovação do orçamento anual", &["renovacao"][..]),
        ("索引を作成します。検索は高速です。", &["索引"][..]),
        ("การค้นหาข้อความ ทำงานได้เร็ว", &["ค้นหา"][..]),
        (
            "cafe\u{301} com leite e ac\u{327}u\u{301}car",
            &["cafe"][..],
        ),
        ("emoji 👍🏽 family 👨‍👩‍👧 here", &["family"][..]),
    ];
    for (text, keys) in fixtures {
        let case = Case::whole(text, keys);
        let outcome = case.run(keys[0]).expect("snippet");
        let snippet = outcome.snippet;
        let (start, end) = (snippet.start_utf8 as usize, snippet.end_utf8 as usize);
        assert_eq!(snippet.text, text[start..end], "text {text:?}");
        assert!(snippet.start_utf8 < snippet.end_utf8);
    }
}

#[test]
fn slice_offsets_round_trip() {
    // SPEC-0011-R2, R33: the reported offsets index the same document text.
    let text = "Renovação do orçamento: café, chá e pão.";
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    for start in 0..chars {
        for end in [start + 1, chars] {
            if end <= start || end > chars {
                continue;
            }
            let case = Case::new(text, start, end, &["cafe", "pao"]);
            let Ok(outcome) = case.run("café") else {
                continue;
            };
            let snippet = outcome.snippet;
            let (passage_start, _) = case.passage_bytes();
            assert!(snippet.start_utf8 as usize >= passage_start);
            assert!(text.is_char_boundary(snippet.start_utf8 as usize));
            assert!(text.is_char_boundary(snippet.end_utf8 as usize));
            assert_eq!(
                &text[snippet.start_utf8 as usize..snippet.end_utf8 as usize],
                snippet.text
            );
        }
    }
}

#[test]
fn boundaries_never_split_a_code_point_or_grapheme() {
    // SPEC-0011-R3: every window edge is a grapheme boundary.
    use unicode_segmentation::UnicodeSegmentation;
    let text = "cafe\u{301} 👨‍👩‍👧 한글 jamo \u{1100}\u{1161}\u{11A8} fim";
    let graphemes: Vec<u32> = {
        let mut boundaries = vec![0_u32];
        let mut count = 0_u32;
        for grapheme in text.graphemes(true) {
            count += u32::try_from(grapheme.chars().count()).unwrap_or(1);
            boundaries.push(count);
        }
        boundaries
    };
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    // The passage bounds are the index's, so they are taken as given; the
    // engine must never split a grapheme *inside* the passage (R3, R6).
    assert!(graphemes.contains(&chars));
    for end in 1..=chars {
        let config = SnippetConfig {
            window_max_chars: end.max(1) as usize,
            window_min_chars: 1,
            ..SnippetConfig::default()
        };
        let case = Case::new(text, 0, end, &["cafe"]);
        let Ok(outcome) = case.run_with("cafe", &config) else {
            continue;
        };
        let snippet = outcome.snippet;
        let passage = case.passage();
        let mut passage_graphemes = vec![0_u32];
        let mut count = 0_u32;
        for grapheme in passage.graphemes(true) {
            count += u32::try_from(grapheme.chars().count()).unwrap_or(1);
            passage_graphemes.push(count);
        }
        let chars_before = text[..snippet.start_utf8 as usize].chars().count() as u32;
        let chars_after = text[..snippet.end_utf8 as usize].chars().count() as u32;
        assert!(
            passage_graphemes.binary_search(&chars_before).is_ok(),
            "start {} splits a grapheme of {passage:?}",
            snippet.start_utf8
        );
        assert!(
            passage_graphemes.binary_search(&chars_after).is_ok(),
            "end {} splits a grapheme of {passage:?}",
            snippet.end_utf8
        );
        if graphemes.binary_search(&end).is_ok() {
            assert!(graphemes.binary_search(&chars_after).is_ok());
        }
    }
}

#[test]
fn combining_marks_stay_with_their_base() {
    // SPEC-0011-R3: an acute accent is never left behind.
    let text = "cafe\u{301} com leite e bolachas crocantes à mesa.";
    let case = Case::whole(text, &[]);
    let config = SnippetConfig {
        window_max_chars: 10,
        window_min_chars: 1,
        ..SnippetConfig::default()
    };
    let snippet = case.run_with("", &config).expect("snippet").snippet;
    assert!(!snippet.text.ends_with('e') || snippet.text.contains('\u{301}'));
    let last = snippet.text.chars().last().expect("non-empty");
    assert_ne!(last, '\u{301}', "the mark was split from its base");
}

#[test]
fn snippet_preserves_whitespace_and_diacritics() {
    // SPEC-0011-R4: newlines, tabs, double spaces, case, and diacritics stay.
    let text = "Primeira   linha\tcom\ttabs\r\nSegunda linha com acentuação ÇÃO.";
    let case = Case::whole(text, &["linha"]);
    let snippet = case.run("linha").expect("snippet").snippet;
    assert!(text.contains(snippet.text.as_str()));
    assert!(snippet.text.contains("   "));
    assert!(snippet.text.contains('\t') || snippet.text.contains("Segunda"));
    assert!(!snippet.text.contains("…"));
}

#[test]
fn legacy_whitespace_collapse_is_not_applied() {
    // SPEC-0011-R4: the as-built `split_whitespace().join(" ")` is gone.
    let text = "  a\tb   c  ";
    let case = Case::whole(text, &["a"]);
    let snippet = case.run("a").expect("snippet").snippet;
    assert_eq!(snippet.text, "a\tb   c");
    assert!(snippet.text.contains('\t'));
    assert!(snippet.text.contains("   "));
    assert!(text.contains(snippet.text.as_str()));
}

#[test]
fn snippet_text_never_contains_an_injected_ellipsis() {
    // SPEC-0011-R5: truncation is a flag, never a marker in the text.
    let text = format!("{} fim.", "palavra ".repeat(100));
    let case = Case::whole(&text, &["palavra"]);
    let snippet = case.run("palavra").expect("snippet").snippet;
    assert!(snippet.trailing_truncated);
    assert!(!snippet.text.contains('…'));
    assert!(!snippet.text.contains("..."));
}

#[test]
fn truncation_flags_match_the_offsets() {
    // SPEC-0011-R5: the flags describe exactly the cut sides.
    let mut texts = vec![
        "Uma frase curta.".to_string(),
        format!("{} fim.", "palavra ".repeat(200)),
        REPORT.to_string(),
    ];
    texts.push(include_str!("../../tests/fixtures/snippet/segmentation.txt").to_string());
    for text in texts {
        let case = Case::whole(&text, &["renovacao", "palavra"]);
        let snippet = case.run("renovação palavra").expect("snippet").snippet;
        let chars = text.chars().count();
        let (start, _) = case.passage_bytes();
        assert_eq!(
            snippet.leading_truncated,
            snippet.start_utf8 as usize > start,
            "leading flag for {text:?}"
        );
        let consumed = text[..snippet.end_utf8 as usize].chars().count();
        assert_eq!(
            snippet.trailing_truncated,
            consumed < chars,
            "trailing flag for {text:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Passages and windows (R6-R8)
// ---------------------------------------------------------------------------

#[test]
fn snippet_comes_from_one_passage_only() {
    // SPEC-0011-R8: the snippet lies inside the requested passage.
    let text = "Primeiro parágrafo sobre contratos. Segundo parágrafo sobre orçamentos.";
    let first = Case::new(text, 0, 35, &["contratos"]);
    let second = Case::new(text, 36, 71, &["orcamentos"]);
    let a = first.run("contratos").expect("snippet").snippet;
    let b = second.run("orçamentos").expect("snippet").snippet;
    assert_eq!(a.text, "Primeiro parágrafo sobre contratos.");
    assert_eq!(b.text, "Segundo parágrafo sobre orçamentos.");
    assert!(a.end_utf8 <= second.start + 1);
}

#[test]
fn snippets_never_concatenate_gaps() {
    // SPEC-0011-R8: the text is one contiguous slice of one passage.
    let text = REPORT;
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    for start in [0, 5, 20, 60, 100] {
        for end in [start + 1, start + 40, chars] {
            if end > chars {
                continue;
            }
            let case = Case::new(text, start, end, &["orcamento"]);
            let Ok(outcome) = case.run("orçamento") else {
                continue;
            };
            let snippet = outcome.snippet;
            assert!(case.passage().contains(snippet.text.as_str()));
            assert_eq!(
                snippet.text,
                &text[snippet.start_utf8 as usize..snippet.end_utf8 as usize]
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Highlights (R9-R12)
// ---------------------------------------------------------------------------

#[test]
fn highlights_are_sorted_non_overlapping_and_in_bounds() {
    // SPEC-0011-R9, R32: byte ranges into the snippet text.
    let text = "O orçamento e o orcamento revisado; Orçamento final.";
    let case = Case::whole(text, &["orcamento"]);
    let snippet = case.run("orçamento").expect("snippet").snippet;
    assert!(!snippet.highlights.is_empty());
    let mut previous = 0_u32;
    for highlight in &snippet.highlights {
        assert!(highlight.start_utf8 >= previous);
        assert!(highlight.end_utf8 > highlight.start_utf8);
        assert!(usize::try_from(highlight.end_utf8).is_ok_and(|end| end <= snippet.text.len()));
        let slice = &snippet.text[highlight.start_utf8 as usize..highlight.end_utf8 as usize];
        assert_eq!(fold(slice), "orcamento");
        previous = highlight.end_utf8;
    }
}

#[test]
fn highlight_spans_match_the_original_text() {
    // SPEC-0011-R9: a folded match maps back to the original byte range and is
    // tagged `Folded`, an exact one `Exact`.
    let text = "Renovação do contrato. renovacao assinada.";
    let case = Case::whole(text, &["renovacao"]);
    let snippet = case.run("renovação").expect("snippet").snippet;
    let kinds: Vec<HighlightKind> = snippet.highlights.iter().map(|hit| hit.kind).collect();
    assert_eq!(kinds, vec![HighlightKind::Folded, HighlightKind::Exact]);
    for highlight in &snippet.highlights {
        let slice = &snippet.text[highlight.start_utf8 as usize..highlight.end_utf8 as usize];
        assert_eq!(fold(slice), "renovacao");
        assert_eq!(highlight.kind == HighlightKind::Exact, slice == "renovacao");
    }
}

#[test]
fn no_highlight_overlaps_another() {
    // SPEC-0011-R9: no character is covered by two spans.
    let text = "annual report annualreport annual report";
    let case = Case::whole(text, &["annual", "annual report"]);
    let snippet = case.run("annual report").expect("snippet").snippet;
    let covered: usize = snippet
        .highlights
        .iter()
        .map(|hit| (hit.end_utf8 - hit.start_utf8) as usize)
        .sum();
    let mut seen = vec![false; snippet.text.len()];
    for highlight in &snippet.highlights {
        for slot in &mut seen[highlight.start_utf8 as usize..highlight.end_utf8 as usize] {
            assert!(!*slot, "overlapping highlights");
            *slot = true;
        }
    }
    assert_eq!(seen.iter().filter(|covered| **covered).count(), covered);
}

#[test]
fn semantic_only_match_returns_snippet_without_highlights() {
    // SPEC-0011-R10: no query term occurs; still a snippet, no highlight.
    let text = REPORT;
    let case = Case::whole(text, &["zebra", "girafa"]);
    let outcome = case.run("zebra girafa").expect("snippet");
    assert_eq!(outcome.snippet.highlights, Vec::new());
    assert!(!outcome.snippet.text.is_empty());
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
}

#[test]
fn highlights_only_where_a_query_term_occurs() {
    // SPEC-0011-R10: a highlight never invents a term.
    for (text, keys) in [
        ("alpha beta gamma", &["alpha"][..]),
        ("nada relevante aqui", &["zebra"][..]),
        ("Renovação anual", &["renovacao"][..]),
    ] {
        let case = Case::whole(text, keys);
        let snippet = case.run(keys[0]).expect("snippet").snippet;
        for highlight in &snippet.highlights {
            let slice = &snippet.text[highlight.start_utf8 as usize..highlight.end_utf8 as usize];
            assert!(keys.iter().any(|key| fold(slice) == *key));
        }
    }
}

#[test]
fn a_query_without_a_word_returns_the_leading_window() {
    // SPEC-0011-R11: deterministic leading window, no highlights. A query of
    // function words only has them as its words, and they are marked.
    let text = REPORT;
    let config = SnippetConfig::default();
    let clock = SnippetPassClock::default();
    let passage = Case::whole(text, &[]).span();
    let run = |query: &str| {
        let (words, phrases) = analyzed(query);
        extract(
            &SnippetRequest {
                query: SnippetQuery {
                    text: query,
                    words: &words,
                    phrases: &phrases,
                },
                document_text: text,
                passage: &passage,
                passage_rank: 0,
            },
            &ExtractOptions {
                config: &config,
                scorer: None,
                clock: &clock,
                headroom_ms: None,
                cancel: None,
            },
        )
        .expect("snippet")
        .snippet
    };
    for query in ["", "   ", "??? !!!"] {
        let first = run(query);
        assert_eq!(first, run(query));
        assert_eq!(first.start_utf8, 0, "query {query:?}");
        assert!(first.highlights.is_empty(), "query {query:?}");
    }
    let marked = run("o de do");
    let found: Vec<&str> = marked
        .highlights
        .iter()
        .map(|hit| &marked.text[hit.start_utf8 as usize..hit.end_utf8 as usize])
        .collect();
    assert!(!found.is_empty());
    assert!(
        found
            .iter()
            .all(|word| ["o", "de", "do"].contains(&fold(word).as_str())),
        "{found:?}"
    );
}

#[test]
fn no_whitespace_is_inserted_for_unspaced_scripts() {
    // SPEC-0011-R12: the slice is byte-identical; no zero-width or space is added.
    for text in [
        "索引を作成します。検索は高速です。",
        "การค้นหาข้อความ ทำงานได้เร็ว",
        "東京都の天気予報です。",
    ] {
        let case = Case::whole(text, &[]);
        let snippet = case.run("").expect("snippet").snippet;
        assert_eq!(
            snippet.text,
            &text[snippet.start_utf8 as usize..snippet.end_utf8 as usize]
        );
        assert!(!snippet.text.contains('\u{200B}'));
        assert!(!snippet.text.contains('\u{FEFF}'));
    }
}

// ---------------------------------------------------------------------------
// Locale independence and markup (R13, R14)
// ---------------------------------------------------------------------------

#[test]
fn snippet_is_locale_and_timezone_independent() {
    // SPEC-0011-R13: no locale, timezone, or wall-clock input exists in the
    // path; equal inputs give equal bytes.
    let source: String = [
        include_str!("mod.rs"),
        include_str!("segment.rs"),
        include_str!("window.rs"),
        include_str!("highlight.rs"),
        include_str!("scorer.rs"),
    ]
    .concat();
    for forbidden in ["std::env", "SystemTime", "chrono", "LANG", "LC_"] {
        assert!(!source.contains(forbidden), "snippet path uses {forbidden}");
    }
    let case = Case::whole(REPORT, &["orcamento"]);
    let first = case.run("orçamento").expect("snippet");
    let second = case.run("orçamento").expect("snippet");
    assert_eq!(first.snippet.start_utf8, second.snippet.start_utf8);
    assert_eq!(first.snippet.highlights, second.snippet.highlights);
}

#[test]
fn folding_tables_match_the_active_analyzer_version() {
    // SPEC-0011-R13: folding is the analyzer's own table, not a second copy.
    assert_eq!(fold("Renovação"), "renovacao");
    let case = Case::whole("Renovação do orçamento", &["renovacao"]);
    let snippet = case.run("Renovação").expect("snippet").snippet;
    let highlight = snippet.highlights.first().expect("highlight");
    assert_eq!(
        fold(&snippet.text[highlight.start_utf8 as usize..highlight.end_utf8 as usize]),
        "renovacao"
    );
    assert_eq!(HEURISTIC_VERSION, 2, "the heuristic formula version");
}

#[test]
fn snippet_never_emits_generated_markup() {
    // SPEC-0011-R14: no HTML, Markdown, or ANSI escapes; source characters pass.
    let text = "Use <script>alert(\"x\")</script> & <b>bold</b> ```code``` here.";
    let case = Case::whole(text, &["script"]);
    let snippet = case.run("script").expect("snippet").snippet;
    for forbidden in ["<mark>", "</mark>", "**", "```", "\u{1b}["] {
        // The source text's own backticks stay: only *generated* markup is
        // forbidden, and the fixture's literal ``` must survive untouched.
        if forbidden == "```" {
            continue;
        }
        assert!(
            !snippet.text.contains(forbidden),
            "{forbidden} in {:?}",
            snippet.text
        );
    }
    assert!(snippet.text.contains("<script>"));
    assert!(snippet.text.contains('&'));
    assert!(snippet.text.contains('"'));
}

#[test]
fn angle_brackets_pass_through_unchanged() {
    // SPEC-0011-R14: `<`, `>`, `&`, and `"` are literal text.
    let text = "a < b && c > d \"quote\"";
    let case = Case::whole(text, &[]);
    let snippet = case.run("").expect("snippet").snippet;
    assert_eq!(snippet.text, text);
}

// ---------------------------------------------------------------------------
// Determinism, budget, and bounds (R15-R17)
// ---------------------------------------------------------------------------

#[test]
fn snippet_extraction_is_deterministic_given_a_fixed_scorer_outcome() {
    // SPEC-0011-R15: fixed input and fixed scorer outcome, identical bytes.
    let case = Case::whole(REPORT, &["orcamento"]);
    let scorer = FakeScorer::new(vec![0.1, 0.9, 0.4, 0.7, 0.2, 0.3, 0.8]);
    let clock = StepClock::new(0);
    let config = model_config(SnippetEngineKind::BiEncoder);
    let first = run_model(&case, "orçamento", &config, &scorer, &clock, None, None)
        .expect("snippet")
        .snippet;
    let second = run_model(&case, "orçamento", &config, &scorer, &clock, None, None)
        .expect("snippet")
        .snippet;
    assert_eq!(first, second);
    assert_eq!(first.strategy, SnippetStrategy::BiEncoder);
    assert_eq!(scorer.calls(), 2);
}

#[test]
fn budget_fallback_is_reported_as_strategy() {
    // SPEC-0011-R15, R26: a slow call is abandoned and the fallback is visible.
    let case = Case::whole(REPORT, &["orcamento"]);
    let scorer = FakeScorer::new(vec![0.1; 7]);
    let clock = StepClock::new(100);
    let config = model_config(SnippetEngineKind::CrossEncoder);
    let outcome =
        run_model(&case, "orçamento", &config, &scorer, &clock, None, None).expect("snippet");
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
    assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerBudget));
}

#[test]
fn work_is_bounded_by_config() {
    // SPEC-0011-R16: at most `max_sentences_examined` sentences are scored.
    let text = (0..20)
        .map(|index| format!("Frase número {index} com palavras."))
        .collect::<Vec<_>>()
        .join(" ");
    let case = Case::whole(&text, &["palavras"]);
    let scorer = FakeScorer::new(vec![0.5; 3]);
    let clock = StepClock::new(0);
    let config = SnippetConfig {
        max_sentences_examined: 3,
        engine: SnippetEngineKind::CrossEncoder,
        ..SnippetConfig::default()
    };
    let outcome =
        run_model(&case, "palavras", &config, &scorer, &clock, None, None).expect("snippet");
    assert_eq!(scorer.examined(), vec![3]);
    assert!(!outcome.snippet.text.is_empty());
}

#[test]
fn no_snippet_beyond_max_results() {
    // SPEC-0011-R16: results past the depth carry no snippet and are counted.
    let items: Vec<PassageInput<'_>> = (0..5)
        .map(|_| PassageInput {
            document_text: "Uma frase curta sobre o orçamento.",
            passage: PassageSpan {
                start_char: 0,
                end_char: 34,
                locator: Locator::Line { line: 1 },
            },
            passage_rank: 0,
        })
        .collect();
    let config = SnippetConfig {
        max_results: 2,
        ..SnippetConfig::default()
    };
    let clock = SnippetPassClock::default();
    let words = words_of(&["orcamento".to_string()]);
    let outcome = extract_many(
        SnippetQuery {
            text: "orçamento",
            words: &words,
            phrases: &[],
        },
        &items,
        5,
        &ExtractOptions {
            config: &config,
            scorer: None,
            clock: &clock,
            headroom_ms: None,
            cancel: None,
        },
    )
    .expect("pass");
    assert_eq!(outcome.snippets.len(), 5);
    assert!(outcome.snippets[0].is_some());
    assert!(outcome.snippets[1].is_some());
    assert!(outcome.snippets[2..].iter().all(Option::is_none));
    assert_eq!(outcome.report.beyond_cap, 3);
    assert_eq!(outcome.report.computed, 2);
}

#[test]
fn evaluation_depth_above_cap_gets_no_snippet_and_is_counted() {
    // SPEC-0011-R16: `max_results_cap` bounds an evaluation depth.
    let text = "Uma frase sobre contratos.";
    let items: Vec<PassageInput<'_>> = (0..4)
        .map(|_| PassageInput {
            document_text: text,
            passage: PassageSpan {
                start_char: 0,
                end_char: u32::try_from(text.chars().count()).unwrap_or(26),
                locator: Locator::Page { page: 1 },
            },
            passage_rank: 0,
        })
        .collect();
    let config = SnippetConfig {
        max_results: 1000,
        max_results_cap: 3,
        ..SnippetConfig::default()
    };
    let clock = SnippetPassClock::default();
    let words = words_of(&[]);
    let outcome = extract_many(
        SnippetQuery {
            text: "contratos",
            words: &words,
            phrases: &[],
        },
        &items,
        100,
        &ExtractOptions {
            config: &config,
            scorer: None,
            clock: &clock,
            headroom_ms: None,
            cancel: None,
        },
    )
    .expect("pass");
    assert_eq!(outcome.report.computed, 3);
    assert_eq!(outcome.report.beyond_cap, 1);
}

#[test]
fn cancel_is_polled_between_results_and_batches() {
    // SPEC-0011-R17: a cancelled pass returns no partial list.
    let token = CancelToken::new();
    token.cancel();
    let case = Case::whole(REPORT, &[]);
    let clock = SnippetPassClock::default();
    let config = SnippetConfig::default();
    let error = run_model(
        &case,
        "",
        &config,
        &HeuristicScorer::new(),
        &clock,
        None,
        Some(&token),
    )
    .expect_err("cancelled");
    assert_eq!(error, SnippetError::Cancelled);

    // A scorer that cancels mid-batch stops the whole pass.
    let token = CancelToken::new();
    let mut scorer = FakeScorer::new(vec![0.5]);
    scorer.cancel = Some(token.clone());
    scorer.failure = Failure::Cancel;
    let items: Vec<PassageInput<'_>> = (0..3)
        .map(|_| PassageInput {
            document_text: "Uma frase.",
            passage: PassageSpan {
                start_char: 0,
                end_char: 10,
                locator: Locator::Line { line: 1 },
            },
            passage_rank: 0,
        })
        .collect();
    let config = model_config(SnippetEngineKind::BiEncoder);
    let words = words_of(&[]);
    let error = extract_many(
        SnippetQuery {
            text: "",
            words: &words,
            phrases: &[],
        },
        &items,
        3,
        &ExtractOptions {
            config: &config,
            scorer: Some(&scorer),
            clock: &clock,
            headroom_ms: None,
            cancel: Some(&token),
        },
    )
    .expect_err("cancelled");
    assert_eq!(error, SnippetError::Cancelled);
}

// ---------------------------------------------------------------------------
// Errors and degradation (R18-R21)
// ---------------------------------------------------------------------------

#[test]
fn missing_offsets_are_typed_and_degrade_one_result() {
    // SPEC-0011-R18, Q9: one empty span degrades one result, the pass continues.
    let empty = Case::new("Algum texto.", 0, 0, &[]);
    assert_eq!(
        empty.run("").expect_err("empty span"),
        SnippetError::MissingOffsets
    );
    let blank = Case::new("", 0, 0, &[]);
    assert_eq!(
        blank.run("").expect_err("empty text"),
        SnippetError::MissingOffsets
    );

    let text = "Uma frase sobre contratos.";
    let chars = u32::try_from(text.chars().count()).unwrap_or(26);
    let items = vec![
        PassageInput {
            document_text: "",
            passage: PassageSpan {
                start_char: 0,
                end_char: 0,
                locator: Locator::Line { line: 1 },
            },
            passage_rank: 0,
        },
        PassageInput {
            document_text: text,
            passage: PassageSpan {
                start_char: 0,
                end_char: chars,
                locator: Locator::Line { line: 2 },
            },
            passage_rank: 1,
        },
    ];
    let config = SnippetConfig::default();
    let clock = SnippetPassClock::default();
    let words = words_of(&[]);
    let outcome = extract_many(
        SnippetQuery {
            text: "contratos",
            words: &words,
            phrases: &[],
        },
        &items,
        2,
        &ExtractOptions {
            config: &config,
            scorer: None,
            clock: &clock,
            headroom_ms: None,
            cancel: None,
        },
    )
    .expect("the pass succeeds");
    assert!(outcome.snippets[0].is_none());
    assert!(outcome.snippets[1].is_some());
    assert_eq!(outcome.report.degraded, 1);
}

#[test]
fn offsets_out_of_range_do_not_fail_the_search() {
    // SPEC-0011-R18: an out-of-range span degrades its result only.
    let case = Case::new("abc", 0, 9, &[]);
    assert_eq!(
        case.run("").expect_err("out of range"),
        SnippetError::OffsetsOutOfRange {
            start: 0,
            end: 9,
            chars: 3
        }
    );
    let items = vec![PassageInput {
        document_text: "abc",
        passage: PassageSpan {
            start_char: 0,
            end_char: 9,
            locator: Locator::Line { line: 1 },
        },
        passage_rank: 0,
    }];
    let config = SnippetConfig::default();
    let clock = SnippetPassClock::default();
    let words = words_of(&[]);
    let outcome = extract_many(
        SnippetQuery {
            text: "",
            words: &words,
            phrases: &[],
        },
        &items,
        1,
        &ExtractOptions {
            config: &config,
            scorer: None,
            clock: &clock,
            headroom_ms: None,
            cancel: None,
        },
    )
    .expect("the pass succeeds");
    assert!(outcome.snippets[0].is_none());
    assert_eq!(outcome.report.degraded, 1);
}

#[test]
fn reversed_span_is_reported_not_sliced() {
    // SPEC-0011-R18, R19: a reversed span is a typed error, never a panic.
    let case = Case::new("abcdef", 4, 2, &[]);
    assert!(matches!(
        case.run("").expect_err("reversed"),
        SnippetError::OffsetsOutOfRange {
            start: 4,
            end: 2,
            ..
        }
    ));
}

#[test]
fn snippet_engine_never_panics_on_arbitrary_input() {
    // SPEC-0011-R19: arbitrary text and every span, no panic.
    let texts = [
        "",
        " ",
        "\u{0}",
        "a\u{301}\u{301}\u{301}",
        "👨‍👩‍👧‍👦",
        "한",
        "ภาษาไทย",
        "line\nline\r\nline",
        "<>&\"'",
        "索引。",
    ];
    for text in texts {
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        for start in 0..=chars + 1 {
            for end in [0, start, start + 1, chars, chars + 1] {
                let case = Case::new(text, start, end, &["a"]);
                let config = SnippetConfig {
                    window_min_chars: 1,
                    window_max_chars: 3,
                    ..SnippetConfig::default()
                };
                // Any outcome is fine; a panic is not.
                let _ = case.run_with("a", &config);
            }
        }
    }
}

#[test]
fn non_finite_scorer_output_is_rejected() {
    // SPEC-0011-R19, R26: NaN scores fall back to the heuristic.
    let case = Case::whole(REPORT, &["orcamento"]);
    let scorer = FakeScorer::new(vec![f32::NAN; 7]);
    let clock = StepClock::new(0);
    let config = model_config(SnippetEngineKind::CrossEncoder);
    let outcome =
        run_model(&case, "orçamento", &config, &scorer, &clock, None, None).expect("snippet");
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
    assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerError));
}

#[test]
fn snippet_errors_and_spans_contain_no_sentinels() {
    // SPEC-0011-R20: errors and the one pipeline span carry counts only.
    let sentinel = "sentinel-дир-42";
    let cases = [
        SnippetError::MissingOffsets,
        SnippetError::OffsetsOutOfRange {
            start: 0,
            end: 9,
            chars: 3,
        },
        SnippetError::NotCharBoundary { char_index: 1 },
        SnippetError::Cancelled,
        SnippetError::InvalidConfig {
            field: "snippets.window_min_chars",
        },
        SnippetError::InvalidScorerOutput,
    ];
    for error in cases {
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains(sentinel));
        assert!(!rendered.contains("document"));
    }
    // The engine emits no tracing event at all; the pipeline's only span records
    // the result count (`search.snippets`), never text.
    let source = include_str!("mod.rs");
    assert!(!source.contains("tracing::"));
}

#[test]
fn locator_is_passed_through_unchanged() {
    // SPEC-0011-R21: every SPEC-0004 locator kind survives untouched.
    let text = "Uma frase sobre contratos e orçamentos.";
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let locators = [
        Locator::Page { page: 3 },
        Locator::Slide { slide: 2 },
        Locator::SheetCell {
            sheet: 1,
            row: 4,
            col: 5,
        },
        Locator::Line { line: 9 },
        Locator::Region {
            page: 1,
            x: 10,
            y: 20,
            width: 30,
            height: 40,
        },
    ];
    for locator in locators {
        let passage = PassageSpan {
            start_char: 0,
            end_char: chars,
            locator,
        };
        let clock = SnippetPassClock::default();
        let config = SnippetConfig::default();
        let words = words_of(&[]);
        let outcome = extract(
            &SnippetRequest {
                query: SnippetQuery {
                    text: "contratos",
                    words: &words,
                    phrases: &[],
                },
                document_text: text,
                passage: &passage,
                passage_rank: 0,
            },
            &ExtractOptions {
                config: &config,
                scorer: None,
                clock: &clock,
                headroom_ms: None,
                cancel: None,
            },
        )
        .expect("snippet");
        assert_eq!(outcome.snippet.locator, locator);
    }
}

#[test]
fn locator_never_derived_from_offsets() {
    // SPEC-0011-R21: moving the span changes the offsets, never the locator.
    let text = "Primeira frase. Segunda frase. Terceira frase.";
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let clock = SnippetPassClock::default();
    let config = SnippetConfig::default();
    let locator = Locator::Page { page: 42 };
    let mut observed = Vec::new();
    for start in [0, 16, 31] {
        let passage = PassageSpan {
            start_char: start,
            end_char: chars,
            locator,
        };
        let words = words_of(&["frase".to_string()]);
        let outcome = extract(
            &SnippetRequest {
                query: SnippetQuery {
                    text: "frase",
                    words: &words,
                    phrases: &[],
                },
                document_text: text,
                passage: &passage,
                passage_rank: 0,
            },
            &ExtractOptions {
                config: &config,
                scorer: None,
                clock: &clock,
                headroom_ms: None,
                cancel: None,
            },
        )
        .expect("snippet");
        assert_eq!(outcome.snippet.locator, locator);
        observed.push(outcome.snippet.start_utf8);
    }
    assert_ne!(observed[0], observed[1]);
}

// ---------------------------------------------------------------------------
// Character to byte conversion (R33)
// ---------------------------------------------------------------------------

#[test]
fn char_to_byte_conversion_happens_once() {
    // SPEC-0011-R33: one map per extraction, reused by window and highlights.
    let case = Case::whole(REPORT, &["orcamento"]);
    let before = offsets::CONSTRUCTIONS.with(std::cell::Cell::get);
    let outcome = case.run("orçamento").expect("snippet");
    let after = offsets::CONSTRUCTIONS.with(std::cell::Cell::get);
    assert_eq!(after - before, 1);
    assert!(!outcome.snippet.highlights.is_empty());
}

// ---------------------------------------------------------------------------
// Scorer interface and fail-open (R22-R27)
// ---------------------------------------------------------------------------

#[test]
fn heuristic_snippets_work_without_any_model() {
    // SPEC-0011-R23: no model, no session, a full-quality snippet.
    let case = Case::whole(REPORT, &["orcamento"]);
    let outcome = case.run("orçamento").expect("snippet");
    assert_eq!(outcome.degraded, None);
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
    assert!(
        outcome.snippet.text.contains("renovação") || outcome.snippet.text.contains("orçamento")
    );
}

#[test]
fn snippets_load_no_session() {
    // SPEC-0011-R23: the engine names no inference session or embedder.
    let source = [
        include_str!("mod.rs"),
        include_str!("scorer.rs"),
        include_str!("segment.rs"),
        include_str!("window.rs"),
        include_str!("highlight.rs"),
        include_str!("offsets.rs"),
    ]
    .concat();
    for forbidden in [
        "TextEmbedder",
        "CrossEncoderReranker",
        "Session",
        "seeky_infer",
    ] {
        assert!(
            !source.contains(forbidden),
            "snippet path names {forbidden}"
        );
    }
    let case = Case::whole(REPORT, &[]);
    assert!(case.run("").is_ok());
}

#[test]
fn absent_scorer_falls_back_to_heuristic() {
    // SPEC-0011-R26: a configured model engine without a scorer degrades.
    let case = Case::whole(REPORT, &["orcamento"]);
    let config = model_config(SnippetEngineKind::BiEncoder);
    let clock = SnippetPassClock::default();
    let passage = case.span();
    let words = words_of(&case.keys);
    let outcome = extract(
        &SnippetRequest {
            query: SnippetQuery {
                text: "orçamento",
                words: &words,
                phrases: &[],
            },
            document_text: &case.text,
            passage: &passage,
            passage_rank: 0,
        },
        &ExtractOptions {
            config: &config,
            scorer: None,
            clock: &clock,
            headroom_ms: None,
            cancel: None,
        },
    )
    .expect("snippet");
    assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerAbsent));
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
    assert!(!outcome.snippet.text.is_empty());
}

#[test]
fn scorer_error_fails_open_with_typed_event() {
    // SPEC-0011-R26.
    for failure in [Failure::Runtime, Failure::WrongLength] {
        let case = Case::whole(REPORT, &["orcamento"]);
        let scorer = FakeScorer::failing(failure);
        let clock = StepClock::new(0);
        let config = model_config(SnippetEngineKind::BiEncoder);
        let outcome =
            run_model(&case, "orçamento", &config, &scorer, &clock, None, None).expect("snippet");
        assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerError));
        assert_eq!(outcome.snippet.strategy, SnippetStrategy::Heuristic);
    }
}

#[test]
fn slow_scorer_is_abandoned_within_its_budget() {
    // SPEC-0011-R26: a fake clock proves the per-result budget is enforced.
    let case = Case::whole(REPORT, &["orcamento"]);
    let scorer = FakeScorer::new(vec![0.5; 7]);
    let config = model_config(SnippetEngineKind::CrossEncoder);
    let within = StepClock::new(2);
    let outcome =
        run_model(&case, "orçamento", &config, &scorer, &within, None, None).expect("snippet");
    assert_eq!(outcome.degraded, None);
    assert_eq!(outcome.snippet.strategy, SnippetStrategy::CrossEncoder);

    let slow = StepClock::new(21);
    let outcome =
        run_model(&case, "orçamento", &config, &scorer, &slow, None, None).expect("snippet");
    assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerBudget));
}

#[test]
fn s3_headroom_below_one_call_skips_the_scorer() {
    // SPEC-0011-R26, §5.4: headroom takes precedence over the per-call budget.
    let case = Case::whole(REPORT, &["orcamento"]);
    let scorer = FakeScorer::new(vec![0.5; 7]);
    let clock = StepClock::new(0);
    let config = model_config(SnippetEngineKind::BiEncoder);
    let outcome =
        run_model(&case, "orçamento", &config, &scorer, &clock, Some(5), None).expect("snippet");
    assert_eq!(outcome.degraded, Some(DegradeReason::SnippetScorerBudget));
    assert_eq!(scorer.calls(), 0);
}

#[test]
fn challengers_run_behind_the_scorer_trait() {
    // SPEC-0011-R27: a challenger is only a `SnippetScorer`; no engine type.
    let case = Case::whole(REPORT, &["orcamento"]);
    let clock = StepClock::new(0);
    for engine in [
        SnippetEngineKind::BiEncoder,
        SnippetEngineKind::CrossEncoder,
    ] {
        let scorer = FakeScorer::new(vec![0.5; 7]);
        let config = model_config(engine);
        let outcome =
            run_model(&case, "orçamento", &config, &scorer, &clock, None, None).expect("snippet");
        assert_eq!(outcome.snippet.strategy, engine.strategy());
        assert_eq!(scorer.calls(), 1);
    }
}

// ---------------------------------------------------------------------------
// Cost
// ---------------------------------------------------------------------------

/// `cargo test --release -p seeky-search --lib snippet_microbenchmark -- --ignored --nocapture`
#[test]
#[ignore = "release microbenchmark; run explicitly with --release --ignored"]
#[allow(clippy::print_stdout)]
fn snippet_microbenchmark() {
    const RESULTS: usize = 50;
    const RUNS: usize = 400;
    let sentences = [
        "A renovação do contrato de aluguel foi aprovada pelo conselho em março. ",
        "O relatório descreve as despesas, os prazos e as equipas envolvidas no projeto. ",
        "Os orçamentos anuais seguem o plano aprovado na reunião anterior. ",
        "Nada mais foi registrado sobre o assunto nesta página do documento. ",
    ];
    let texts: Vec<String> = (0..RESULTS)
        .map(|result| {
            (result..)
                .map(|n| sentences[n % sentences.len()])
                .flat_map(str::chars)
                .take(1_800)
                .collect()
        })
        .collect();
    let items: Vec<PassageInput<'_>> = texts
        .iter()
        .enumerate()
        .map(|(rank, text)| PassageInput {
            document_text: text,
            passage: PassageSpan {
                start_char: 0,
                end_char: 1_800,
                locator: Locator::Page { page: 1 },
            },
            passage_rank: rank,
        })
        .collect();
    let query = "renovação contrato orçamento anual conselho aluguel";
    let analysis = crate::query::analyze(
        query,
        &seeky_core::QueryConfig::default(),
        &crate::query::QueryEnvironment::default(),
    );
    let by_start = vec![false; analysis.concepts.len()];
    let config = SnippetConfig {
        max_results: RESULTS,
        ..SnippetConfig::default()
    };
    let clock = SnippetPassClock::default();
    let options = ExtractOptions {
        config: &config,
        scorer: None,
        clock: &clock,
        headroom_ms: None,
        cancel: None,
    };
    let mut times: Vec<u128> = (0..RUNS)
        .map(|_| {
            let started = std::time::Instant::now();
            // The words are made once for a query, as the pipeline does.
            let words = QueryWords::new(&analysis.concepts, &by_start);
            let query = SnippetQuery {
                text: query,
                words: &words,
                phrases: &analysis.phrases,
            };
            let outcome = extract_many(query, &items, RESULTS, &options).expect("pass");
            let time = started.elapsed().as_micros();
            assert_eq!(outcome.report.computed, RESULTS);
            assert!(
                outcome
                    .snippets
                    .iter()
                    .all(|s| !s.as_ref().expect("s").highlights.is_empty())
            );
            time
        })
        .collect();
    times.sort_unstable();
    println!(
        "{RESULTS} snippets: p50 {} us, p95 {} us",
        times[RUNS / 2],
        times[RUNS * 95 / 100]
    );
}
