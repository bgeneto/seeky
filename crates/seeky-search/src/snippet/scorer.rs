//! The model-free heuristic scorer and the scorer wiring (SPEC-0011 §5.2, R22,
//! R23, R26).
//!
//! The default scorer needs no model, no session, and no manifest entry: it
//! scores candidate sentences from the query and the text alone, so a
//! lexical-only index still returns a full-quality snippet (R23). A model-backed
//! challenger enters through the same [`SnippetScorer`] trait and fails open to
//! this one (R26), which is why the pipeline can always name a scorer even when
//! no model is provisioned.

use crate::query::normalize;
use seeky_core::{CancelToken, InferError, SnippetOptions, SnippetScorer, SnippetScorerId};
use std::time::Instant;

/// Version of the heuristic formula and its fold/stopword tables (§5.2).
///
/// A change to the weights, the tables, or the boundary rule bumps this value:
/// it is part of the scorer identity in the config snapshot and the cache key
/// (R22, R29).
pub const HEURISTIC_VERSION: u16 = 1;

/// Portuguese and English function words a snippet should not chase (§5.2, R11).
///
/// This is a snippet-local table, not an analyzer stopword list (ADR-0030 ships
/// no stemming and no stopwords on the retrieval path); it only decides that a
/// query made of these words carries no evidence to highlight.
pub(super) const STOPWORDS: [&str; 65] = [
    // English.
    "the", "a", "an", "of", "and", "or", "to", "in", "on", "at", "by", "for", "with", "is", "are",
    "was", "were", "be", "been", "it", "this", "that", "these", "those", "as", "from", "but", "do",
    "does", "did", "has", "have", "had", "will", "would", "can", "could", "should", "may", "might",
    // Portuguese.
    "o", "os", "um", "uma", "uns", "umas", "de", "do", "da", "dos", "das", "e", "ou", "em", "no",
    "na", "nos", "nas", "por", "para", "com", "que", "se", "ao", "aos",
];

/// Whether a folded term carries no evidence (R11).
pub(super) fn is_stopword(term: &str) -> bool {
    STOPWORDS.contains(&term)
}

/// Folded content terms of a query, unique and in query order.
///
/// A term is an alphanumeric run of at least two characters, folded with the
/// analyzer table (R13) and stripped of function words (R11).
pub(super) fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, terms: &mut Vec<String>| {
        if current.chars().count() >= 2 {
            let folded = normalize::fold(current);
            if !folded.is_empty() && !is_stopword(&folded) && !terms.contains(&folded) {
                terms.push(folded);
            }
        }
        current.clear();
    };
    for character in query.chars() {
        if character.is_alphanumeric() {
            current.push(character);
        } else {
            flush(&mut current, &mut terms);
        }
    }
    flush(&mut current, &mut terms);
    terms
}

/// Content keys of the analysis, minus function words and empty keys (R11).
pub(super) fn content_keys(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in keys {
        if key.is_empty() || is_stopword(key) {
            continue;
        }
        if !out.contains(key) {
            out.push(key.clone());
        }
    }
    out
}

/// Quoted phrases of the query, folded (§5.2).
///
/// Only balanced double-quoted spans count; an unbalanced quote is literal text.
fn quoted_phrases(query: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    let mut open: Option<usize> = None;
    for (index, character) in query.char_indices() {
        if character != '"' {
            continue;
        }
        match open.take() {
            Some(start) => {
                let phrase = &query[start..index];
                let folded = normalize::fold(phrase);
                if !folded.is_empty() {
                    phrases.push(folded);
                }
            }
            None => open = Some(index + character.len_utf8()),
        }
    }
    phrases
}

/// The model-free heuristic baseline (SPEC-0011 §5.2).
///
/// `score = 0.6·coverage + 0.3·position + 0.1·exact_phrase`, in `[0, 1]`, finite
/// by construction, aligned 1:1 with its input (R22).
#[derive(Clone, Debug)]
pub struct HeuristicScorer {
    id: SnippetScorerId,
}

impl Default for HeuristicScorer {
    fn default() -> Self {
        Self {
            id: SnippetScorerId::Heuristic {
                version: HEURISTIC_VERSION,
            },
        }
    }
}

impl HeuristicScorer {
    /// A baseline scorer with the committed formula version.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl SnippetScorer for HeuristicScorer {
    fn id(&self) -> &SnippetScorerId {
        &self.id
    }

    fn score_sentences(
        &self,
        query: &str,
        sentences: &[&str],
        options: SnippetOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        let terms: Vec<Vec<char>> = query_terms(query)
            .into_iter()
            .map(|term| term.chars().collect())
            .collect();
        let phrases = quoted_phrases(query);
        let examined = sentences.len().min(options.max_sentences.max(1));
        let total = examined.max(1);
        let mut scores = Vec::with_capacity(examined);
        let mut haystack: Vec<char> = Vec::new();
        for (index, sentence) in sentences.iter().take(examined).enumerate() {
            let folded = normalize::fold(sentence);
            let coverage = if terms.is_empty() {
                0.0
            } else {
                haystack.clear();
                haystack.extend(folded.chars());
                let matched = terms
                    .iter()
                    .filter(|term| super::highlight::contains_folded_term(&haystack, term))
                    .count();
                matched as f32 / terms.len() as f32
            };
            let position = 1.0 - (index as f32 / total as f32);
            let exact_phrase = if phrases.iter().any(|phrase| folded.contains(phrase)) {
                1.0
            } else {
                0.0
            };
            let score = 0.6 * coverage + 0.3 * position + 0.1 * exact_phrase;
            // Finite by construction; the clamp keeps a padded input in range.
            scores.push(score.clamp(0.0, 1.0));
        }
        Ok(scores)
    }
}

/// Time source of the snippet budget (R26).
pub trait SnippetClock: Send + Sync {
    /// Milliseconds since the pass started.
    fn now_ms(&self) -> u64;
}

/// Wall clock started when a pass begins.
#[derive(Debug)]
pub struct PassClock {
    start: Instant,
}

impl Default for PassClock {
    fn default() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl SnippetClock for PassClock {
    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

/// Optional scorer wiring of one pass (WP-4.10).
///
/// The engine owns the provisioned scorer and passes it here;
/// [`SnippetWiring::none`] is the deployed no-model path, where the heuristic
/// baseline still produces every snippet (R23) and a model engine degrades to
/// it with `SnippetScorerAbsent` (R26).
pub struct SnippetWiring<'a> {
    /// Provisioned scorer; `None` keeps the heuristic baseline (R23, R26).
    pub scorer: Option<&'a dyn SnippetScorer>,
    /// Time source of the per-result budget; `None` uses a [`PassClock`].
    pub clock: Option<&'a dyn SnippetClock>,
    /// Remaining S3 headroom in milliseconds; below one call the scorer is not
    /// invoked at all (§5.4).
    pub headroom_ms: Option<u64>,
}

impl SnippetWiring<'_> {
    /// The no-model wiring of the as-built pipeline (R23).
    #[must_use]
    pub const fn none() -> Self {
        Self {
            scorer: None,
            clock: None,
            headroom_ms: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> SnippetOptions {
        SnippetOptions {
            max_sentences: 60,
            max_tokens: 128,
            query_batch_limit: 8,
        }
    }

    #[test]
    fn heuristic_scorer_implements_the_trait() {
        // SPEC-0011-R22: the baseline is a `SnippetScorer` with a stable id and
        // no model identity.
        let scorer = HeuristicScorer::new();
        assert_eq!(
            scorer.id(),
            &SnippetScorerId::Heuristic {
                version: HEURISTIC_VERSION
            }
        );
        let cancel = CancelToken::new();
        let scores = scorer
            .score_sentences(
                "renovação orçamento",
                &["nada aqui", "a renovação do orçamento anual"],
                options(),
                &cancel,
            )
            .expect("scores");
        assert_eq!(scores.len(), 2);
        assert!(scores.iter().all(|score| score.is_finite()));
        assert!((0.0..=1.0).contains(&scores[0]));
        assert!(scores[1] > scores[0], "coverage must win: {scores:?}");
    }

    #[test]
    fn scorer_output_is_aligned_and_bounded() {
        // SPEC-0011-R16, R22: one score per sentence, capped at `max_sentences`.
        let scorer = HeuristicScorer::new();
        let cancel = CancelToken::new();
        let sentences = ["one", "two", "three", "four"];
        let scores = scorer
            .score_sentences(
                "two",
                &sentences,
                SnippetOptions {
                    max_sentences: 2,
                    ..options()
                },
                &cancel,
            )
            .expect("scores");
        assert_eq!(scores.len(), 2);
    }

    #[test]
    fn heuristic_polls_cancellation() {
        // SPEC-0011-R17: the scorer stops on a cancelled token.
        let cancel = CancelToken::new();
        cancel.cancel();
        let error = HeuristicScorer::new()
            .score_sentences("q", &["a"], options(), &cancel)
            .expect_err("cancelled");
        assert!(matches!(error, InferError::Cancelled));
    }

    #[test]
    fn function_words_are_not_content_terms() {
        // SPEC-0011-R11: a stopword-only query has no terms to chase.
        assert!(query_terms("the of and").is_empty());
        assert!(query_terms("o de e para").is_empty());
        assert_eq!(
            query_terms("Renovação do orçamento"),
            vec!["renovacao", "orcamento"]
        );
        assert!(
            content_keys(&["the".to_string(), "index".to_string()]).contains(&"index".to_string())
        );
    }

    #[test]
    fn quoted_phrases_are_folded_and_balanced_only() {
        assert_eq!(
            quoted_phrases("the \"Annual Report\" of"),
            vec!["annual report"]
        );
        assert!(quoted_phrases("an \"unbalanced quote").is_empty());
    }
}
