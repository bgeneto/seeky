//! Chunking profile tests (WP-2.10).

#![allow(clippy::unwrap_used)]

use super::*;
use seeky_core::{ExtractInput, ExtractLimits, ExtractionService};
use seeky_extract::ChunkStrategy;

// WP-2.10: without a profile the pipeline is the deployed one.
#[test]
fn no_profile_is_the_deployed_path() {
    assert!(resolve_plan(None).unwrap().is_none());
    assert!(resolve_plan(Some("")).unwrap().is_none());
    assert!(resolve_plan(Some("   ")).unwrap().is_none());
}

// WP-2.10: a mistyped profile fails the open instead of measuring the default.
#[test]
fn a_bad_profile_is_rejected() {
    let error = resolve_plan(Some("structure,targt=384"))
        .err()
        .unwrap_or_else(|| panic!("a bad profile is rejected"));
    assert!(
        error.to_string().contains(PROFILE_ENV),
        "unexpected error: {error}"
    );
    assert!(resolve_plan(Some("nonsense")).is_err());
    assert!(resolve_plan(Some("chars,overlap=-1")).is_err());
}

// WP-2.10: the grid the bake-off runs parses to the strategies it names.
#[test]
fn the_grid_parses_to_the_named_strategies() {
    let structure = resolve_plan(Some("structure,target=384,overlap=48,min=24,header=1"))
        .unwrap()
        .unwrap();
    assert_eq!(
        structure.strategy,
        ChunkStrategy::Structure(seeky_core::ChunkRecipe::DEFAULT)
    );
    assert!(structure.heading_header);
    let token = resolve_plan(Some("token,target=128,overlap=0"))
        .unwrap()
        .unwrap();
    assert_eq!(
        token.strategy,
        ChunkStrategy::TokenWindow {
            target_tokens: 128,
            overlap_tokens: 0,
        }
    );
    assert!(!token.heading_header);
    let chars = resolve_plan(Some("chars,chars=1200,overlap=200"))
        .unwrap()
        .unwrap();
    assert_eq!(chars, seeky_extract::ChunkPlan::CHARS_BASELINE);
}

/// A structured plan needs blocks: a document with no blocks yields no chunk,
/// so the engine must wrap the in-process extractor, and this test pins that a
/// structure plan over an empty document produces no chunk at all.
#[test]
fn a_structure_plan_needs_a_structured_extraction() {
    let dir = std::env::temp_dir().join(format!(
        "seeky-chunker-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("contract.md");
    std::fs::write(
        &path,
        "# Contract\n\n## Term\n\nThe renewal term is twelve months and renews automatically \
         unless either party gives written notice at least thirty days before the anniversary \
         date.\n\n## Payment\n\nPayment falls due on the first business day of the month.\n",
    )
    .unwrap();

    let structured = seeky_extract::InProcessExtraction::new();
    let limits = ExtractLimits::for_format(seeky_core::DocumentFormat::Markdown);
    let plan = resolve_plan(Some("structure,target=24,overlap=8,min=4"))
        .unwrap()
        .unwrap();
    let text_plan = resolve_plan(Some("token,target=24,overlap=0"))
        .unwrap()
        .unwrap();

    let chunk_count = |service: &dyn ExtractionService, plan: &seeky_extract::ChunkPlan| {
        let input = ExtractInput {
            path: &path,
            format: seeky_core::DocumentFormat::Markdown,
            class: seeky_core::FileClass::Document,
        };
        let document = service
            .extract(&input, &limits, &seeky_core::CancelToken::new())
            .unwrap();
        seeky_extract::chunk_with_plan(&document, plan, &seeky_core::CancelToken::new())
            .0
            .len()
    };

    // The in-process extractor produces the blocks the structure plan needs:
    // a heading closes the previous chunk, so a document with headings splits.
    assert!(chunk_count(&structured, &plan) >= 2);
    // A token window does not need them.
    assert!(chunk_count(&structured, &text_plan) >= 1);
    // A document without blocks yields nothing for a structure plan.
    let empty = seeky_core::ExtractedDocument::empty(seeky_core::DocumentFormat::Markdown);
    assert!(
        seeky_extract::chunk_with_plan(&empty, &plan, &seeky_core::CancelToken::new())
            .0
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
