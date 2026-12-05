//! Chunking tests (SPEC-0008-R17-R22, §6.1).

#![allow(clippy::unwrap_used)]

use super::*;
use seeky_core::{BlockKind, DocumentFormat, EstimatorId, ExtractionStats, PartialInfo};

fn block(
    kind: BlockKind,
    text: &str,
    locator: Option<Locator>,
) -> (BlockKind, String, Option<Locator>) {
    (kind, text.to_string(), locator)
}

/// Build a document from `(kind, text, locator)` triples joined by newlines.
fn document(blocks: &[(BlockKind, String, Option<Locator>)]) -> ExtractedDocument {
    let mut text = String::new();
    let mut out = Vec::new();
    for (kind, body, locator) in blocks {
        let start = u32::try_from(text.chars().count()).unwrap();
        text.push_str(body);
        let end = u32::try_from(text.chars().count()).unwrap();
        text.push('\n');
        out.push(Block {
            kind: *kind,
            span: TextSpan::new(start, end),
            locator: *locator,
            language: None,
        });
    }
    let trimmed = text.trim_end().chars().count();
    text = text.chars().take(trimmed).collect();
    ExtractedDocument {
        format: DocumentFormat::PlainText,
        text,
        blocks: out,
        language: None,
        partial: PartialInfo::default(),
        ocr: None,
        stats: ExtractionStats::default(),
    }
}

fn paragraph(blocks: &mut Vec<(BlockKind, String, Option<Locator>)>, text: &str) {
    blocks.push(block(BlockKind::Paragraph, text, None));
}

fn long_paragraphs(count: usize) -> ExtractedDocument {
    let mut blocks = Vec::new();
    for index in 0..count {
        paragraph(
            &mut blocks,
            &format!(
                "Paragraph {index} explains the renewal terms in enough words to fill a sentence \
                 or two, and it keeps going until the reader is sure of the point."
            ),
        );
    }
    document(&blocks)
}

fn small_recipe() -> ChunkRecipe {
    ChunkRecipe {
        target_tokens: 40,
        overlap_tokens: 8,
        min_tokens: 4,
        ..ChunkRecipe::DEFAULT
    }
}

fn hashes(doc: &ExtractedDocument, recipe: &ChunkRecipe) -> Vec<[u8; 32]> {
    let (chunks, _) = chunk(doc, recipe, &CancelToken::new());
    chunks.iter().map(|chunk| chunk.text_hash).collect()
}

// SPEC-0008-R17: a chunk never crosses a page or slide boundary.
#[test]
fn chunk_never_crosses_a_page_or_slide_boundary() {
    let mut blocks = Vec::new();
    for page in 1..=4 {
        let locator = Some(Locator::Page {
            page: i64::from(page),
        });
        blocks.push(block(
            BlockKind::Paragraph,
            &format!("Page {page} first sentence. Page {page} second sentence, longer one."),
            locator,
        ));
    }
    let document = document(&blocks);
    let (chunks, _) = chunk(&document, &small_recipe(), &CancelToken::new());
    assert!(chunks.len() >= 4, "chunks={}", chunks.len());
    for chunk in &chunks {
        let first = document
            .blocks
            .iter()
            .find(|block| block.span.start <= chunk.span.start && chunk.span.start < block.span.end)
            .and_then(|block| block.locator);
        let last = document
            .blocks
            .iter()
            .find(|block| block.span.start < chunk.span.end && chunk.span.end <= block.span.end)
            .and_then(|block| block.locator);
        assert_eq!(first, last, "chunk crossed a page boundary");
    }
}

// SPEC-0008-R17: chunks end on sentence boundaries when the next sentence fits.
// The budget must hold one sentence; an oversized sentence is split at a word
// boundary instead (§5.7 step 2, proved by the oversized-sentence tests).
#[test]
fn chunk_prefers_sentence_boundaries() {
    let text = "First sentence here. Second sentence follows it. Third closes the block.";
    let document = document(&[block(BlockKind::Paragraph, text, None)]);
    let recipe = ChunkRecipe {
        target_tokens: 10,
        overlap_tokens: 0,
        min_tokens: 0,
        ..ChunkRecipe::DEFAULT
    };
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 1, "expected several chunks");
    let characters: Vec<char> = document.text.chars().collect();
    for chunk in &chunks {
        let end = usize::try_from(chunk.span.end).unwrap();
        let previous = characters
            .get(end.saturating_sub(1))
            .copied()
            .unwrap_or(' ');
        assert!(
            matches!(previous, '.' | '!' | '?' | ';' | '\n'),
            "chunk ended mid-sentence at {previous:?}"
        );
    }
}

// SPEC-0008-R17: the chunks cover the text, with overlap but no loss of
// non-whitespace text. A gap may only hold whitespace (the newline between two
// blocks); no content is ever left out.
#[test]
fn chunks_cover_the_text_without_gaps_beyond_overlap() {
    let document = long_paragraphs(12);
    let recipe = small_recipe();
    let characters: Vec<char> = document.text.chars().collect();
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 2);
    assert_eq!(chunks[0].span.start, 0, "first chunk must start at 0");
    let mut previous = chunks[0].span;
    for chunk in &chunks[1..] {
        if chunk.span.start > previous.end {
            let gap_start = usize::try_from(previous.end).unwrap();
            let gap_end = usize::try_from(chunk.span.start).unwrap();
            for (offset, character) in characters[gap_start..gap_end].iter().enumerate() {
                assert!(
                    character.is_whitespace(),
                    "gap at {} drops {character:?}",
                    gap_start + offset
                );
            }
        }
        assert!(chunk.span.start >= previous.start);
        assert!(chunk.span.end >= previous.end);
        previous = chunk.span;
    }
    assert_eq!(
        chunks.last().map(|chunk| chunk.span.end),
        Some(document.char_len())
    );
}

// SPEC-0008-R17: no chunk is empty.
#[test]
fn no_empty_chunks() {
    let document = long_paragraphs(8);
    let (chunks, _) = chunk(&document, &small_recipe(), &CancelToken::new());
    assert!(!chunks.is_empty());
    for chunk in &chunks {
        assert!(!chunk.span.is_empty(), "empty chunk");
        assert!(!chunk_text(&document, chunk).trim().is_empty());
    }
}

// SPEC-0008-R19: a local edit changes the chunk that contains it (and at most
// its neighbour).
#[test]
fn local_edit_changes_only_the_chunk_and_its_neighbour() {
    let original = long_paragraphs(24);
    let recipe = small_recipe();
    let before = hashes(&original, &recipe);
    // A same-length substitution: "renewal" -> "payment".
    let edited_text = original.text.replacen("renewal", "payment", 1);
    let mut edited = long_paragraphs(24);
    edited.text = edited_text;
    let after = hashes(&edited, &recipe);
    assert_eq!(before.len(), after.len(), "chunk count changed");
    let changed: Vec<usize> = before
        .iter()
        .zip(&after)
        .enumerate()
        .filter(|(_, (left, right))| left != right)
        .map(|(index, _)| index)
        .collect();
    assert!(!changed.is_empty(), "the edit was not reflected");
    assert!(
        changed.len() <= 2,
        "an edit changed {} chunks: {changed:?}",
        changed.len()
    );
}

// SPEC-0008-R19: an anchored edit leaves the embedding inputs of later
// passages unchanged, so their cache keys still hit.
#[test]
fn anchored_edit_keeps_downstream_passage_embeddings_cached() {
    let original = long_paragraphs(24);
    let recipe = small_recipe();
    let before = chunk(&original, &recipe, &CancelToken::new()).0;
    let edited_text = original.text.replacen("renewal", "payment", 1);
    let mut edited = long_paragraphs(24);
    edited.text = edited_text;
    let after = chunk(&edited, &recipe, &CancelToken::new()).0;
    assert_eq!(before.len(), after.len());
    let changed = before
        .iter()
        .zip(&after)
        .position(|(left, right)| left.text_hash != right.text_hash)
        .expect("the edit is reflected");
    for index in changed + 2..before.len() {
        assert_eq!(
            embedding_input(&original, &before[index], 1),
            embedding_input(&edited, &after[index], 1),
            "passage {index} embedding input changed"
        );
    }
}

// SPEC-0008-R19: appending changes only the final chunk.
#[test]
fn appending_changes_only_the_final_chunk() {
    let recipe = small_recipe();
    let short = long_paragraphs(10);
    let before = hashes(&short, &recipe);
    let longer = long_paragraphs(14);
    let after = hashes(&longer, &recipe);
    assert!(after.len() > before.len(), "no new chunks");
    let common = before.len().min(after.len());
    let mut differences = 0usize;
    for index in 0..common {
        if before[index] != after[index] {
            differences += 1;
            assert_eq!(
                index,
                before.len() - 1,
                "chunk {index} before the final one changed"
            );
        }
    }
    assert!(differences <= 1);
}

// SPEC-0008-R19: every chunk before the final one is preserved by an append.
#[test]
fn appending_preserves_every_chunk_before_the_final_one() {
    let recipe = small_recipe();
    let short = long_paragraphs(9);
    let before = hashes(&short, &recipe);
    let longer = long_paragraphs(13);
    let after = hashes(&longer, &recipe);
    assert!(before.len() >= 2);
    for index in 0..before.len() - 1 {
        assert_eq!(
            before[index], after[index],
            "chunk {index} changed although only the end grew"
        );
    }
}

// SPEC-0008-R18: the embedding input is the heading path then the text.
#[test]
fn embedding_input_is_heading_path_then_text() {
    // The page break makes the paragraph its own chunk, so the chunk carries
    // both headings in its path instead of opening at the last one.
    let blocks = vec![
        block(
            BlockKind::Heading { level: 1 },
            "Contract",
            Some(Locator::Page { page: 1 }),
        ),
        block(
            BlockKind::Heading { level: 2 },
            "Term",
            Some(Locator::Page { page: 1 }),
        ),
        block(
            BlockKind::Paragraph,
            "The term is twelve months and renews automatically.",
            Some(Locator::Page { page: 2 }),
        ),
    ];
    let document = document(&blocks);
    let recipe = ChunkRecipe {
        target_tokens: 40,
        overlap_tokens: 0,
        min_tokens: 0,
        ..ChunkRecipe::DEFAULT
    };
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    let paragraph_chunk = chunks
        .iter()
        .find(|chunk| super::chunk_text(&document, chunk).contains("The term is twelve months"))
        .expect("the paragraph chunk");
    assert_eq!(paragraph_chunk.heading_path.len(), 2);
    assert_eq!(paragraph_chunk.heading_path[0].text, "Contract");
    assert_eq!(paragraph_chunk.heading_path[1].text, "Term");
    let input = embedding_input(&document, paragraph_chunk, 1);
    let expected = format!(
        "# Contract\n## Term\n\n{}",
        chunk_text_of_text(&document, paragraph_chunk)
    );
    assert_eq!(input.as_ref(), expected);
}

fn chunk_text_of_text(document: &ExtractedDocument, chunk: &Chunk) -> String {
    super::chunk_text(document, chunk)
}

// SPEC-0008-R18: a document without headings yields exactly the chunk text.
#[test]
fn document_without_headings_has_an_empty_heading_path() {
    let document = long_paragraphs(4);
    let (chunks, _) = chunk(&document, &small_recipe(), &CancelToken::new());
    for chunk in &chunks {
        assert!(chunk.heading_path.is_empty());
        assert_eq!(
            embedding_input(&document, chunk, 1).as_ref(),
            super::chunk_text(&document, chunk)
        );
    }
}

// SPEC-0008-R18: no file name, folder, or extension reaches the input.
#[test]
fn rename_and_move_never_change_the_embedding_input() {
    let document = long_paragraphs(4);
    let (chunks, _) = chunk(&document, &small_recipe(), &CancelToken::new());
    for chunk in &chunks {
        let input = embedding_input(&document, chunk, 1).into_owned();
        for forbidden in ["renewal.txt", "/home/", "C:\\", ".txt", ".pdf"] {
            assert!(
                !input.contains(forbidden),
                "embedding input leaked {forbidden}"
            );
        }
    }
}

// SPEC-0008-R20: the key changes with every recipe element.
#[test]
fn chunking_key_changes_with_every_recipe_element() {
    let base = ChunkRecipe::DEFAULT;
    let key = chunking_key(&base);
    let variants = [
        ChunkRecipe { format: 2, ..base },
        ChunkRecipe {
            target_tokens: base.target_tokens + 1,
            ..base
        },
        ChunkRecipe {
            overlap_tokens: base.overlap_tokens + 1,
            ..base
        },
        ChunkRecipe {
            min_tokens: base.min_tokens + 1,
            ..base
        },
        ChunkRecipe {
            heading_path_format: 2,
            ..base
        },
        ChunkRecipe {
            normalization_format: 2,
            ..base
        },
        ChunkRecipe {
            max_chunks_per_file: base.max_chunks_per_file + 1,
            ..base
        },
        ChunkRecipe {
            estimator: EstimatorId {
                name: "other",
                version: 1,
            },
            ..base
        },
        ChunkRecipe {
            estimator: EstimatorId {
                name: base.estimator.name,
                version: 2,
            },
            ..base
        },
    ];
    for variant in variants {
        assert_ne!(
            chunking_key(&variant),
            key,
            "variant did not change the key"
        );
    }
}

// SPEC-0008-R20: a new chunking never mutates the passages of an old one.
#[test]
fn new_chunking_never_mutates_old_passages() {
    let document = long_paragraphs(8);
    let (first, _) = chunk(&document, &small_recipe(), &CancelToken::new());
    let snapshot: Vec<Chunk> = first.clone();
    let other = ChunkRecipe {
        target_tokens: 20,
        ..small_recipe()
    };
    let (second, _) = chunk(&document, &other, &CancelToken::new());
    assert_ne!(first, second, "the recipe change had no effect");
    assert_eq!(first, snapshot, "the earlier chunk list was mutated");
}

// SPEC-0008-R21: the estimator over-estimates tokens for pt and en.
#[test]
fn estimator_is_conservative_for_portuguese_and_english() {
    // Real tokenizers give roughly 1 token per 4 Latin characters; the
    // estimator must not come out below that, so truncation stays rare.
    for sample in [
        "O contrato de renovação não foi assinado pela empresa.",
        "The renewal contract was not signed by the company.",
    ] {
        let characters = u32::try_from(sample.chars().count()).unwrap();
        let estimate = estimate_tokens(sample);
        assert!(
            estimate >= characters.div_ceil(4),
            "estimate {estimate} below chars/4 for {characters} characters"
        );
        assert!(
            estimate <= characters,
            "estimate above one token per character"
        );
    }
    // CJK is tighter, which is the over-estimate the recipe wants.
    let cjk = "日本語のテキスト";
    assert!(estimate_tokens(cjk) > 0);
}

// SPEC-0008-R21: the chunker reports only model-independent statistics.
#[test]
fn chunker_reports_only_model_independent_stats() {
    let document = long_paragraphs(6);
    let (chunks, stats) = chunk(&document, &small_recipe(), &CancelToken::new());
    assert_eq!(stats.chunks, u32::try_from(chunks.len()).unwrap());
    assert!(!stats.capped);
    assert_eq!(stats.dropped_chars, 0);
    // No aggregate token estimate and no truncation count exist.
    let _ = (
        stats.chunks,
        stats.merged_tiny,
        stats.capped,
        stats.dropped_chars,
    );
    for chunk in &chunks {
        assert!(chunk.token_estimate > 0);
    }
}

// SPEC-0008-R22: a tiny block merges into a neighbour.
#[test]
fn tiny_blocks_merge_into_neighbouring_chunks() {
    // A short final page cannot merge forward, so it merges backward into the
    // previously final chunk, which is R19's single documented exception.
    let mut blocks = Vec::new();
    let long = "The renewal contract was not signed by the company, but the deadline for the \
                answer is thirty days and the amount does not change. Both parties agreed that \
                the notice period stays the same for the next term of the agreement.";
    blocks.push(block(
        BlockKind::Paragraph,
        long,
        Some(Locator::Page { page: 1 }),
    ));
    blocks.push(block(
        BlockKind::Paragraph,
        "Short.",
        Some(Locator::Page { page: 2 }),
    ));
    let document = document(&blocks);
    let recipe = ChunkRecipe {
        target_tokens: 40,
        overlap_tokens: 0,
        min_tokens: 20,
        ..ChunkRecipe::DEFAULT
    };
    let (chunks, stats) = chunk(&document, &recipe, &CancelToken::new());
    assert!(stats.merged_tiny > 0, "no merge was counted");
    assert!(!chunks.is_empty());
    for chunk in &chunks {
        assert!(
            chunk.token_estimate >= recipe.min_tokens || chunks.len() == 1,
            "a chunk stayed below the minimum"
        );
    }
}

// SPEC-0008-R22: a forward merge that leaves one still-tiny chunk must not
// underflow the backward-merge index.
#[test]
fn a_forward_merge_to_one_tiny_chunk_does_not_panic() {
    let blocks = vec![
        block(BlockKind::Paragraph, "Alpha beta.", None),
        block(BlockKind::Paragraph, "Gamma delta.", None),
    ];
    let document = document(&blocks);
    let recipe = ChunkRecipe {
        target_tokens: 5,
        overlap_tokens: 0,
        min_tokens: 100,
        ..ChunkRecipe::DEFAULT
    };
    let (chunks, stats) = chunk(&document, &recipe, &CancelToken::new());
    assert_eq!(chunks.len(), 1, "the two tiny chunks merged forward");
    assert_eq!(stats.merged_tiny, 1);
    assert!(chunks[0].token_estimate < recipe.min_tokens);
}

// SPEC-0008-R22: an oversized document is capped, with a counted reason.
#[test]
fn oversized_document_is_capped_with_a_counted_reason() {
    let document = long_paragraphs(40);
    let recipe = ChunkRecipe {
        target_tokens: 10,
        overlap_tokens: 2,
        min_tokens: 0,
        max_chunks_per_file: 3,
        ..ChunkRecipe::DEFAULT
    };
    let (chunks, stats) = chunk(&document, &recipe, &CancelToken::new());
    assert_eq!(chunks.len(), 3);
    assert!(stats.capped);
    assert!(stats.dropped_chars > 0);
    assert_eq!(stats.chunks, 3);
}

// SPEC-0008-R22: chunking is deterministic.
#[test]
fn chunking_is_deterministic() {
    let document = long_paragraphs(10);
    let recipe = small_recipe();
    let (first, first_stats) = chunk(&document, &recipe, &CancelToken::new());
    for _ in 0..4 {
        let (again, again_stats) = chunk(&document, &recipe, &CancelToken::new());
        assert_eq!(first, again);
        assert_eq!(first_stats, again_stats);
    }
}

// SPEC-0008-R20: the recipe's canonical JSON is stable and model-free.
#[test]
fn canonical_recipe_json_is_stable() {
    let recipe = ChunkRecipe::DEFAULT;
    let json = recipe.canonical_json();
    assert_eq!(json, recipe.canonical_json());
    assert!(json.starts_with("{\"format\":1,\"estimator\":{\"name\":\"chars-per-token\""));
    assert!(!json.contains("model"));
}

// Recorded conflict (2026-11-30, WP-2.6/WP-2.10): ADR-0033 decision 2 and
// SPEC-0008 §4.5 v0.5 name 256/32 as the target, but `seeky-core`'s
// `ChunkRecipe::DEFAULT` still holds the pre-amendment 384/48. The constant is
// outside this work package's paths (`seeky-core`), and moving it also changes
// `seeky-engine`'s grid-parse test, so this test pins the current values to
// force a deliberate migration: the change must land with the measured report,
// the `seeky-core` edit, and that engine test. It is not an endorsement of
// 384/48. `ChunkPlan::ADR_0033_TARGET` is the target recipe itself.
#[test]
fn chunk_recipe_default_still_holds_the_recorded_384_48_values() {
    assert_eq!(ChunkRecipe::DEFAULT.target_tokens, 384);
    assert_eq!(ChunkRecipe::DEFAULT.overlap_tokens, 48);
    assert_eq!(ChunkRecipe::DEFAULT.min_tokens, 24);
    assert_eq!(ChunkRecipe::DEFAULT.heading_path_format, 1);
}

// SPEC-0008-R28, ADR-0058: the hardcoded 2,000 chunk cap is retired; the
// extraction budget is the content bound and semantic work is capped separately.
#[test]
fn derived_chunk_cap_covers_the_extraction_budget() {
    assert_eq!(ChunkRecipe::DEFAULT.max_chunks_per_file, 0);
    assert_eq!(crate::ChunkPlan::CHARS_BASELINE.max_chunks_per_file, 0);
}

// SPEC-0008-R28: a zero cap disables the hard chunk cap, so the extraction
// budget is the only content bound; a positive cap still truncates with its
// counted reason.
#[test]
fn chunk_cap_never_drops_lexical_content_below_the_extraction_budget() {
    let document = long_paragraphs(8);
    let recipe = ChunkRecipe {
        target_tokens: 10,
        max_chunks_per_file: 2,
        ..ChunkRecipe::DEFAULT
    };
    let (capped, stats) = chunk(&document, &recipe, &CancelToken::new());
    assert_eq!(capped.len(), 2);
    assert!(stats.capped);
    let recipe = ChunkRecipe {
        max_chunks_per_file: 0,
        ..recipe
    };
    let (all, stats) = chunk(&document, &recipe, &CancelToken::new());
    assert!(all.len() > 2);
    assert!(!stats.capped);
}

// SPEC-0008-R15: language metadata never changes chunking or the embedding
// input.
#[test]
fn language_metadata_does_not_change_chunking_or_the_embedding_input() {
    use seeky_core::LanguageGuess;
    let mut document = long_paragraphs(6);
    let recipe = small_recipe();
    let (before, before_stats) = chunk(&document, &recipe, &CancelToken::new());
    let inputs: Vec<String> = before
        .iter()
        .map(|chunk| embedding_input(&document, chunk, 1).into_owned())
        .collect();
    document.language = Some(LanguageGuess {
        tag: "pt".to_string(),
        confidence: 0.99,
        unknown: false,
    });
    for block in &mut document.blocks {
        block.language = Some(LanguageGuess {
            tag: "en".to_string(),
            confidence: 0.99,
            unknown: false,
        });
    }
    let (after, after_stats) = chunk(&document, &recipe, &CancelToken::new());
    assert_eq!(before, after);
    assert_eq!(before_stats, after_stats);
    let again: Vec<String> = after
        .iter()
        .map(|chunk| embedding_input(&document, chunk, 1).into_owned())
        .collect();
    assert_eq!(inputs, again);
}

/// A document of one or more blocks with no sentence punctuation, so the whole
/// block is one chunking unit.
fn block_document(kind: BlockKind, text: String) -> ExtractedDocument {
    document(&[(kind, text, None)])
}

/// Target, overlap and minimum for the budget tests. `min_tokens = 0` keeps the
/// merge out of the size assertions.
fn budget_recipe(target_tokens: u32) -> ChunkRecipe {
    ChunkRecipe {
        target_tokens,
        overlap_tokens: 0,
        min_tokens: 0,
        ..ChunkRecipe::DEFAULT
    }
}

/// The ceiling SPEC-0008 permits: a merge may push a chunk to twice the target,
/// never more (ADR-0033 decision 3).
fn ceiling(target_tokens: u32) -> u32 {
    target_tokens * 2
}

/// A split in a document whose words are shorter than the budget never lands
/// inside a word: the character after a chunk end is whitespace, the document's
/// end, or sentence punctuation.
fn assert_word_boundaries(document: &ExtractedDocument, chunks: &[Chunk]) {
    let characters: Vec<char> = document.text.chars().collect();
    for chunk in chunks {
        let end = usize::try_from(chunk.span.end).unwrap();
        if end == 0 || end >= characters.len() {
            continue;
        }
        let previous = characters[end - 1];
        let next = characters[end];
        assert!(
            next.is_whitespace() || matches!(previous, '.' | '!' | '?' | '…' | ';' | '\n' | '。'),
            "chunk ended inside a word at {end}: {previous:?}|{next:?}"
        );
    }
}

/// Every chunk stays inside the ceiling and reports the text's own estimate.
fn assert_budget(document: &ExtractedDocument, recipe: &ChunkRecipe, chunks: &[Chunk]) {
    for chunk in chunks {
        assert!(
            chunk.token_estimate <= ceiling(recipe.target_tokens),
            "chunk estimate {} exceeds the ceiling {}",
            chunk.token_estimate,
            ceiling(recipe.target_tokens)
        );
        assert_eq!(
            estimate_tokens(&chunk_text(document, chunk)),
            chunk.token_estimate,
            "the reported estimate is not the chunk text's estimate"
        );
    }
}

// SPEC-0008-R17, §5.7 step 2: a long unpunctuated paragraph — one block and one
// sentence unit — is split at word boundaries instead of becoming one giant
// chunk. Regression for the WP-2.10 finding (27.2 % of chunks over a 512-token
// model maximum at 384/48).
#[test]
fn long_unpunctuated_paragraph_is_split_within_the_budget() {
    let mut text = String::new();
    for index in 0..300 {
        text.push_str(&format!("term{index} "));
    }
    let document = block_document(BlockKind::Paragraph, text);
    let recipe = budget_recipe(40);
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 3, "chunks={}", chunks.len());
    assert_budget(&document, &recipe, &chunks);
    assert_word_boundaries(&document, &chunks);
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= recipe.target_tokens,
            "chunk estimate {} exceeds the target {} for a split paragraph",
            chunk.token_estimate,
            recipe.target_tokens
        );
    }
}

// SPEC-0008-R17, §5.7 step 2: a single sentence larger than the budget is split
// at the last whitespace before the budget, never in the middle of a word and
// never above the ceiling.
#[test]
fn oversized_sentence_splits_at_the_last_whitespace_before_the_budget() {
    let mut sentence = String::from("The renewal term");
    for index in 0..400 {
        sentence.push_str(&format!(" clause{index}"));
    }
    sentence.push('.');
    let document = block_document(BlockKind::Paragraph, sentence);
    let recipe = budget_recipe(32);
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 3, "chunks={}", chunks.len());
    assert_budget(&document, &recipe, &chunks);
    assert_word_boundaries(&document, &chunks);
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= recipe.target_tokens,
            "an oversized sentence produced a chunk of {} tokens for target {}",
            chunk.token_estimate,
            recipe.target_tokens
        );
    }
    // The last chunk keeps the sentence's final period.
    let last = chunks.last().unwrap();
    assert!(chunk_text(&document, last).ends_with('.'));
}

// SPEC-0008-R17, §5.7 step 2: text without whitespace (CJK) has no word
// boundary to split at, so the fallback is a safe character boundary — never a
// panic and never a chunk above the ceiling.
#[test]
fn cjk_text_without_whitespace_splits_at_a_character_boundary() {
    let cjk = "日本語のテキストは検索エンジンの評価に使われる長い文章です";
    let document = block_document(BlockKind::Paragraph, cjk.repeat(40));
    let recipe = budget_recipe(24);
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 3, "chunks={}", chunks.len());
    assert_budget(&document, &recipe, &chunks);
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= recipe.target_tokens,
            "a CJK chunk of {} tokens exceeds the target {}",
            chunk.token_estimate,
            recipe.target_tokens
        );
    }
}

// SPEC-0008-R17, §5.7 step 2: oversized table rows and code blocks — the two
// structures a fixed window splits blindly and the fill loop used to swallow
// whole — are split inside the budget.
#[test]
fn oversized_table_row_and_code_block_stay_within_the_budget() {
    for kind in [BlockKind::SheetRow, BlockKind::Code] {
        let mut text = String::new();
        for index in 0..250 {
            text.push_str(&format!("cell{index} "));
        }
        let document = block_document(kind, text);
        let recipe = budget_recipe(48);
        let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
        assert!(
            chunks.len() > 3,
            "{kind:?} produced {} chunk(s)",
            chunks.len()
        );
        assert_budget(&document, &recipe, &chunks);
        assert_word_boundaries(&document, &chunks);
        for chunk in &chunks {
            assert!(
                chunk.token_estimate <= recipe.target_tokens,
                "{kind:?} chunk of {} tokens exceeds the target {}",
                chunk.token_estimate,
                recipe.target_tokens
            );
        }
    }
}

// SPEC-0008-R18, §5.7 step 2: with `heading_path_format = 1` the heading header
// is part of the embedding input, so it counts toward the budget. The input of
// every chunk — header, blank line, and text — stays inside the target.
#[test]
fn heading_header_counts_toward_the_token_budget() {
    let mut blocks = vec![
        block(
            BlockKind::Heading { level: 1 },
            "Master services agreement",
            None,
        ),
        block(
            BlockKind::Heading { level: 2 },
            "Renewal, notice, and termination for convenience",
            None,
        ),
        block(
            BlockKind::Heading { level: 3 },
            "Automatic renewal and the notice period",
            None,
        ),
    ];
    let mut body = String::new();
    for index in 0..400 {
        body.push_str(&format!("clause{index} "));
    }
    paragraph(&mut blocks, &body);
    let document = document(&blocks);
    let recipe = ChunkRecipe {
        overlap_tokens: 0,
        min_tokens: 0,
        ..budget_recipe(80)
    };
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 2, "chunks={}", chunks.len());
    let mut with_header = 0usize;
    for chunk in &chunks {
        assert!(chunk.token_estimate <= recipe.target_tokens);
        let input = embedding_input(&document, chunk, 1).into_owned();
        if !chunk.heading_path.is_empty() {
            with_header += 1;
            assert!(
                estimate_tokens(&input) <= recipe.target_tokens,
                "embedding input of {} tokens exceeds the target {}",
                estimate_tokens(&input),
                recipe.target_tokens
            );
        }
    }
    assert!(with_header > 0, "the fixture produced no headed chunk");
    assert_budget(&document, &recipe, &chunks);
}

/// A deterministic pseudo-random document mixing scripts, structure kinds, and
/// page breaks. The generator is seeded, so the property is reproducible.
fn generated_document(seed: u64) -> ExtractedDocument {
    let mut state = seed | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let words = [
        "renewal",
        "contract",
        "prazo",
        "renovação",
        "the",
        "of",
        "and",
        "não",
        "assinado",
        "検索",
        "エンジン",
        "日本語",
        "x",
    ];
    let mut blocks = Vec::new();
    for index in 0..40u64 {
        let kind = match next() % 7 {
            0 => BlockKind::Heading {
                level: u8::try_from(next() % 3 + 1).unwrap(),
            },
            1 => BlockKind::Code,
            2 => BlockKind::SheetRow,
            3 => BlockKind::ListItem,
            _ => BlockKind::Paragraph,
        };
        let page = match next() % 5 {
            0 => Some(Locator::Page {
                page: i64::try_from(index / 3).unwrap(),
            }),
            _ => None,
        };
        let mut text = String::new();
        let words_in_block = if matches!(kind, BlockKind::Heading { .. }) {
            next() % 3 + 1
        } else {
            next() % 60 + 1
        };
        for _ in 0..words_in_block {
            let word = words[usize::try_from(next() % 13).unwrap()];
            text.push_str(word);
            match next() % 6 {
                0 => text.push('.'),
                1 => text.push('。'),
                _ => text.push(' '),
            }
        }
        text.push_str(&format!("tail{index}"));
        blocks.push((kind, text, page));
    }
    document(&blocks)
}

// SPEC-0008-R21 property: no generated chunk carries more than the ceiling the
// spec permits, on a document that mixes sentences, CJK, code, sheet rows, and
// headings. This is the regression the WP-2.10 bake-off asked for.
#[test]
fn generated_chunk_estimates_never_exceed_the_ceiling() {
    for seed in [1u64, 7, 23, 101, 4_099] {
        let document = generated_document(seed);
        for target in [24u32, 40, 96, 256, 384] {
            let recipe = ChunkRecipe {
                target_tokens: target,
                overlap_tokens: target / 8,
                min_tokens: 4,
                ..ChunkRecipe::DEFAULT
            };
            let (chunks, stats) = chunk(&document, &recipe, &CancelToken::new());
            assert!(!chunks.is_empty(), "seed {seed} target {target}");
            assert_budget(&document, &recipe, &chunks);
            for chunk in &chunks {
                let header =
                    super::heading_header_tokens(&chunk.heading_path, recipe.heading_path_format);
                if header <= target {
                    let input = estimate_tokens(&embedding_input(&document, chunk, 1));
                    assert!(
                        input <= ceiling(target),
                        "seed {seed} target {target}: embedding input of {input} tokens \
                         exceeds the ceiling {}",
                        ceiling(target)
                    );
                }
            }
            // Determinism rides along: the same document and recipe repeat.
            let (again, again_stats) = chunk(&document, &recipe, &CancelToken::new());
            assert_eq!(chunks, again);
            assert_eq!(stats, again_stats);
        }
    }
}
