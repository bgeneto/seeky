//! One comparison over several judgment sets, where a question counts once
//! (SPEC-0003-R44, ADR-0105).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use crate::dataset::QueryKind;
use crate::error::{EvalError, Result};
use crate::metrics::EvaluationResult;
use crate::stats::{
    Comparison, Draws, QuestionRows, StatsOptions, adjust_family, compare_questions, question_rows,
    validate_compatible, validate_options,
};

/// The results of two systems over one judgment set.
#[derive(Clone, Copy, Debug)]
pub struct SetPair<'a> {
    /// The judgment set.
    pub judgment_set_id: &'a str,
    /// The sets that it replaces, the newest first.
    pub supersedes: &'a [String],
    /// Result of the first system.
    pub baseline: &'a EvaluationResult,
    /// Result of the second system.
    pub candidate: &'a EvaluationResult,
}

impl SetPair<'_> {
    /// The oldest set of the line. The sets of one line share their questions,
    /// and two sets of different lines share none, even with equal IDs.
    fn line(&self) -> &str {
        self.supersedes
            .last()
            .map_or(self.judgment_set_id, String::as_str)
    }

    fn replaces(&self, other: &Self) -> bool {
        self.supersedes.iter().any(|id| id == other.judgment_set_id)
    }
}

/// Several sets read as one.
#[derive(Clone, Debug)]
pub struct JoinedComparison {
    /// The comparison over the distinct questions.
    pub comparison: Comparison,
    /// How many questions of each pair count, in the order of the pairs. The
    /// others count in a newer set.
    pub counted: Vec<usize>,
    /// The number of distinct questions of each kind.
    pub kinds: BTreeMap<QueryKind, usize>,
}

/// Compare two systems over several judgment sets. A question that is in more
/// than one set counts once, with its values in the newest set that holds it.
pub fn compare_sets(
    pairs: &[SetPair<'_>],
    options: &StatsOptions,
    baseline_name: &str,
    candidate_name: &str,
) -> Result<JoinedComparison> {
    validate_options(options)?;
    let mut newest: BTreeMap<String, (usize, QuestionRows<'_>)> = BTreeMap::new();
    for (index, pair) in pairs.iter().enumerate() {
        validate_compatible(pair.baseline, &[(candidate_name, pair.candidate)])?;
        for rows in question_rows(pair.baseline, pair.candidate)? {
            let question = format!("{}/{}", pair.line(), rows.question);
            match newest.entry(question.clone()) {
                Entry::Vacant(place) => {
                    place.insert((index, QuestionRows { question, ..rows }));
                }
                Entry::Occupied(mut place) => {
                    let held = &pairs[place.get().0];
                    if pair.replaces(held) {
                        place.insert((index, QuestionRows { question, ..rows }));
                    } else if !held.replaces(pair) {
                        return Err(EvalError::data(
                            "STATS_INPUT_MISMATCH",
                            "compare",
                            format!(
                                "the question {question} is in {} and in {}, and neither set \
                                 replaces the other",
                                held.judgment_set_id, pair.judgment_set_id
                            ),
                        ));
                    }
                }
            }
        }
    }
    let draws = Draws::of(newest.keys(), options);
    let mut counted = vec![0; pairs.len()];
    let mut kinds = BTreeMap::new();
    let mut questions = Vec::with_capacity(newest.len());
    for (index, rows) in newest.into_values() {
        counted[index] += 1;
        if let Some(kind) = rows.context.kind {
            *kinds.entry(kind).or_default() += 1;
        }
        questions.push(rows);
    }
    let mut comparison = compare_questions(
        &questions,
        None,
        &draws,
        options,
        baseline_name,
        candidate_name,
    )?;
    adjust_family(std::slice::from_mut(&mut comparison))?;
    Ok(JoinedComparison {
        comparison,
        counted,
        kinds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{EvaluationConfiguration, LanguageSlice, QueryCategory, Split};
    use crate::metrics::QueryContext;
    use crate::stats::compare;

    /// A result where each question has one value of nDCG@10.
    fn result(set: &str, values: &[(&str, f64)]) -> EvaluationResult {
        EvaluationResult {
            dataset_fingerprint: set.to_owned(),
            query_set_sha256: set.to_owned(),
            split: Split::Dev,
            configuration: EvaluationConfiguration::Default,
            per_query: values
                .iter()
                .map(|(id, value)| {
                    let rows = BTreeMap::from([("ndcg_10".to_owned(), *value)]);
                    ((*id).to_owned(), rows)
                })
                .collect(),
            query_contexts: values
                .iter()
                .map(|(id, _)| {
                    let context = QueryContext {
                        category: QueryCategory::KnownItem,
                        language_slice: LanguageSlice::Pt,
                        configuration: EvaluationConfiguration::Default,
                        kind: id.contains("title").then_some(QueryKind::Title),
                    };
                    ((*id).to_owned(), context)
                })
                .collect(),
            macro_metrics: BTreeMap::new(),
            category_metrics: BTreeMap::new(),
            language_metrics: BTreeMap::new(),
            kind_metrics: BTreeMap::new(),
            weighted_primary: None,
            queries_without_positive: 0,
            unavailable_metrics: std::collections::BTreeSet::new(),
        }
    }

    /// One judgment set: its name, the sets that it replaces, and the values of
    /// both systems for each question.
    struct Set {
        name: &'static str,
        supersedes: Vec<String>,
        baseline: EvaluationResult,
        candidate: EvaluationResult,
    }

    fn set(name: &'static str, supersedes: &[&str], values: &[(&str, f64, f64)]) -> Set {
        let side = |pick: fn(&(&'static str, f64, f64)) -> f64| {
            let values: Vec<_> = values
                .iter()
                .map(|(id, left, right)| (*id, pick(&("", *left, *right))))
                .collect();
            result(name, &values)
        };
        Set {
            name,
            supersedes: supersedes.iter().map(|id| (*id).to_owned()).collect(),
            baseline: side(|value| value.1),
            candidate: side(|value| value.2),
        }
    }

    fn options() -> StatsOptions {
        StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 500,
            alpha: 0.05,
        }
    }

    fn join(sets: &[&Set]) -> Result<JoinedComparison> {
        let pairs: Vec<_> = sets
            .iter()
            .map(|set| SetPair {
                judgment_set_id: set.name,
                supersedes: &set.supersedes,
                baseline: &set.baseline,
                candidate: &set.candidate,
            })
            .collect();
        compare_sets(&pairs, &options(), "old", "new")
    }

    /// SPEC-0003-R44
    #[test]
    fn a_question_in_two_sets_counts_once() {
        let first = set(
            "v1",
            &[],
            &[("q1", 0.1, 0.3), ("q2-title", 0.2, 0.9), ("q3", 0.6, 0.5)],
        );
        let second = set("v2", &["v1"], &[("q2-title", 0.2, 0.9), ("q3", 0.6, 0.5)]);
        let joined = join(&[&first, &second]).unwrap();
        assert_eq!(joined.comparison.paired_queries, 3);
        assert_eq!(joined.counted, [1, 2]);
        assert_eq!(joined.kinds, BTreeMap::from([(QueryKind::Title, 1)]));
        assert_eq!(joined.comparison.groups[0].questions, 3);

        // The interval and the test draw questions, not rows: the numbers are
        // the ones of a set with each question once.
        let once = set(
            "v1",
            &[],
            &[
                ("v1/q1", 0.1, 0.3),
                ("v1/q2-title", 0.2, 0.9),
                ("v1/q3", 0.6, 0.5),
            ],
        );
        let plain = compare(&once.baseline, &once.candidate, &options()).unwrap();
        let (joined, plain) = (
            &joined.comparison.metrics["ndcg_10"],
            &plain.metrics["ndcg_10"],
        );
        assert!((joined.delta - 0.8 / 3.0).abs() < 1e-12);
        assert_eq!(joined.delta, plain.delta);
        assert_eq!(joined.p_value, plain.p_value);
        assert_eq!(joined.holm_p, plain.holm_p);
        assert_eq!(
            (joined.ci95_low, joined.ci95_high),
            (plain.ci95_low, plain.ci95_high)
        );
    }

    /// SPEC-0003-R44: the values of the newest set, in whatever order the sets
    /// are given, and also when a set between two of them is not there.
    #[test]
    fn the_newest_judgments_of_a_question_count() {
        let first = set("v1", &[], &[("q1", 0.0, 0.1), ("q2", 0.0, 1.0)]);
        let second = set("v2", &["v1"], &[("q1", 0.0, 0.2), ("q2", 0.0, 1.0)]);
        let third = set("v3", &["v2", "v1"], &[("q1", 0.0, 0.4)]);
        for (sets, counted, delta) in [
            (vec![&first, &second, &third], vec![0, 1, 1], 1.4 / 2.0),
            (vec![&third, &second, &first], vec![1, 1, 0], 1.4 / 2.0),
            (vec![&first, &third], vec![1, 1], 1.4 / 2.0),
            (vec![&second, &first], vec![2, 0], 1.2 / 2.0),
        ] {
            let joined = join(&sets).unwrap();
            assert_eq!(joined.counted, counted);
            assert!((joined.comparison.metrics["ndcg_10"].delta - delta).abs() < 1e-12);
        }
    }

    /// SPEC-0003-R44
    #[test]
    fn questions_of_unrelated_datasets_never_merge() {
        let desk = set("desk-v1", &[], &[("1", 0.0, 0.1), ("2", 0.0, 0.1)]);
        let public = set("public-dev", &[], &[("1", 0.0, 0.5), ("2", 0.0, 0.5)]);
        let joined = join(&[&desk, &public]).unwrap();
        assert_eq!(joined.comparison.paired_queries, 4);
        assert_eq!(joined.counted, [2, 2]);
        assert!((joined.comparison.metrics["ndcg_10"].delta - 0.3).abs() < 1e-12);

        // Two sets that replace the same one: nobody can say which is newer.
        let left = set("v2-left", &["v1"], &[("1", 0.0, 0.1)]);
        let right = set("v2-right", &["v1"], &[("1", 0.0, 0.2)]);
        let error = join(&[&left, &right]).unwrap_err();
        assert_eq!(error.code(), "STATS_INPUT_MISMATCH");
        assert!(
            error.to_string().contains("neither set replaces"),
            "{error}"
        );
        // One set twice is a mistake as well.
        assert!(join(&[&desk, &desk]).is_err());
    }

    /// SPEC-0003-R44: the weighted primary is the one of the distinct questions.
    #[test]
    fn the_weighted_primary_of_joined_sets_uses_each_question_once() {
        let slices = [
            LanguageSlice::Pt,
            LanguageSlice::En,
            LanguageSlice::CrossLingual,
            LanguageSlice::Other,
        ];
        let sliced = |mut set: Set| {
            for side in [&mut set.baseline, &mut set.candidate] {
                for (id, context) in &mut side.query_contexts {
                    let number: usize = id[1..].parse().unwrap();
                    context.language_slice = slices[number % 4];
                }
            }
            set
        };
        let rows: Vec<_> = ["q0", "q1", "q2", "q3"].map(|id| (id, 0.0, 0.1)).to_vec();
        let first = sliced(set("v1", &[], &rows));
        let second = sliced(set("v2", &["v1"], &[("q0", 0.0, 0.5)]));
        let joined = join(&[&first, &second]).unwrap();
        let weighted = &joined.comparison.metrics["weighted_primary"];
        assert!((weighted.delta - (0.35 * 0.5 + 0.65 * 0.1)).abs() < 1e-12);
        // A set without one of the slices has none.
        let joined = join(&[&second]).unwrap();
        assert!(!joined.comparison.metrics.contains_key("weighted_primary"));
    }
}
