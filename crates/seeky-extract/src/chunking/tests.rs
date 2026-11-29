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

// SPEC-0008-R17: chunks end on sentence boundaries.
#[test]
fn chunk_prefers_sentence_boundaries() {
    let text = "First sentence here. Second sentence follows it. Third closes the block.";
    let document = document(&[block(BlockKind::Paragraph, text, None)]);
    let recipe = ChunkRecipe {
        target_tokens: 6,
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

// SPEC-0008-R17: the chunks cover the text, with overlap but no gap.
#[test]
fn chunks_cover_the_text_without_gaps_beyond_overlap() {
    let document = long_paragraphs(12);
    let recipe = small_recipe();
    let (chunks, _) = chunk(&document, &recipe, &CancelToken::new());
    assert!(chunks.len() > 2);
    assert_eq!(chunks[0].span.start, 0, "first chunk must start at 0");
    let mut previous = chunks[0].span;
    for chunk in &chunks[1..] {
        assert!(
            chunk.span.start <= previous.end,
            "gap between {} and {}",
            previous.end,
            chunk.span.start
        );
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
    let blocks = vec![
        block(BlockKind::Heading { level: 1 }, "Contract", None),
        block(BlockKind::Heading { level: 2 }, "Term", None),
        block(
            BlockKind::Paragraph,
            "The term is twelve months and renews automatically.",
            None,
        ),
    ];
    let document = document(&blocks);
    let recipe = ChunkRecipe {
        target_tokens: 1,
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
