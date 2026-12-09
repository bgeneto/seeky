//! Strategy tests (WP-2.10 bake-off; invariants of SPEC-0008-R17).

#![allow(clippy::unwrap_used)]

use super::*;
use seeky_core::{Block, BlockKind, DocumentFormat, ExtractionStats, Locator, PartialInfo};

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

fn prose(paragraphs: usize) -> ExtractedDocument {
    let mut blocks = Vec::new();
    for index in 0..paragraphs {
        blocks.push((
            BlockKind::Paragraph,
            format!(
                "Paragraph {index} explains the renewal terms in enough words to fill a \
                 sentence or two, and it keeps going until the reader is sure of the point."
            ),
            None,
        ));
    }
    document(&blocks)
}

fn plans() -> Vec<ChunkPlan> {
    let mut plans = vec![ChunkPlan::CHARS_BASELINE, ChunkPlan::STRUCTURE_DEFAULT];
    for target in [24u32, 40, 96] {
        for overlap_tokens in [0u32, 8] {
            plans.push(ChunkPlan {
                strategy: ChunkStrategy::TokenWindow {
                    target_tokens: target,
                    overlap_tokens,
                },
                heading_header: false,
                max_chunks_per_file: 0,
            });
        }
    }
    plans
}

fn spans(plan: &ChunkPlan, doc: &ExtractedDocument) -> Vec<(u32, u32)> {
    chunk_with_plan(doc, plan, &CancelToken::new())
        .0
        .iter()
        .map(|chunk| (chunk.span.start, chunk.span.end))
        .collect()
}

// WP-2.10: every strategy covers the document's text, with overlap but no gap
// other than whitespace between trimmed windows.
#[test]
fn every_strategy_covers_the_text_without_gaps_beyond_overlap() {
    let doc = prose(14);
    let length = doc.char_len();
    let characters: Vec<char> = doc.text.chars().collect();
    for plan in plans() {
        let windows = spans(&plan, &doc);
        assert!(!windows.is_empty(), "no windows for {plan:?}");
        assert_eq!(windows[0].0, 0, "first window must start at 0 for {plan:?}");
        let mut previous = windows[0];
        for window in &windows[1..] {
            if window.0 > previous.1 {
                for position in previous.1..window.0 {
                    assert!(
                        characters[usize::try_from(position).unwrap()].is_whitespace(),
                        "non-whitespace text at {position} is lost for {plan:?}"
                    );
                }
            }
            assert!(window.0 >= previous.0, "windows went backwards");
            assert!(window.1 >= previous.1, "window did not advance");
            assert!(
                window.0 >= previous.0 + (previous.1 - previous.0) / 2,
                "overlap exceeded half of the previous window for {plan:?}"
            );
            previous = *window;
        }
        assert_eq!(
            windows.last().map(|window| window.1),
            Some(length),
            "the last window must reach the end for {plan:?}"
        );
        // No character of the document is left out of every window.
        let length = usize::try_from(length).unwrap();
        let mut covered = vec![false; length];
        for (start, end) in &windows {
            let from = usize::try_from(*start).unwrap();
            let to = usize::try_from(*end).unwrap().min(length);
            for slot in &mut covered[from..to] {
                *slot = true;
            }
        }
        for (position, character) in characters.iter().enumerate() {
            assert!(
                covered[position] || character.is_whitespace(),
                "character {position} of {plan:?} is in no window"
            );
        }
    }
}

// WP-2.10: no strategy emits an empty window.
#[test]
fn no_strategy_emits_an_empty_window() {
    let doc = prose(6);
    for plan in plans() {
        let (chunks, _) = chunk_with_plan(&doc, &plan, &CancelToken::new());
        assert!(!chunks.is_empty());
        for chunk in &chunks {
            assert!(!chunk.span.is_empty(), "empty span for {plan:?}");
            assert!(
                !super::super::chunk_text(&doc, chunk).trim().is_empty(),
                "blank text for {plan:?}"
            );
            assert!(chunk.token_estimate > 0);
        }
    }
}

// WP-2.10: a fixed window never starts inside a word, so a hit's first term is
// a whole term.
#[test]
fn windows_start_and_end_on_word_boundaries() {
    let doc = prose(10);
    let characters: Vec<char> = doc.text.chars().collect();
    for plan in plans() {
        for chunk in chunk_with_plan(&doc, &plan, &CancelToken::new()).0 {
            let start = usize::try_from(chunk.span.start).unwrap();
            let end = usize::try_from(chunk.span.end).unwrap();
            assert!(
                !characters[start].is_whitespace(),
                "window starts on whitespace for {plan:?}"
            );
            assert!(
                start == 0 || characters[start - 1].is_whitespace(),
                "window starts mid-word at {start} for {plan:?}"
            );
            let last = characters[end - 1];
            let next = characters.get(end).copied();
            assert!(
                !last.is_whitespace()
                    && (is_boundary(last) || next.is_none_or(char::is_whitespace)),
                "window ends mid-word at {end} for {plan:?}"
            );
        }
    }
}

// WP-2.10: the chunker is deterministic for a fixed document and plan.
#[test]
fn chunking_with_a_plan_is_deterministic() {
    let doc = prose(12);
    for plan in plans() {
        let first = chunk_with_plan(&doc, &plan, &CancelToken::new()).0;
        let second = chunk_with_plan(&doc, &plan, &CancelToken::new()).0;
        assert_eq!(first, second, "not deterministic for {plan:?}");
    }
}

// WP-2.10: the structure strategy is the SPEC-0008 chunker, unchanged.
#[test]
fn structure_plan_matches_the_spec_chunker() {
    let doc = prose(9);
    let recipe = ChunkRecipe {
        target_tokens: 30,
        overlap_tokens: 6,
        min_tokens: 4,
        ..ChunkRecipe::DEFAULT
    };
    let plan = ChunkPlan {
        strategy: ChunkStrategy::Structure(recipe),
        heading_header: true,
        max_chunks_per_file: recipe.max_chunks_per_file,
    };
    let with_plan = chunk_with_plan(&doc, &plan, &CancelToken::new());
    let direct = super::super::chunk(&doc, &recipe, &CancelToken::new());
    assert_eq!(with_plan.0, direct.0);
    assert_eq!(with_plan.1, direct.1);
}

// WP-2.10, SPEC-0008-R18: the plan's `header` switch is the recipe's
// `heading_path_format`, so the header is charged to the budget only when the
// plan emits it. A long heading path with the header on leaves less room for
// text than the same plan with it off.
#[test]
fn structure_plan_charges_the_header_only_when_it_emits_one() {
    let doc = document(&[
        (
            BlockKind::Heading { level: 1 },
            "Master services agreement".to_string(),
            None,
        ),
        (
            BlockKind::Heading { level: 2 },
            "Renewal, notice, and termination for convenience".to_string(),
            None,
        ),
        (
            BlockKind::Paragraph,
            "The term is twelve months and renews automatically. ".repeat(20),
            None,
        ),
    ]);
    let recipe = ChunkRecipe {
        target_tokens: 40,
        overlap_tokens: 0,
        min_tokens: 0,
        ..ChunkRecipe::DEFAULT
    };
    let with_header = ChunkPlan {
        strategy: ChunkStrategy::Structure(recipe),
        heading_header: true,
        max_chunks_per_file: recipe.max_chunks_per_file,
    };
    let mut without_header = with_header;
    without_header.heading_header = false;
    let headed = chunk_with_plan(&doc, &with_header, &CancelToken::new()).0;
    let plain = chunk_with_plan(&doc, &without_header, &CancelToken::new()).0;
    assert!(
        headed.len() > plain.len(),
        "the header did not shrink the text budget ({} vs {})",
        headed.len(),
        plain.len()
    );
}

// WP-2.10: fixed token windows are structure-blind; the SPEC-0008 chunker is
// not. This is the difference the bake-off measures, stated as a test.
#[test]
fn token_window_ignores_page_boundaries_the_structure_chunker_respects() {
    let mut blocks = Vec::new();
    for page in 1..=3 {
        blocks.push((
            BlockKind::Paragraph,
            format!(
                "Page {page} first sentence with several words in it. Page {page} second \
                 sentence, also with words that fill the window."
            ),
            Some(Locator::Page {
                page: i64::from(page),
            }),
        ));
    }
    let doc = document(&blocks);
    let token_plan = ChunkPlan {
        strategy: ChunkStrategy::TokenWindow {
            target_tokens: 24,
            overlap_tokens: 0,
        },
        heading_header: false,
        max_chunks_per_file: 0,
    };
    let crosses = chunk_with_plan(&doc, &token_plan, &CancelToken::new())
        .0
        .iter()
        .any(|chunk| {
            let first = doc
                .blocks
                .iter()
                .find(|block| {
                    block.span.start <= chunk.span.start && chunk.span.start < block.span.end
                })
                .and_then(|block| block.locator);
            let last = doc
                .blocks
                .iter()
                .find(|block| block.span.start < chunk.span.end && chunk.span.end <= block.span.end)
                .and_then(|block| block.locator);
            first != last
        });
    assert!(crosses, "token windows should cross a page boundary here");
    let recipe = ChunkRecipe {
        target_tokens: 24,
        overlap_tokens: 0,
        min_tokens: 0,
        ..ChunkRecipe::DEFAULT
    };
    for chunk in super::super::chunk(&doc, &recipe, &CancelToken::new()).0 {
        let first = doc
            .blocks
            .iter()
            .find(|block| block.span.start <= chunk.span.start && chunk.span.start < block.span.end)
            .and_then(|block| block.locator);
        let last = doc
            .blocks
            .iter()
            .find(|block| block.span.start < chunk.span.end && chunk.span.end <= block.span.end)
            .and_then(|block| block.locator);
        assert_eq!(first, last, "the SPEC chunker crossed a page boundary");
    }
}

// SPEC-0008-R18: the heading path comes from the chunk's position, not from the
// boundary policy.
#[test]
fn heading_path_is_taken_from_position_not_from_the_strategy() {
    let doc = document(&[
        (
            BlockKind::Heading { level: 1 },
            "Contract".to_string(),
            None,
        ),
        (BlockKind::Heading { level: 2 }, "Term".to_string(), None),
        (
            BlockKind::Paragraph,
            "The term is twelve months and renews automatically unless notice is given."
                .to_string(),
            None,
        ),
    ]);
    let plan = ChunkPlan {
        strategy: ChunkStrategy::TokenWindow {
            target_tokens: 4,
            overlap_tokens: 0,
        },
        heading_header: false,
        max_chunks_per_file: 0,
    };
    let (chunks, _) = chunk_with_plan(&doc, &plan, &CancelToken::new());
    assert!(chunks.len() >= 2);
    // The chunk that starts at "Term" carries "Contract" only: the heading that
    // opens it is not repeated in its own path.
    let term = chunks
        .iter()
        .find(|chunk| super::super::chunk_text(&doc, chunk).starts_with("Term"))
        .expect("a chunk starts at the second heading");
    let path: Vec<&str> = term
        .heading_path
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(path, vec!["Contract"]);
    // A later chunk sees both levels.
    let body = chunks.last().unwrap();
    let path: Vec<&str> = body
        .heading_path
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(path, vec!["Contract", "Term"]);
}

// WP-2.10: the cap is applied to every strategy and counted (R22's rule).
#[test]
fn the_per_file_cap_is_counted_for_every_strategy() {
    let doc = prose(40);
    for mut plan in plans() {
        plan.max_chunks_per_file = 2;
        let (chunks, stats) = chunk_with_plan(&doc, &plan, &CancelToken::new());
        assert_eq!(chunks.len(), 2, "cap not applied for {plan:?}");
        assert!(stats.capped, "cap not reported for {plan:?}");
        assert!(stats.dropped_chars > 0, "dropped text not counted");
        assert_eq!(stats.chunks, 2);
    }
}

// WP-2.10, SPEC-0008-R35: a document shorter than the 40-character fragment
// floor is one whole chunk, through the as-built chunker (ADR-0090's fallback)
// and through the same window policy in this API, over the same span.
#[test]
fn char_window_keeps_a_short_document_as_the_as_built_chunker_does() {
    let doc = document(&[(BlockKind::Paragraph, "Short note.".to_string(), None)]);
    let as_built: Vec<(usize, usize)> = crate::chunk_text(&doc.text)
        .into_iter()
        .map(|(_, start, end)| (start, end))
        .collect();
    let plan = ChunkPlan::CHARS_BASELINE;
    let windows = spans(&plan, &doc);
    assert_eq!(windows, vec![(0, doc.char_len())]);
    let as_built: Vec<(u32, u32)> = as_built
        .into_iter()
        .map(|(start, end)| {
            (
                u32::try_from(start).unwrap_or(u32::MAX),
                u32::try_from(end).unwrap_or(u32::MAX),
            )
        })
        .collect();
    assert_eq!(
        as_built, windows,
        "the as-built chunker keeps the short document whole"
    );
}

// WP-2.10: profiles are parsed strictly, so a mistyped benchmark run fails.
#[test]
fn plan_parse_accepts_the_grid_and_rejects_unknown_keys() {
    assert_eq!(
        ChunkPlan::parse("token,target=256,overlap=32,header=1"),
        Ok(ChunkPlan {
            strategy: ChunkStrategy::TokenWindow {
                target_tokens: 256,
                overlap_tokens: 32,
            },
            heading_header: true,
            max_chunks_per_file: 0,
        })
    );
    assert_eq!(
        ChunkPlan::parse("chars,chars=1200,overlap=200"),
        Ok(ChunkPlan::CHARS_BASELINE)
    );
    assert_eq!(
        ChunkPlan::parse("structure,target=384,overlap=48,min=24,header=1"),
        Ok(ChunkPlan::STRUCTURE_DEFAULT)
    );
    assert!(ChunkPlan::parse("structure,target=abc").is_err());
    assert!(ChunkPlan::parse("structure,targt=384").is_err());
    assert!(ChunkPlan::parse("nonsense").is_err());
    assert!(ChunkPlan::parse("chars,overlap=-1").is_err());
}

// ADR-0033 decision 2 and SPEC-0008 §4.5 v0.5: the accepted target recipe is
// structure-aware anchored chunking at 256/32/24 with the heading path on. It
// is a named plan, not a default: the deployed chunker remains CHARS_BASELINE,
// and `ChunkRecipe::DEFAULT` still holds the pre-amendment 384/48 until the
// measured report the ADR asks for exists.
#[test]
fn adr_0033_target_recipe_is_pinned() {
    let plan = ChunkPlan::ADR_0033_TARGET;
    assert_eq!(
        ChunkPlan::parse("structure,target=256,overlap=32,min=24,header=1"),
        Ok(plan)
    );
    let ChunkStrategy::Structure(recipe) = plan.strategy else {
        panic!("the ADR-0033 target is a structure plan");
    };
    assert_eq!(recipe.target_tokens, 256);
    assert_eq!(recipe.overlap_tokens, 32);
    assert_eq!(recipe.min_tokens, 24);
    assert_eq!(recipe.heading_path_format, 1);
    assert!(plan.heading_header);
    assert_eq!(plan.max_chunks_per_file, 0);
    assert_ne!(plan, ChunkPlan::STRUCTURE_DEFAULT);
    // SPEC-0008-R20: the chunking key is the canonical recipe JSON's hash, so a
    // target move must produce a different recipe and a new generation.
    assert_ne!(
        recipe.canonical_json(),
        ChunkRecipe::DEFAULT.canonical_json()
    );
    assert!(recipe.canonical_json().contains("\"target_tokens\":256"));
}

// ADR-0033 decision 3: the target recipe's chunks and their embedding inputs
// stay inside the ceiling the spec permits (twice the target, header charged).
#[test]
fn adr_0033_target_keeps_chunks_and_embedding_inputs_inside_the_budget() {
    let doc = prose(24);
    let plan = ChunkPlan::ADR_0033_TARGET;
    let (chunks, _) = chunk_with_plan(&doc, &plan, &CancelToken::new());
    assert!(!chunks.is_empty());
    let ceiling = 256 * 2;
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= ceiling,
            "chunk estimate {} exceeds the target ceiling {ceiling}",
            chunk.token_estimate
        );
        let input = estimate_tokens(&super::super::embedding_input(&doc, chunk, 1));
        assert!(
            input <= ceiling,
            "embedding input of {input} tokens exceeds the target ceiling {ceiling}"
        );
    }
}

// WP-2.10: the incremental estimator used by the window walk is the estimator
// the recipe records.
#[test]
fn incremental_units_match_the_estimate() {
    for sample in [
        "O contrato de renovação não foi assinado pela empresa.",
        "The renewal contract was not signed by the company.",
        "日本語のテキスト and some latin words mixed in.",
    ] {
        let units: f32 = sample.chars().map(token_units).sum();
        assert_eq!(estimate_tokens(sample), units.ceil() as u32);
    }
}
