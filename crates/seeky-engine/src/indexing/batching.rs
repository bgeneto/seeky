//! The pipeline seam's batch policy: which cache-missing passages of one file
//! go into one `embed_passages` call (SPEC-0007 §5.4, R19).
//!
//! The pipeline chooses **which passages**; everything inside the call (length
//! sorting, padding, static-shape buckets, micro-batching, truncation) is
//! `seeky-infer`'s and SPEC-0005-R12's, so it is deliberately not reimplemented
//! here. What the seam adds is the bound: a window takes the cache-missing
//! passages **in passage order** until either the governor's batch size or its
//! token budget would be exceeded, so a window of long passages is smaller than
//! a window of short ones without reordering anything.
//!
//! The composition is a pure function of `(texts, hint)`: equal inputs produce
//! equal windows, which is what the deterministic-batch test asserts.

use seeky_core::GovernorHint;

/// A contiguous run of cache-missing passages, in passage order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    /// First index in the cache-missing slice.
    pub start: usize,
    /// One past the last index.
    pub end: usize,
}

impl Window {
    /// Number of passages the window carries.
    #[must_use]
    pub fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the window carries nothing.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

/// The next window of `texts`: a bounded prefix in passage order.
///
/// At least one passage enters every window, even when a single passage's
/// estimate exceeds the token budget: the pipeline must hand every cache-missing
/// passage to the embedder once and unmodified (R19), and dropping or truncating
/// it here would violate that.
#[must_use]
pub fn plan_window(texts: &[String], hint: &GovernorHint) -> Window {
    let max_batch = hint.indexing_max_batch_size.max(1);
    let max_tokens = hint.indexing_max_batch_tokens.max(1);
    let mut end = 0;
    let mut tokens = 0_usize;
    for text in texts {
        if end >= max_batch {
            break;
        }
        let cost = estimated_tokens(text);
        if end > 0 && tokens.saturating_add(cost) > max_tokens {
            break;
        }
        tokens = tokens.saturating_add(cost);
        end += 1;
    }
    Window { start: 0, end }
}

/// The versioned token estimate the chunker already uses (SPEC-0008 §5.7), so
/// the seam and the chunker agree on what "a token" costs. Zero is never used
/// as a cost: an empty passage still consumes one slot.
#[must_use]
pub fn estimated_tokens(text: &str) -> usize {
    usize::try_from(seeky_extract::estimate_tokens(text))
        .unwrap_or(usize::MAX)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::GovernorHint;

    fn hint(max_batch_size: usize, max_batch_tokens: usize) -> GovernorHint {
        GovernorHint {
            indexing_max_batch_size: max_batch_size,
            indexing_max_batch_tokens: max_batch_tokens,
            ..GovernorHint::default()
        }
    }

    fn passages(lengths: &[usize]) -> Vec<String> {
        lengths
            .iter()
            .map(|length| "word ".repeat(*length / 5 + 1))
            .collect()
    }

    // SPEC-0007-R19: a window is bounded by the batch size.
    #[test]
    fn window_respects_the_batch_size_bound() {
        let texts = passages(&[10, 10, 10, 10, 10]);
        let window = plan_window(&texts, &hint(2, 100_000));
        assert_eq!(window, Window { start: 0, end: 2 });
    }

    // SPEC-0007-R19: a window is bounded by the token budget, so long passages
    // compose a smaller window than short ones with the same batch bound.
    #[test]
    fn window_respects_the_token_budget() {
        let short = passages(&[20, 20, 20, 20, 20, 20]);
        let short_window = plan_window(&short, &hint(16, 64));
        let long = vec!["word ".repeat(400); 6];
        let long_window = plan_window(&long, &hint(16, 64));
        assert_eq!(
            short_window.len(),
            6,
            "short passages fit the budget: {short_window:?}"
        );
        assert_eq!(
            long_window.len(),
            1,
            "one long passage is its own window: {long_window:?}"
        );
    }

    // SPEC-0007-R19: an oversized single passage still enters a window exactly
    // once; the seam never drops or truncates it.
    #[test]
    fn an_oversized_passage_is_its_own_window() {
        let texts = vec!["x".repeat(100_000), "short".to_string()];
        let window = plan_window(&texts, &hint(8, 8));
        assert_eq!(window, Window { start: 0, end: 1 });
        assert_eq!(plan_window(&texts[1..], &hint(8, 8)).len(), 1);
    }

    // SPEC-0007-R19: equal inputs produce equal windows, and the window is a
    // passage-order prefix (never sorted or reordered at the seam).
    #[test]
    fn window_composition_is_deterministic_and_in_passage_order() {
        let texts = vec![
            "x".repeat(400),
            "short one".to_string(),
            "short two".to_string(),
            "y".repeat(300),
            "short three".to_string(),
        ];
        let first = plan_window(&texts, &hint(3, 40));
        for _ in 0..8 {
            assert_eq!(first, plan_window(&texts, &hint(3, 40)));
        }
        assert_eq!(first.start, 0);
        assert!(first.end > 0);
        // The first passage alone exceeds 40 estimated tokens, so it is alone.
        assert_eq!(first.end, 1);
        // And the whole slice is consumed strictly left to right.
        let mut offset = 0;
        while offset < texts.len() {
            let window = plan_window(&texts[offset..], &hint(3, 40));
            assert!(!window.is_empty());
            offset += window.end;
        }
        assert_eq!(
            offset,
            texts.len(),
            "every passage lands in exactly one window"
        );
    }

    // SPEC-0007-R19: a zero batch bound never yields an empty, spinning window.
    #[test]
    fn a_degenerate_bound_still_makes_progress() {
        let texts = passages(&[5, 5]);
        assert_eq!(plan_window(&texts, &hint(0, 0)).len(), 1);
        assert!(plan_window(&[], &hint(4, 4)).is_empty());
    }
}
