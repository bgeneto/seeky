//! Conformance suite for the WP-2.9 vector challengers (SPEC-0006-R21, R22,
//! R24).
//!
//! `backend_conformance::*` runs the SPEC-0006 contract over the as-built
//! backend; this file runs the same contract over every configuration of the
//! flat challenger, so an adoption cannot pass a test the default does not.
//! The tests are hardware-free, use no network, and write only into a
//! per-test temporary directory.
#![cfg(feature = "vector-challenger")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    ChangeSeq, FileId, FileSet, IndexError, IndexKind, Metric, Modality, PassageId, QueryVector,
    Scored, UnitFilter, UnitRef, VectorChange, VectorIndex, VectorIndexWriter, VectorSpace,
};
use seeky_store::{
    FlatConfig, FlatVectorIndex, FlatVectorWriter, Precision, Rescore, VectorRow,
    matryoshka_truncate,
};

/// Every challenger configuration the bake-off compares.
const CONFIGS: [FlatConfig; 5] = [
    FlatConfig::exact(),
    FlatConfig::int8_rescored(),
    FlatConfig::int8(),
    FlatConfig::binary_rescored(),
    FlatConfig::binary(),
];

fn space(dimension: u32, config: FlatConfig) -> VectorSpace {
    VectorSpace {
        space_key: "space-vector-bakeoff".to_string(),
        parity_group: "pg-vector-bakeoff".to_string(),
        modality: Modality::Text,
        dimension,
        encoding: config.encoding().to_string(),
        metric: Metric::Dot,
    }
}

/// Deterministic pseudo-random unit vectors: fixed xorshift, no dependency.
fn unit_rows(count: i64, dimension: u32) -> Vec<VectorRow> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f32 / (1_u64 << 53) as f32 * 2.0 - 1.0
    };
    (1..=count)
        .map(|unit| {
            let mut values: Vec<f32> = (0..dimension).map(|_| next()).collect();
            let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
            for value in &mut values {
                *value /= norm;
            }
            VectorRow {
                unit: UnitRef::Passage(PassageId(unit)),
                file: Some(FileId(unit)),
                values,
            }
        })
        .collect()
}

fn build(config: FlatConfig, count: i64, dimension: u32) -> FlatVectorIndex {
    FlatVectorIndex::build(
        space(dimension, config),
        unit_rows(count, dimension),
        config,
    )
    .expect("build")
}

fn query<'a>(space: &'a VectorSpace, values: &'a [f32]) -> QueryVector<'a> {
    QueryVector {
        space_key: space.space_key.as_str(),
        values,
    }
}

/// R21 invariants for any backend.
fn assert_contract(hits: &[Scored<UnitRef>], limit: usize) {
    assert!(hits.len() <= limit, "more than {limit} hits: {hits:?}");
    for hit in hits {
        assert!(hit.score.is_finite(), "non-finite score: {hits:?}");
    }
    for pair in hits.windows(2) {
        let order = pair[1]
            .score
            .total_cmp(&pair[0].score)
            .then_with(|| pair[0].unit.cmp(&pair[1].unit));
        assert!(
            order != std::cmp::Ordering::Greater,
            "not sorted by score desc then unit asc: {hits:?}"
        );
    }
}

#[test]
fn every_configuration_obeys_r21() {
    // SPEC-0006-R21 for every challenger configuration.
    let query_values = vec![0.3_f32; 32];
    for config in CONFIGS {
        let index = build(config, 50, 32);
        let label = format!("{config:?}");
        let hits = index
            .search(&query(index.space(), &query_values), UnitFilter::All, 7)
            .expect("search");
        assert_contract(&hits, 7);
        assert_eq!(hits.len(), 7, "{label}");
        assert_eq!(
            hits,
            index
                .search(&query(index.space(), &query_values), UnitFilter::All, 7)
                .expect("search"),
            "{label} is deterministic"
        );
        assert!(
            index
                .search(&query(index.space(), &query_values), UnitFilter::All, 0)
                .expect("search")
                .is_empty(),
            "{label} honours a zero limit"
        );
        assert_eq!(
            index
                .search(&query(index.space(), &query_values), UnitFilter::All, 500)
                .expect("search")
                .len(),
            50,
            "{label} never returns more units than it holds"
        );
        assert_eq!(index.descriptor().kind, IndexKind::Vector);
        assert_eq!(index.space().dimension, 32);
        assert!(index.descriptor().supports_pushdown, "{label}");
    }
}

#[test]
fn every_configuration_pushes_the_file_filter_down() {
    // SPEC-0006-R22: the top `limit` among the allowed units, at deeper
    // unfiltered ranks than the limit itself.
    let query_values = vec![0.2_f32; 32];
    for config in CONFIGS {
        let index = build(config, 60, 32);
        let label = format!("{config:?}");
        let all = index
            .search(&query(index.space(), &query_values), UnitFilter::All, 60)
            .expect("search");
        let allowed = FileSet::new(vec![all[40].unit_file(), all[41].unit_file()]);
        let pushed = index
            .search(
                &query(index.space(), &query_values),
                UnitFilter::Files(&allowed),
                2,
            )
            .expect("search");
        assert_eq!(pushed.len(), 2, "{label}");
        assert_eq!(pushed[0], all[40], "{label}: push-down, not post-filter");
        assert_eq!(pushed[1], all[41], "{label}");
        // An empty allowed set is no work, not an error.
        assert!(
            index
                .search(
                    &query(index.space(), &query_values),
                    UnitFilter::Files(&FileSet::new(Vec::new())),
                    2
                )
                .expect("search")
                .is_empty(),
            "{label}"
        );
    }
}

#[test]
fn every_configuration_rejects_a_bad_query_and_changes_nothing() {
    // SPEC-0006-R24 for every challenger configuration.
    for config in CONFIGS {
        let index = build(config, 8, 16);
        let label = format!("{config:?}");
        let short = [1.0_f32; 15];
        assert!(
            matches!(
                index
                    .search(&query(index.space(), &short), UnitFilter::All, 3)
                    .expect_err("reject"),
                IndexError::DimensionMismatch {
                    expected: 16,
                    got: 15
                }
            ),
            "{label}"
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut values = [0.5_f32; 16];
            values[3] = bad;
            assert!(
                matches!(
                    index
                        .search(&query(index.space(), &values), UnitFilter::All, 3)
                        .expect_err("reject"),
                    IndexError::NonFiniteVector
                ),
                "{label}"
            );
        }
        let values = [0.5_f32; 16];
        assert!(
            matches!(
                index
                    .search(
                        &QueryVector {
                            space_key: "another-space",
                            values: &values
                        },
                        UnitFilter::All,
                        3
                    )
                    .expect_err("reject"),
                IndexError::SpaceMismatch
            ),
            "{label}"
        );
        // Nothing changed: a valid query still serves.
        assert_eq!(
            index
                .search(&query(index.space(), &values), UnitFilter::All, 3)
                .expect("search")
                .len(),
            3,
            "{label}"
        );
    }
}

#[test]
fn rescoring_reproduces_the_exact_ranking() {
    // Q5 in miniature: an int8 first pass narrows the exact top 20 at the
    // default probe, so rescoring restores the exact order. A binary first pass
    // needs a wider probe: at 4x it loses two of the twenty, at 16x it does not.
    let query_values: Vec<f32> = (0..48).map(|axis| (axis as f32 * 0.17).sin()).collect();
    let exact = build(FlatConfig::exact(), 250, 48);
    let reference: Vec<UnitRef> = exact
        .search(&query(exact.space(), &query_values), UnitFilter::All, 20)
        .expect("exact")
        .into_iter()
        .map(|hit| hit.unit)
        .collect();
    let ranking = |config: FlatConfig| -> Vec<UnitRef> {
        let index = build(config, 250, 48);
        index
            .search(&query(index.space(), &query_values), UnitFilter::All, 20)
            .expect("search")
            .into_iter()
            .map(|hit| hit.unit)
            .collect()
    };
    assert_eq!(
        reference,
        ranking(FlatConfig::int8_rescored()),
        "int8 with rescoring must match the exact ranking"
    );
    assert_eq!(
        reference,
        ranking(FlatConfig::binary_rescored().with_probe(16)),
        "binary with rescoring needs the wider probe to match"
    );
    let narrow = ranking(FlatConfig::binary_rescored());
    let overlap = narrow
        .iter()
        .filter(|unit| reference.contains(unit))
        .count();
    assert!(
        overlap >= 18,
        "binary at the default probe keeps {overlap}/20 of the exact top 20"
    );
}

#[test]
fn codes_only_keeps_most_of_the_exact_neighbourhood() {
    // The measured shape of a codes-only variant: it may lose near-ties but
    // keeps the bulk of the exact top 10. The report prices the loss; this test
    // only pins that it does not collapse.
    let query_values: Vec<f32> = (0..64).map(|axis| (axis as f32 * 0.29).cos()).collect();
    let exact = build(FlatConfig::exact(), 200, 64);
    let reference: Vec<UnitRef> = exact
        .search(&query(exact.space(), &query_values), UnitFilter::All, 10)
        .expect("exact")
        .into_iter()
        .map(|hit| hit.unit)
        .collect();
    for config in [FlatConfig::int8(), FlatConfig::binary()] {
        let index = build(config, 200, 64);
        let hits: Vec<UnitRef> = index
            .search(&query(index.space(), &query_values), UnitFilter::All, 10)
            .expect("search")
            .into_iter()
            .map(|hit| hit.unit)
            .collect();
        let overlap = hits.iter().filter(|unit| reference.contains(unit)).count();
        // The int8 first pass keeps the neighbourhood; the 1-bit sign pass is
        // weaker at 64 dimensions and is only priced with rescoring.
        let floor = if config.precision == seeky_store::Precision::Int8 {
            8
        } else {
            5
        };
        assert!(overlap >= floor, "{config:?}: recall@10 {overlap}/10");
    }
}

#[test]
fn save_and_open_round_trip_every_configuration() {
    for config in CONFIGS {
        let directory = tempfile::tempdir().expect("tempdir");
        let index = build(config, 20, 24);
        let bytes = index.save(directory.path()).expect("save");
        assert!(bytes > 0, "{config:?} wrote nothing");
        let reopened =
            FlatVectorIndex::open(index.space().clone(), directory.path()).expect("open");
        assert_eq!(reopened.live_rows(), 20, "{config:?}");
        assert_eq!(reopened.bytes_per_dimension(), config.bytes_per_dimension());
        let query_values = vec![0.4_f32; 24];
        assert_eq!(
            index
                .search(&query(index.space(), &query_values), UnitFilter::All, 5)
                .expect("search"),
            reopened
                .search(&query(reopened.space(), &query_values), UnitFilter::All, 5)
                .expect("search"),
            "{config:?}"
        );
    }
}

#[test]
fn the_writer_round_trip_reaches_the_index() {
    // The writer side of the trait: apply, commit, and the committed state is
    // what the next search sees (SPEC-0006 section 4.4, R17 shape).
    for config in [FlatConfig::exact(), FlatConfig::int8_rescored()] {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut writer = FlatVectorWriter::new(
            space(8, config),
            config,
            Some(directory.path().to_path_buf()),
        )
        .expect("writer");
        let values: Vec<f32> = (0..8).map(|axis| (axis as f32 + 1.0) / 10.0).collect();
        VectorIndexWriter::apply(
            &mut writer,
            &[VectorChange::Upsert {
                unit: UnitRef::Passage(PassageId(7)),
                file: seeky_core::FileId(1),
                space_key: "space-vector-bakeoff",
                parity_group: "pg-vector-bakeoff",
                values: &values,
            }],
        )
        .expect("apply");
        VectorIndexWriter::commit(&mut writer, ChangeSeq(9)).expect("commit");
        assert_eq!(writer.applied_through(), ChangeSeq(9));
        let hits = writer
            .index()
            .search(&query(&space(8, config), &values), UnitFilter::All, 3)
            .expect("search");
        assert_eq!(hits.len(), 1, "{config:?}");
        assert_eq!(hits[0].unit, UnitRef::Passage(PassageId(7)));
        // The writer has no unit -> file map (VectorChange carries no file), so
        // it declares no push-down and refuses a filtered query instead of
        // pretending there is no match.
        assert!(!writer.index().descriptor().supports_pushdown);
        assert!(matches!(
            writer.index().search(
                &query(&space(8, config), &values),
                UnitFilter::Files(&FileSet::new(vec![FileId(7)])),
                3
            ),
            Err(IndexError::Unavailable {
                kind: IndexKind::Vector
            })
        ));
        // The committed component reopens.
        let reopened = FlatVectorIndex::open(space(8, config), directory.path()).expect("open");
        assert_eq!(reopened.live_rows(), 1);
    }
}

#[test]
fn a_matryoshka_component_uses_its_truncated_dimension() {
    // Truncation is a different space: the component validates the truncated
    // length, not the model's.
    let config = FlatConfig::int8();
    let full = space(64, config);
    let truncated_space = seeky_store::matryoshka_space(&full, 32, config);
    assert_eq!(truncated_space.dimension, 32);
    assert_ne!(truncated_space.space_key, full.space_key);
    let rows: Vec<VectorRow> = unit_rows(10, 64)
        .into_iter()
        .map(|row| VectorRow {
            unit: row.unit,
            file: row.file,
            values: matryoshka_truncate(&row.values, 32).expect("truncate"),
        })
        .collect();
    let index = FlatVectorIndex::build(truncated_space.clone(), rows, config).expect("build");
    let values = vec![0.1_f32; 64];
    assert!(matches!(
        index
            .search(&query(&truncated_space, &values), UnitFilter::All, 3)
            .expect_err("reject"),
        IndexError::DimensionMismatch {
            expected: 32,
            got: 64
        }
    ));
    let truncated = matryoshka_truncate(&values, 32).expect("truncate");
    assert_eq!(
        index
            .search(&query(&truncated_space, &truncated), UnitFilter::All, 3)
            .expect("search")
            .len(),
        3
    );
}

#[test]
fn the_component_encoding_must_match_the_space() {
    // The recorded encoding is the component's, so a mismatch is refused rather
    // than silently reinterpreted (SPEC-0006-R24, section 4.3).
    for config in CONFIGS
        .iter()
        .filter(|config| config.precision != Precision::F32)
    {
        let mismatched = VectorSpace {
            space_key: "space-vector-bakeoff".to_string(),
            parity_group: "pg-vector-bakeoff".to_string(),
            modality: Modality::Text,
            dimension: 8,
            encoding: "f32le".to_string(),
            metric: Metric::Dot,
        };
        assert!(matches!(
            FlatVectorIndex::build(mismatched, unit_rows(4, 8), *config),
            Err(IndexError::SpaceMismatch)
        ));
    }
}

#[test]
fn a_declared_rescore_is_what_the_configuration_says() {
    assert_eq!(FlatConfig::int8_rescored().rescore, Rescore::F32);
    assert_eq!(FlatConfig::int8().rescore, Rescore::None);
    assert_eq!(FlatConfig::binary_rescored().precision, Precision::Binary);
}

/// The file an all-files query puts at `rank`.
trait UnitFile {
    fn unit_file(&self) -> FileId;
}

impl UnitFile for Scored<UnitRef> {
    fn unit_file(&self) -> FileId {
        match self.unit {
            UnitRef::Passage(id) => FileId(id.0),
            UnitRef::Visual(id) => FileId(id.0),
        }
    }
}

/// The same contract over the USearch HNSW graph (WP-2.9). The graph is
/// approximate, so the push-down test asserts what a filtered search promises
/// (only allowed units, up to the limit) rather than an exact global order.
#[cfg(feature = "vector-challenger-usearch")]
mod usearch_conformance {
    use super::*;
    use seeky_store::{UsearchConfig, UsearchScalar, UsearchVectorIndex, UsearchVectorWriter};

    fn space(dimension: u32, scalar: UsearchScalar) -> VectorSpace {
        VectorSpace {
            space_key: "space-vector-bakeoff".to_string(),
            parity_group: "pg-vector-bakeoff".to_string(),
            modality: Modality::Text,
            dimension,
            encoding: scalar.encoding().to_string(),
            metric: Metric::Dot,
        }
    }

    fn build(scalar: UsearchScalar, count: i64, dimension: u32) -> UsearchVectorIndex {
        UsearchVectorIndex::build(
            space(dimension, scalar),
            &unit_rows(count, dimension),
            match scalar {
                UsearchScalar::F32 => UsearchConfig::f32(),
                UsearchScalar::I8 => UsearchConfig::i8(),
            },
        )
        .expect("build")
    }

    #[test]
    fn every_scalar_obeys_r21() {
        // SPEC-0006-R21 for the f32 and i8 graph.
        let query_values = vec![0.25_f32; 16];
        for scalar in [UsearchScalar::F32, UsearchScalar::I8] {
            let index = build(scalar, 40, 16);
            let label = format!("{scalar:?}");
            assert_eq!(index.units(), 40, "{label}");
            let hits = index
                .search(&query(index.space(), &query_values), UnitFilter::All, 5)
                .expect("search");
            assert_contract(&hits, 5);
            assert_eq!(hits.len(), 5, "{label}");
            assert_eq!(
                hits,
                index
                    .search(&query(index.space(), &query_values), UnitFilter::All, 5)
                    .expect("search"),
                "{label} is deterministic"
            );
            assert!(
                index
                    .search(&query(index.space(), &query_values), UnitFilter::All, 0)
                    .expect("search")
                    .is_empty(),
                "{label}"
            );
        }
    }

    #[test]
    fn every_scalar_pushes_the_file_filter_down() {
        // SPEC-0006-R22 as a predicate on the traversal: only allowed units.
        let query_values = vec![0.2_f32; 16];
        for scalar in [UsearchScalar::F32, UsearchScalar::I8] {
            let index = build(scalar, 40, 16);
            let allowed = FileSet::new(vec![FileId(3), FileId(7)]);
            let hits = index
                .search(
                    &query(index.space(), &query_values),
                    UnitFilter::Files(&allowed),
                    5,
                )
                .expect("search");
            assert!(!hits.is_empty(), "{scalar:?} found an allowed unit");
            assert!(
                hits.iter().all(|hit| {
                    hit.unit == UnitRef::Passage(PassageId(3))
                        || hit.unit == UnitRef::Passage(PassageId(7))
                }),
                "{scalar:?}: {hits:?}"
            );
            assert!(
                index
                    .search(
                        &query(index.space(), &query_values),
                        UnitFilter::Files(&FileSet::new(Vec::new())),
                        5
                    )
                    .expect("search")
                    .is_empty(),
                "{scalar:?}"
            );
        }
    }

    #[test]
    fn every_scalar_rejects_a_bad_query() {
        // SPEC-0006-R24 for every scalar variant.
        for scalar in [UsearchScalar::F32, UsearchScalar::I8] {
            let index = build(scalar, 8, 12);
            let short = [1.0_f32; 11];
            assert!(matches!(
                index
                    .search(&query(index.space(), &short), UnitFilter::All, 2)
                    .expect_err("reject"),
                IndexError::DimensionMismatch {
                    expected: 12,
                    got: 11
                }
            ));
            let mut values = [0.5_f32; 12];
            values[0] = f32::NAN;
            assert!(matches!(
                index
                    .search(&query(index.space(), &values), UnitFilter::All, 2)
                    .expect_err("reject"),
                IndexError::NonFiniteVector
            ));
            let values = [0.5_f32; 12];
            assert!(matches!(
                index
                    .search(
                        &QueryVector {
                            space_key: "another-space",
                            values: &values
                        },
                        UnitFilter::All,
                        2
                    )
                    .expect_err("reject"),
                IndexError::SpaceMismatch
            ));
        }
    }

    #[test]
    fn the_saved_graph_reopens_as_a_view() {
        let directory = tempfile::tempdir().expect("tempdir");
        let index = build(UsearchScalar::I8, 24, 16);
        let bytes = index.save(directory.path()).expect("save");
        assert!(bytes > 0);
        let reopened = UsearchVectorIndex::open_view(
            index.space().clone(),
            directory.path(),
            UsearchConfig::i8(),
            index.file_map(),
            index.unit_map(),
            index.scale(),
        )
        .expect("view");
        assert_eq!(reopened.units(), 24);
        assert_eq!(reopened.descriptor().backend, "usearch-hnsw-i8");
        let query_values = vec![0.3_f32; 16];
        assert_eq!(
            index
                .search(&query(index.space(), &query_values), UnitFilter::All, 4)
                .expect("search"),
            reopened
                .search(&query(reopened.space(), &query_values), UnitFilter::All, 4)
                .expect("search")
        );
    }

    #[test]
    fn the_writer_updates_the_graph_in_place() {
        let mut writer =
            UsearchVectorWriter::new(space(8, UsearchScalar::F32), UsearchConfig::f32(), None)
                .expect("writer");
        let values = [0.5_f32; 8];
        VectorIndexWriter::apply(
            &mut writer,
            &[VectorChange::Upsert {
                unit: UnitRef::Passage(PassageId(41)),
                file: seeky_core::FileId(1),
                space_key: "space-vector-bakeoff",
                parity_group: "pg-vector-bakeoff",
                values: &values,
            }],
        )
        .expect("apply");
        VectorIndexWriter::commit(&mut writer, ChangeSeq(3)).expect("commit");
        assert_eq!(writer.applied_through(), ChangeSeq(3));
        assert_eq!(writer.index().units(), 1);
        assert_eq!(
            writer
                .index()
                .search(
                    &query(&space(8, UsearchScalar::F32), &values),
                    UnitFilter::All,
                    3
                )
                .expect("search")
                .len(),
            1
        );
        VectorIndexWriter::apply(
            &mut writer,
            &[VectorChange::Delete {
                unit: UnitRef::Passage(PassageId(41)),
            }],
        )
        .expect("apply");
        VectorIndexWriter::commit(&mut writer, ChangeSeq(4)).expect("commit");
        assert_eq!(writer.index().units(), 0);
    }
}
