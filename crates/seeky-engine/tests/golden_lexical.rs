mod common;

use common::{Mode, check_capture, committed_snapshot};
use seeky_engine::PIPELINE_VERSION;

/// SPEC-0002-R3, SPEC-0002-R15: the order of the application, without a model.
#[test]
fn golden_lexical() -> common::TestResult {
    common::run_golden(Mode::Lexical)
}

/// SPEC-0002-R4: the number in a golden file says which order it holds.
#[test]
fn a_capture_of_another_order_needs_a_new_version() -> common::TestResult {
    // A change that forgets one of the files fails here, without the model.
    for mode in [Mode::Lexical, Mode::HybridCpu] {
        assert_eq!(
            committed_snapshot(mode)?.golden_baseline_version,
            PIPELINE_VERSION
        );
    }
    let now = committed_snapshot(Mode::Lexical)?;

    // A release changes the version of the package and nothing else.
    let mut release = now.clone();
    release.seeky_version = "99.0.0".into();
    check_capture(Mode::Lexical, &now, &release)?;

    let mut moved = now.clone();
    let hits = &mut moved
        .queries
        .iter_mut()
        .find(|query| query.hits.len() > 1 && query.hits[0].score > query.hits[1].score)
        .expect("a query with an order")
        .hits;
    hits.swap(0, 1);
    let mut shorter = now.clone();
    shorter
        .queries
        .iter_mut()
        .find(|query| !query.hits.is_empty())
        .expect("a query with a result")
        .hits
        .pop();
    for mut changed in [moved, shorter] {
        assert!(check_capture(Mode::Lexical, &now, &changed).is_err());
        changed.golden_baseline_version = PIPELINE_VERSION - 1;
        assert!(check_capture(Mode::Lexical, &now, &changed).is_err());
        changed.golden_baseline_version = PIPELINE_VERSION + 1;
        check_capture(Mode::Lexical, &now, &changed)?;
    }
    Ok(())
}
