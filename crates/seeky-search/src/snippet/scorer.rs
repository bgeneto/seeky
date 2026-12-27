//! The model-free heuristic scorer and the scorer wiring (SPEC-0011 §5.2, R22,
//! R23, R26).
//!
//! The default scorer needs no model, no session, and no manifest entry: it
//! scores candidate sentences from the query and the text alone, so a
//! lexical-only index still returns a full-quality snippet (R23). A model-backed
//! challenger enters through the same [`SnippetScorer`] trait and fails open to
//! this one (R26), which is why the pipeline can always name a scorer even when
//! no model is provisioned.

use crate::query::phrase_matches;
use seeky_core::{
    CancelToken, InferError, SnippetOptions, SnippetQuery, SnippetScorer, SnippetScorerId,
};
use std::time::Instant;

/// Version of the heuristic formula (§5.2).
///
/// A change to the weights, or to what counts as a word of the query in a
/// sentence, bumps this value: it is part of the scorer identity in the config
/// snapshot and the cache key (R22, R29).
pub const HEURISTIC_VERSION: u16 = 2;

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
        query: &SnippetQuery<'_>,
        sentences: &[&str],
        options: SnippetOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        let examined = sentences.len().min(options.max_sentences.max(1));
        let total = examined.max(1);
        let concepts = query.words.concepts();
        let mut scores = Vec::with_capacity(examined);
        for (index, sentence) in sentences.iter().take(examined).enumerate() {
            let coverage = if concepts == 0 {
                0.0
            } else {
                query.words.concepts_in(sentence).count_ones() as f32 / concepts as f32
            };
            let position = 1.0 - (index as f32 / total as f32);
            let exact_phrase = if phrase_matches(sentence, query.phrases) {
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
    use seeky_core::{QueryConfig, QueryWords};

    fn options() -> SnippetOptions {
        SnippetOptions {
            max_sentences: 60,
            max_tokens: 128,
            query_batch_limit: 8,
        }
    }

    /// The query as the analyzer reads it.
    struct Asked {
        text: &'static str,
        words: QueryWords,
    }

    impl Asked {
        fn new(text: &'static str) -> Self {
            let analysis = crate::query::analyze(
                text,
                &QueryConfig::default(),
                &crate::query::QueryEnvironment::default(),
            );
            Self {
                text,
                words: QueryWords::new(&analysis.concepts, &[]),
            }
        }

        fn query(&self) -> SnippetQuery<'_> {
            SnippetQuery {
                text: self.text,
                words: &self.words,
                phrases: &[],
            }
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
                &Asked::new("renovação orçamento").query(),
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
                &Asked::new("two").query(),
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
            .score_sentences(&Asked::new("q").query(), &["a"], options(), &cancel)
            .expect_err("cancelled");
        assert!(matches!(error, InferError::Cancelled));
    }
}
