//! The ranking of a run: the one that ships, with the knobs that the run
//! changes (SPEC-0003-R42), and the knobs in which two rankings differ (R43).

use crate::{Failure, Result};
use seeky_engine::{RANKING_CONFIG_VERSION, RankingConfig};
use seeky_eval::KnobValues;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The value of each knob, by its path (`rerank.documents`). A list is one knob.
pub type Knobs = BTreeMap<String, Value>;

/// No search reaches this time limit of the reranker: one hour.
pub const NO_TIME_LIMIT_MS: u64 = 3_600_000;
const TIME_LIMIT: [&str; 2] = ["rerank", "latency_budget_ms"];

/// Lay the `ranking` section of a run configuration over the ranking that
/// ships. The engine checks the ranges when it takes the result.
///
/// # Errors
///
/// A usage error for the version of another build, one that names a knob that
/// does not exist or that does not take its value, and one for a section that
/// reranks and does not say how long the reranker may take.
pub fn over_shipped(section: &Value) -> Result<RankingConfig> {
    if !section.is_object() {
        return Err(Failure::usage(
            "--config ranking must be a JSON object or a path to one",
        ));
    }
    if section
        .get("version")
        .is_some_and(|version| *version != json!(RANKING_CONFIG_VERSION))
    {
        return Err(Failure::usage(format!(
            "--config ranking version must be {RANKING_CONFIG_VERSION}"
        )));
    }
    let mut ranking = RankingConfig::default();
    let mut whole = document(&ranking);
    for (path, value) in leaves(section) {
        let knob = path
            .iter()
            .try_fold(&mut whole, |group, name| group.get_mut(*name))
            .filter(|knob| !knob.is_object())
            .ok_or_else(|| {
                Failure::usage(format!(
                    "--config ranking: `{}` is not a knob of the ranking",
                    path.join(".")
                ))
            })?;
        *knob = value.clone();
        ranking = serde_json::from_value(whole.clone()).map_err(|error| {
            Failure::usage(format!("--config ranking: `{}`: {error}", path.join(".")))
        })?;
    }
    if ranking.rerank.enabled && !leaves(section).iter().any(|(path, _)| *path == TIME_LIMIT) {
        return Err(Failure::usage(format!(
            "--config ranking: with `rerank.enabled`, name `rerank.latency_budget_ms` too. \
             `null` is the time limit of the application: with it, how busy the computer is \
             decides which searches are reranked. A run that compares orders needs one that no \
             search reaches, for example {NO_TIME_LIMIT_MS}"
        )));
    }
    Ok(ranking)
}

/// The ranking that the saved settings of an index ask for, in a run that
/// compares orders. The limit of the application would let the load of the
/// computer decide which searches are reranked.
#[must_use]
pub fn without_time_limit(mut ranking: RankingConfig) -> RankingConfig {
    if ranking.rerank.enabled {
        ranking.rerank.latency_budget_ms = Some(NO_TIME_LIMIT_MS);
    }
    ranking
}

/// `ranking` as a JSON document with every knob.
#[must_use]
pub fn document(ranking: &RankingConfig) -> Value {
    json!(ranking)
}

/// The knobs of a ranking document that differ from the ranking that ships.
#[must_use]
pub fn changed(document: &Value) -> Knobs {
    differences(&self::document(&RankingConfig::default()), document)
        .into_iter()
        .map(|(knob, values)| (knob, values.candidate))
        .collect()
}

/// The knobs that differ between two ranking documents.
#[must_use]
pub fn differences(baseline: &Value, candidate: &Value) -> BTreeMap<String, KnobValues> {
    let (baseline, candidate) = (knobs(baseline), knobs(candidate));
    let value = |knobs: &Knobs, knob: &str| knobs.get(knob).cloned().unwrap_or_default();
    baseline
        .keys()
        .chain(candidate.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|knob| {
            let values = KnobValues {
                baseline: value(&baseline, knob),
                candidate: value(&candidate, knob),
            };
            (knob.clone(), values)
        })
        .filter(|(_, values)| values.baseline != values.candidate)
        .collect()
}

fn knobs(document: &Value) -> Knobs {
    leaves(document)
        .into_iter()
        .map(|(path, value)| (path.join("."), value.clone()))
        .collect()
}

/// Every value of `document` that is not a group, with the names that lead to
/// it. A group without members counts as a value, so that a misspelled one is
/// not passed over.
fn leaves(document: &Value) -> Vec<(Vec<&str>, &Value)> {
    fn walk<'a>(group: &'a Value, path: &[&'a str], found: &mut Vec<(Vec<&'a str>, &'a Value)>) {
        for (name, value) in group.as_object().into_iter().flatten() {
            let path = [path, &[name.as_str()]].concat();
            if value.as_object().is_some_and(|group| !group.is_empty()) {
                walk(value, &path, found);
            } else {
                found.push((path, value));
            }
        }
    }
    let mut found = Vec::new();
    walk(document, &[], &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0003-R42
    #[test]
    fn a_ranking_section_changes_only_what_it_names() {
        let shipped = RankingConfig::default();
        assert_eq!(over_shipped(&json!({})).expect("nothing named"), shipped);

        let section = json!({
            "version": RANKING_CONFIG_VERSION,
            "candidate": {"lexical": 30},
            "query": {
                "date_locales": ["en"],
                "class_rules": {"navigational_max_phrase_terms": 2},
            },
        });
        let ranking = over_shipped(&section).expect("known knobs");
        let mut expected = shipped;
        expected.candidate.lexical = 30;
        expected.query.class_rules.navigational_max_phrase_terms = 2;
        expected.query.date_locales.remove(0);
        assert_eq!(ranking, expected);
        assert_eq!(
            json!(changed(&document(&ranking))),
            json!({
                "candidate.lexical": 30,
                "query.class_rules.navigational_max_phrase_terms": 2,
                "query.date_locales": ["en"],
            })
        );
    }

    // SPEC-0003-R42
    #[test]
    fn a_ranking_that_reranks_names_its_time_limit() {
        let failure = over_shipped(&json!({"rerank": {"enabled": true}})).expect_err("no limit");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("`rerank.latency_budget_ms`"),
            "{}",
            failure.message
        );

        for limit in [json!(null), json!(NO_TIME_LIMIT_MS)] {
            let section = json!({"rerank": {"enabled": true, "latency_budget_ms": limit}});
            let ranking = over_shipped(&section).expect("a named limit");
            assert_eq!(json!(ranking.rerank.latency_budget_ms), limit);
        }
        over_shipped(&json!({"rerank": {"enabled": false}})).expect("nothing is reranked");
    }

    // SPEC-0003-R42
    #[test]
    fn the_name_that_the_reranker_reads_is_a_knob() {
        let ranking = over_shipped(&json!({"rerank": {"with_name": true}})).expect("a knob");
        assert!(ranking.rerank.with_name);
        assert_eq!(
            json!(changed(&document(&ranking))),
            json!({"rerank.with_name": true})
        );
    }

    // SPEC-0010-R93
    #[test]
    fn an_old_ranking_config_is_refused_by_name() {
        let failure = over_shipped(&json!({"version": 4})).expect_err("an old document");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("ranking version must be 5"),
            "{}",
            failure.message
        );
        let ranking = over_shipped(&json!({"version": 5, "score": {"saturation": 0.5}}))
            .expect("the score is a section of the ranking");
        assert_eq!(ranking.score.saturation, 0.5);
        // The knobs of the order that the score replaced, those of MMR, of the
        // length corrections, and of the passage limit (ADR-0118), and one that
        // never was.
        for (section, knob) in [
            (json!({"fusion": {"k": 30}}), "`fusion.k`"),
            (json!({"score": {"enabled": true}}), "`score.enabled`"),
            (
                json!({"document": {"enabled": false}}),
                "`document.enabled`",
            ),
            (
                json!({"query": {"identifier_context": "required"}}),
                "`query.identifier_context`",
            ),
            (
                json!({"diversity": {"enabled": false}}),
                "`diversity.enabled`",
            ),
            (json!({"diversity": {"lambda": 0.8}}), "`diversity.lambda`"),
            (
                json!({"diversity": {"min_rel_ratio": 0.25}}),
                "`diversity.min_rel_ratio`",
            ),
            (
                json!({"diversity": {"fallback_similarity": "none"}}),
                "`diversity.fallback_similarity`",
            ),
            (
                json!({"length": {"dense_min_tokens": 16}}),
                "`length.dense_min_tokens`",
            ),
            (json!({"length": {"buckets": []}}), "`length.buckets`"),
            (
                json!({"diversity": {"passages_per_document": 3}}),
                "`diversity.passages_per_document`",
            ),
            (json!({"diversity": {}}), "`diversity`"),
            (json!({"score": {"weight": 1}}), "`score.weight`"),
        ] {
            let failure = over_shipped(&section).expect_err("no knob");
            assert_eq!(failure.code, 2);
            assert!(failure.message.contains(knob), "{}", failure.message);
        }
    }

    // SPEC-0003-R42
    #[test]
    fn an_unknown_ranking_knob_is_refused_by_name() {
        for (section, knob) in [
            (json!({"candidate": {"kk": 30}}), "`candidate.kk`"),
            (json!({"candidate.lexical": 30}), "`candidate.lexical`"),
            (json!({"candidat": {}}), "`candidat`"),
            (json!({"candidate": 30}), "`candidate`"),
            (
                json!({"candidate": {"lexical": {"value": 30}}}),
                "`candidate.lexical.value`",
            ),
            (
                json!({"candidate": {"lexical": "30"}}),
                "`candidate.lexical`",
            ),
            (
                json!({"candidate": {"dense": 10, "lexical": -1}}),
                "`candidate.lexical`",
            ),
        ] {
            let failure = over_shipped(&section).expect_err("not a knob");
            assert_eq!(failure.code, 2);
            assert!(failure.message.contains(knob), "{}", failure.message);
        }
    }
}
