//! `score-fit` (step S4.8, ADR-0110 decisions 12 and 13): try every setting of a
//! grid on the files of `score-inputs`, and choose the middle one of the good
//! ones. Every order is computed with the functions of the engine.
//!
//! All values are nDCG@10 in points. The mean is the mean of the kinds of
//! question.

use crate::artifact::ArtifactDir;
use crate::corpus::{self, BenchPaths};
use crate::score_inputs::{self, InputLine, InputsMeta};
use crate::{Failure, Result, gate, parse_flags};
use seeky_engine::{RankingConfig, Replay, holds_one_more_word};
use seeky_eval::{
    CommitInfo, Dataset, DatasetInfo, Q2_MAX_LOSS_POINTS, Q2_MIN_QUESTIONS, QuestionNdcg, Split,
    SystemInfo,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The cutoff of the metric of the fit.
const CUTOFF: usize = 10;
/// Settings this near to the best mean are as good as it.
const NEAR_POINTS: f64 = 1.0;
/// The weights of the reranker that are tried (decision 12).
const RERANKER_WEIGHTS: [f64; 4] = [0.1, 0.2, 0.35, 0.5];
/// The grid key of the variant of the full text.
const LIMITS: &str = "limits";
/// Differences below this are the rounding of the sums.
const ROUNDING: f64 = 1e-9;

/// The values of each knob of `score`, and the variants of the full text.
/// A setting is one value of each.
#[derive(Debug, Serialize)]
struct Grid(BTreeMap<String, Vec<Value>>);

impl Grid {
    fn parse(text: &str, start: &RankingConfig) -> Result<Self> {
        let values: BTreeMap<String, Vec<Value>> = serde_json::from_str(text)
            .map_err(|error| Failure::usage(format!("invalid --grid: line {}", error.line())))?;
        let grid = Self(values);
        let limits = grid.0.get(LIMITS);
        if !limits.is_some_and(|values| values.iter().all(Value::is_boolean)) {
            return Err(Failure::usage("--grid needs `limits` with true or false"));
        }
        for (name, values) in &grid.0 {
            if values.is_empty() || name == "enabled" {
                return Err(Failure::usage(format!("--grid: `{name}` has no value")));
            }
            for value in values {
                if name != LIMITS {
                    let mut one = start.clone();
                    set(&mut one, name, value)?;
                    one.validate().map_err(|error| {
                        Failure::usage(format!("--grid: `{name}`: {}", error.field()))
                    })?;
                }
            }
        }
        Ok(grid)
    }

    fn len(&self) -> usize {
        self.0.values().map(Vec::len).product()
    }

    /// The position of each value of the setting `number`, in the order of the
    /// names.
    fn positions(&self, mut number: usize) -> Vec<usize> {
        self.0
            .values()
            .map(|values| {
                let at = number % values.len();
                number /= values.len();
                at
            })
            .collect()
    }

    fn values(&self, number: usize) -> BTreeMap<String, Value> {
        self.0
            .iter()
            .zip(self.positions(number))
            .map(|((name, values), at)| (name.clone(), values[at].clone()))
            .collect()
    }

    /// The ranking of the setting `number`, and whether it has the limits.
    fn setting(&self, number: usize, start: &RankingConfig) -> Result<(RankingConfig, bool)> {
        let mut ranking = start.clone();
        let mut limits = true;
        for (name, value) in self.values(number) {
            if name == LIMITS {
                limits = value == json!(true);
            } else {
                set(&mut ranking, &name, &value)?;
            }
        }
        Ok((ranking, limits))
    }
}

/// Give the knob `score.<name>` the value `value`.
fn set(ranking: &mut RankingConfig, name: &str, value: &Value) -> Result<()> {
    let unknown = || Failure::usage(format!("--grid: `{name}` is not a knob of the score"));
    let mut score = serde_json::to_value(&ranking.score).map_err(|_| unknown())?;
    *score.get_mut(name).ok_or_else(unknown)? = value.clone();
    ranking.score = serde_json::from_value(score).map_err(|_| unknown())?;
    Ok(())
}

/// One question of one variant.
struct Question<'a> {
    replay: Replay<'a>,
    ndcg: QuestionNdcg,
    kind: usize,
    language: usize,
    /// Its nDCG@10 in the baseline record.
    today: f64,
    reranker: &'a [(u32, f64)],
}

/// Names of groups of questions, each once.
#[derive(Default)]
struct Names(Vec<String>);

impl Names {
    fn number(&mut self, name: &str) -> usize {
        self.0
            .iter()
            .position(|one| one == name)
            .unwrap_or_else(|| {
                self.0.push(name.to_string());
                self.0.len() - 1
            })
    }
}

/// The mean of each group over `values`, with its number of questions.
fn means(groups: usize, values: impl Iterator<Item = (usize, f64)>) -> Vec<(usize, f64)> {
    let mut sums = vec![(0_usize, 0.0_f64); groups];
    for (group, value) in values {
        sums[group].0 += 1;
        sums[group].1 += value * 100.0;
    }
    for (count, sum) in &mut sums {
        *sum /= (*count).max(1) as f64;
    }
    sums
}

fn mean_of_kinds(kinds: &[(usize, f64)]) -> f64 {
    let asked: Vec<f64> = kinds
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|&(_, mean)| mean)
        .collect();
    asked.iter().sum::<f64>() / asked.len().max(1) as f64
}

/// The guards of ADR-0110 decision 13 that a setting does not hold, from the
/// means of each kind today and with it.
fn failed_guards(names: &[String], today: &[(usize, f64)], with: &[(usize, f64)]) -> Vec<String> {
    let mut failed = Vec::new();
    for ((name, &(count, before)), &(_, after)) in names.iter().zip(today).zip(with) {
        if count == 0 {
            continue;
        }
        let delta = after - before;
        // Gate Q2 (SPEC-0003-R45).
        if count >= Q2_MIN_QUESTIONS && delta < -Q2_MAX_LOSS_POINTS - ROUNDING {
            failed.push(format!("Q2 {name}"));
        }
        if name == "conceptual" && delta < -2.0 - ROUNDING {
            failed.push(format!("{name} loses more than 2 points"));
        }
        // A question in one language, the file in another. A set without kinds
        // names them by their category.
        if (name == "two_languages" || name == "cross_language") && delta < -ROUNDING {
            failed.push(format!("{name} is below today"));
        }
    }
    failed
}

/// The one in the middle (decision 13). Each setting is the position of each of
/// its values in the grid, and its mean: the median position is taken for each
/// value, and the smallest sum of distances to these, in steps of the grid,
/// wins; then the higher mean, then the first.
fn middle(settings: &[(Vec<usize>, f64)]) -> Option<usize> {
    let width = settings.first()?.0.len();
    let medians: Vec<f64> = (0..width)
        .map(|value| {
            let mut positions: Vec<usize> = settings.iter().map(|(at, _)| at[value]).collect();
            positions.sort_unstable();
            let n = positions.len();
            (positions[(n - 1) / 2] + positions[n / 2]) as f64 / 2.0
        })
        .collect();
    let distance = |positions: &[usize]| -> f64 {
        positions
            .iter()
            .zip(&medians)
            .map(|(&at, median)| (at as f64 - median).abs())
            .sum()
    };
    (0..settings.len()).min_by(|&left, &right| {
        distance(&settings[left].0)
            .total_cmp(&distance(&settings[right].0))
            .then_with(|| settings[right].1.total_cmp(&settings[left].1))
    })
}

/// Fail when, with the settings with which the inputs were made, a replay gives
/// another order than the engine returned.
fn self_check(lines: &[InputLine], made_with: &RankingConfig, limit: usize) -> Result<()> {
    let mut different = Vec::new();
    for line in lines {
        let mut order = Replay::new(&line.input)
            .ok_or_else(|| Failure::report("SCORE_INPUT_INVALID: parts that do not fit"))?
            .order(&made_with.score, None, None)
            .map_err(|error| Failure::report(format!("SCORE_INPUT_INVALID: {error}")))?;
        order.truncate(limit);
        if order != line.order {
            different.push(&line.query);
        }
    }
    match different.first() {
        None => Ok(()),
        Some(first) => Err(Failure::report(format!(
            "SELF_CHECK: {} of {} lists have another order than the engine returned; the first is \
             that of question {first}",
            different.len(),
            lines.len()
        ))),
    }
}

/// The questions of both variants, and what they are grouped by.
struct Questions<'a> {
    /// With the limits of the full text, and without them.
    variants: [Vec<Question<'a>>; 2],
    kinds: Names,
    languages: Names,
}

impl<'a> Questions<'a> {
    fn of(dataset: &Dataset, lines: &'a [InputLine], today: &HashMap<&str, f64>) -> Result<Self> {
        let asked: HashMap<&str, _> = dataset
            .queries()
            .iter()
            .map(|query| (query.id.as_str(), query))
            .collect();
        let mut questions = Self {
            variants: [Vec::new(), Vec::new()],
            kinds: Names::default(),
            languages: Names::default(),
        };
        for line in lines {
            let invalid = |what: &str| {
                Failure::report(format!(
                    "SCORE_INPUT_INVALID: question {}: {what}",
                    line.query
                ))
            };
            let query = asked
                .get(line.query.as_str())
                .ok_or_else(|| invalid("not a question of the set"))?;
            let documents: Vec<&str> = line.documents.iter().map(String::as_str).collect();
            let kind = query
                .kind
                .map_or_else(|| query.category.as_str(), |kind| kind.as_str());
            questions.variants[usize::from(!line.limits)].push(Question {
                replay: Replay::new(&line.input).ok_or_else(|| invalid("parts do not fit"))?,
                ndcg: QuestionNdcg::new(dataset, query, &documents, CUTOFF),
                kind: questions.kinds.number(kind),
                language: questions.languages.number(query.language_slice.as_str()),
                today: *today.get(line.query.as_str()).ok_or_else(|| {
                    Failure::report(
                        "STATS_INPUT_MISMATCH: the baseline has no nDCG@10 of a question",
                    )
                })?,
                reranker: &line.reranker,
            });
        }
        Ok(questions)
    }
}

/// The nDCG@10 of each question of `questions` under one setting.
fn ndcg_of(
    questions: &[&Question<'_>],
    ranking: &RankingConfig,
    usual: Option<f64>,
    weight: Option<f64>,
) -> Result<Vec<f64>> {
    questions
        .iter()
        .map(|question| {
            let reranker = weight.map(|weight| (weight, question.reranker));
            let order = question
                .replay
                .order(&ranking.score, usual, reranker)
                .map_err(|error| Failure::report(format!("SCORE_INPUT_INVALID: {error}")))?;
            Ok(question.ndcg.of(&order))
        })
        .collect()
}

/// One column of the table.
#[derive(Clone, Debug, Serialize)]
struct Column {
    /// The values of the setting; none for the order of today.
    setting: Option<BTreeMap<String, Value>>,
    mean_of_kinds: f64,
    kinds: BTreeMap<String, f64>,
    languages: BTreeMap<String, f64>,
    failed_guards: Vec<String>,
}

/// The column of `values`, one for each of `questions`, against today.
fn column(
    all: &Questions<'_>,
    questions: &[&Question<'_>],
    values: &[f64],
    setting: Option<BTreeMap<String, Value>>,
) -> Column {
    let of = |group: fn(&Question<'_>) -> usize, groups: usize| {
        means(
            groups,
            questions.iter().zip(values).map(|(q, &v)| (group(q), v)),
        )
    };
    let named = |names: &Names, means: &[(usize, f64)]| {
        names
            .0
            .iter()
            .zip(means)
            .filter(|(_, (count, _))| *count > 0)
            .map(|(name, &(_, mean))| (name.clone(), mean))
            .collect()
    };
    let kinds = of(|q| q.kind, all.kinds.0.len());
    let today = means(
        all.kinds.0.len(),
        questions.iter().map(|q| (q.kind, q.today)),
    );
    Column {
        setting,
        mean_of_kinds: mean_of_kinds(&kinds),
        kinds: named(&all.kinds, &kinds),
        languages: named(&all.languages, &of(|q| q.language, all.languages.0.len())),
        failed_guards: failed_guards(&all.kinds.0, &today, &kinds),
    }
}

/// What the sweep keeps of one setting.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tried {
    /// One more word does not beat repetition (SPEC-0010-R85).
    WithoutTheRule,
    FailsAGuard,
    Passes(f64),
}

/// Every setting of the grid, on as many threads as the process may use.
fn sweep(
    grid: &Grid,
    questions: &Questions<'_>,
    start: &RankingConfig,
    usual: Option<f64>,
) -> Result<Vec<Tried>> {
    let variants: [Vec<&Question<'_>>; 2] =
        [0, 1].map(|at| questions.variants[at].iter().collect());
    let today: [Vec<(usize, f64)>; 2] = [0, 1].map(|at: usize| {
        means(
            questions.kinds.0.len(),
            variants[at].iter().map(|q| (q.kind, q.today)),
        )
    });
    let try_one = |number: usize| -> Result<Tried> {
        let (ranking, limits) = grid.setting(number, start)?;
        if !holds_one_more_word(&ranking.score, ranking.length.bm25_b) {
            return Ok(Tried::WithoutTheRule);
        }
        let at = usize::from(!limits);
        let values = ndcg_of(&variants[at], &ranking, usual, None)?;
        let kinds = means(
            questions.kinds.0.len(),
            variants[at].iter().zip(&values).map(|(q, &v)| (q.kind, v)),
        );
        Ok(
            if failed_guards(&questions.kinds.0, &today[at], &kinds).is_empty() {
                Tried::Passes(mean_of_kinds(&kinds))
            } else {
                Tried::FailsAGuard
            },
        )
    };
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut tried = vec![Tried::FailsAGuard; grid.len()];
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| -> Result<Vec<(usize, Tried)>> {
                    let mut found = Vec::new();
                    loop {
                        let number = next.fetch_add(1, Ordering::Relaxed);
                        if number >= grid.len() {
                            return Ok(found);
                        }
                        found.push((number, try_one(number)?));
                    }
                })
            })
            .collect();
        for worker in workers {
            let found = worker
                .join()
                .map_err(|_| Failure::report("a thread of the fit stopped"))??;
            for (number, one) in found {
                tried[number] = one;
            }
        }
        Ok(tried)
    })
}

#[derive(Debug, Serialize)]
struct SettingCounts {
    total: usize,
    without_one_more_word: usize,
    failing_guards: usize,
    passing: usize,
    within_one_point: usize,
}

/// What the passing settings near the best one have, and the chosen one.
struct Choice {
    counts: SettingCounts,
    best: Option<usize>,
    chosen: Option<usize>,
    /// For each value of the grid, how many of the near settings have it.
    area: BTreeMap<String, Vec<(Value, usize)>>,
}

fn choose(grid: &Grid, tried: &[Tried]) -> Choice {
    let passing: Vec<(usize, f64)> = tried
        .iter()
        .enumerate()
        .filter_map(|(number, one)| match one {
            Tried::Passes(mean) => Some((number, *mean)),
            _ => None,
        })
        .collect();
    let best = passing
        .iter()
        .copied()
        .reduce(|best, one| if one.1 > best.1 { one } else { best });
    let near: Vec<(usize, f64)> = passing
        .iter()
        .copied()
        .filter(|one| best.is_some_and(|best| one.1 >= best.1 - NEAR_POINTS - ROUNDING))
        .collect();
    let positions: Vec<(Vec<usize>, f64)> = near
        .iter()
        .map(|&(number, mean)| (grid.positions(number), mean))
        .collect();
    let area = grid
        .0
        .iter()
        .enumerate()
        .map(|(knob, (name, values))| {
            let counted = values.iter().enumerate().map(|(at, value)| {
                let count = positions.iter().filter(|(p, _)| p[knob] == at).count();
                (value.clone(), count)
            });
            (name.clone(), counted.collect())
        })
        .collect();
    let count = |wanted: Tried| tried.iter().filter(|&&one| one == wanted).count();
    Choice {
        counts: SettingCounts {
            total: tried.len(),
            without_one_more_word: count(Tried::WithoutTheRule),
            failing_guards: count(Tried::FailsAGuard),
            passing: passing.len(),
            within_one_point: near.len(),
        },
        best: best.map(|(number, _)| number),
        chosen: middle(&positions).map(|at| near[at].0),
        area,
    }
}

#[derive(Debug, Serialize)]
struct Weight {
    weight: f64,
    column: Column,
}

/// The weights of the reranker with one setting, on the questions that it read.
#[derive(Debug, Serialize)]
struct RerankerFit {
    questions: usize,
    today: Column,
    /// Weight 0 first, then those of decision 12.
    weights: Vec<Weight>,
    /// Of the weights of decision 12, the one with the highest mean.
    chosen: f64,
}

fn fit_reranker(
    all: &Questions<'_>,
    ranking: &RankingConfig,
    limits: bool,
    usual: Option<f64>,
) -> Result<RerankerFit> {
    let read: Vec<&Question<'_>> = all.variants[usize::from(!limits)]
        .iter()
        .filter(|question| !question.reranker.is_empty())
        .collect();
    let weights = std::iter::once(0.0)
        .chain(RERANKER_WEIGHTS)
        .map(|weight| {
            let values = ndcg_of(&read, ranking, usual, Some(weight))?;
            Ok(Weight {
                weight,
                column: column(all, &read, &values, None),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let chosen = weights[1..]
        .iter()
        .reduce(|best, one| {
            if one.column.mean_of_kinds > best.column.mean_of_kinds {
                one
            } else {
                best
            }
        })
        .map_or(0.0, |best| best.weight);
    let today: Vec<f64> = read.iter().map(|question| question.today).collect();
    Ok(RerankerFit {
        questions: read.len(),
        today: column(all, &read, &today, None),
        weights,
        chosen,
    })
}

#[derive(Debug, Serialize)]
struct FitRecord {
    program: String,
    version: String,
    commit: CommitInfo,
    command: Vec<String>,
    dataset: DatasetInfo,
    system: SystemInfo,
    /// The commit of the program that made the inputs.
    inputs_commit: CommitInfo,
    grid: Grid,
    /// The usual difference of meaning that every setting used in place of that
    /// of the inputs.
    usual_range: Option<f64>,
    settings: SettingCounts,
    today: Column,
    start: Column,
    best: Option<Column>,
    /// None when no setting passes: then the default does not change.
    chosen: Option<Column>,
    area: BTreeMap<String, Vec<(Value, usize)>>,
    reranker: Option<RerankerFit>,
}

fn markdown(record: &FitRecord, asked: &BTreeMap<String, usize>) -> String {
    let mut text = String::new();
    let columns = [
        Some(&record.today),
        Some(&record.start),
        record.best.as_ref(),
        record.chosen.as_ref(),
    ];
    let cell = |value: Option<&f64>| value.map_or_else(|| "-".to_string(), |v| format!("{v:.1}"));
    let _ = writeln!(
        text,
        "# Fit of the score\n\nnDCG@10 in points, `{}`, split dev, {} questions. Usual difference \
         of meaning: {}.\n\n| Group | Questions | today | start | best | chosen |\n\
         |---|---:|---:|---:|---:|---:|",
        record.dataset.judgment_set_id,
        record.dataset.query_count,
        record
            .usual_range
            .map_or_else(|| "that of the inputs".to_string(), |u| u.to_string()),
    );
    let mut row = |name: &str, count: String, value: &dyn Fn(&Column) -> Option<f64>| {
        let cells: Vec<String> = columns
            .iter()
            .map(|column| cell(column.and_then(value).as_ref()))
            .collect();
        let _ = writeln!(text, "| {name} | {count} | {} |", cells.join(" | "));
    };
    row("mean of kinds", String::new(), &|c| Some(c.mean_of_kinds));
    for name in record.today.kinds.keys() {
        let count = asked.get(name).map_or_else(String::new, usize::to_string);
        row(name, count, &|c| c.kinds.get(name).copied());
    }
    for name in record.today.languages.keys() {
        row(&format!("language {name}"), String::new(), &|c| {
            c.languages.get(name).copied()
        });
    }
    let counts = &record.settings;
    let _ = writeln!(
        text,
        "\n{} settings: {} without \"one more word beats repetition\", {} fail a guard, {} pass, \
         {} within 1 point of the best.",
        counts.total,
        counts.without_one_more_word,
        counts.failing_guards,
        counts.passing,
        counts.within_one_point
    );
    let failed = &record.start.failed_guards;
    if !failed.is_empty() {
        let _ = writeln!(text, "\nThe start fails: {}.", failed.join(", "));
    }
    match &record.chosen {
        None => {
            let _ = writeln!(text, "\nNo setting passes: the default does not change.");
        }
        Some(chosen) => {
            let _ = writeln!(
                text,
                "\nChosen: `{}`\nBest: `{}`\n\n| Knob | Value: settings within 1 point |\n|---|---|",
                json!(chosen.setting),
                json!(record.best.as_ref().and_then(|best| best.setting.as_ref()))
            );
            for (name, values) in &record.area {
                let values: Vec<String> = values
                    .iter()
                    .map(|(value, count)| format!("{value}: {count}"))
                    .collect();
                let _ = writeln!(text, "| {name} | {} |", values.join(", "));
            }
        }
    }
    if let Some(reranker) = &record.reranker {
        let _ = writeln!(
            text,
            "\nReranker, {} questions that it read; today {:.1}.\n\n| Weight | mean of kinds | \
             failed guards |\n|---:|---:|---|",
            reranker.questions, reranker.today.mean_of_kinds
        );
        for one in &reranker.weights {
            let _ = writeln!(
                text,
                "| {} | {:.1} | {} |",
                one.weight,
                one.column.mean_of_kinds,
                one.column.failed_guards.join(", ")
            );
        }
        let _ = writeln!(text, "\nChosen weight: {}.", reranker.chosen);
    }
    text
}

/// The nDCG@10 of each question of the baseline record, after it was found to
/// be of the same questions and the same search.
fn today_of<'a>(
    baseline: &'a seeky_eval::Report,
    meta: &InputsMeta,
) -> Result<HashMap<&'a str, f64>> {
    gate::same_questions(&baseline.dataset, &meta.dataset)?;
    gate::same_search(&baseline.system, &meta.system, None)?;
    let quality = baseline
        .quality
        .as_ref()
        .ok_or_else(|| Failure::report("REPORT_INVALID: the baseline has no quality"))?;
    Ok(quality
        .per_query
        .iter()
        .filter_map(|row| Some((row.query_id.as_str(), *row.metrics.get("ndcg_10")?)))
        .collect())
}

pub(crate) fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let parsed = parse_flags(
        args,
        &[
            "--inputs",
            "--grid",
            "--baseline",
            "--output",
            "--usual-range",
        ],
    )?;
    let inputs = PathBuf::from(parsed.required("--inputs")?);
    let baseline_path = PathBuf::from(parsed.required("--baseline")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let grid_path = PathBuf::from(parsed.required("--grid")?);
    let usual = parsed
        .value("--usual-range")
        .map(|value| {
            value
                .parse::<f64>()
                .ok()
                .filter(|u| *u > 0.0 && *u <= 2.0)
                .ok_or_else(|| Failure::usage("--usual-range must be above 0 and at most 2"))
        })
        .transpose()?;
    let (meta, lines) = score_inputs::read(&inputs)?;
    let pipeline = meta
        .system
        .pipeline
        .as_ref()
        .ok_or_else(|| Failure::report("SCORE_INPUT_INVALID: no pipeline"))?;
    let made_with: RankingConfig = serde_json::from_value(pipeline.ranking_config.clone())
        .map_err(|_| Failure::report("SCORE_INPUT_INVALID: a ranking of another build"))?;
    self_check(&lines, &made_with, meta.limit)?;
    println!(
        "score-fit: the replay has the order of the engine in {} lists",
        lines.len()
    );

    let grid = std::fs::read_to_string(&grid_path)
        .map_err(|error| Failure::usage(format!("cannot read --grid: {}", error.kind())))?;
    let grid = Grid::parse(&grid, &made_with)?;
    let corpus = corpus::resolve(paths, &meta.corpus, meta.code_enabled)?;
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Dev,
        corpus.evaluation_configuration(meta.code_enabled),
        Some(&meta.dataset.judgment_set_id),
    )?;
    gate::same_questions(
        &DatasetInfo::of(&dataset, &corpus.visibility),
        &meta.dataset,
    )?;
    let baseline = gate::read_report(&baseline_path)?;
    let today = today_of(&baseline, &meta)?;
    let questions = Questions::of(&dataset, &lines, &today)?;

    let started = std::time::Instant::now();
    let tried = sweep(&grid, &questions, &made_with, usual)?;
    let seconds = started.elapsed().as_secs_f64();
    let choice = choose(&grid, &tried);

    let all: Vec<&Question<'_>> = questions.variants[0].iter().collect();
    let column_of = |ranking: &RankingConfig, limits: bool, setting| -> Result<Column> {
        let asked: Vec<&Question<'_>> = questions.variants[usize::from(!limits)].iter().collect();
        let values = ndcg_of(&asked, ranking, usual, None)?;
        Ok(column(&questions, &asked, &values, Some(setting)))
    };
    let of_number = |number: usize| -> Result<Column> {
        let (ranking, limits) = grid.setting(number, &made_with)?;
        column_of(&ranking, limits, grid.values(number))
    };
    // The inputs were made with the limits, and with the knobs of the start.
    let score = serde_json::to_value(&made_with.score).unwrap_or_default();
    let start = grid
        .0
        .keys()
        .map(|name| {
            let value = score.get(name).cloned().unwrap_or(Value::Bool(true));
            (name.clone(), value)
        })
        .collect();
    let today_values: Vec<f64> = all.iter().map(|question| question.today).collect();
    let reranker = match &meta.reranker {
        None => None,
        Some(_) => {
            let (ranking, limits) = match choice.chosen {
                Some(number) => grid.setting(number, &made_with)?,
                None => (made_with.clone(), true),
            };
            Some(fit_reranker(&questions, &ranking, limits, usual)?)
        }
    };
    let record = FitRecord {
        program: "seeky-bench score-fit".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: crate::commit_info(&paths.root)?,
        command: crate::command_display(
            paths,
            &[
                (&inputs, "<inputs>"),
                (&output, "<output>"),
                (&baseline_path, "<baseline>"),
            ],
            args,
        ),
        today: column(&questions, &all, &today_values, None),
        start: column_of(&made_with, true, start)?,
        best: choice.best.map(of_number).transpose()?,
        chosen: choice.chosen.map(of_number).transpose()?,
        settings: choice.counts,
        area: choice.area,
        reranker,
        usual_range: usual,
        dataset: meta.dataset,
        system: meta.system,
        inputs_commit: meta.commit,
        grid,
    };
    let mut asked = BTreeMap::new();
    for question in &all {
        *asked
            .entry(questions.kinds.0[question.kind].clone())
            .or_insert(0) += 1;
    }
    let artifacts = ArtifactDir::new(&output)?;
    artifacts.write_json("fit.json", &record)?;
    artifacts.write_text("summary.md", &markdown(&record, &asked))?;
    artifacts.commit()?;
    println!(
        "score-fit: {} settings in {seconds:.0} s, {} pass, {} within 1 point",
        record.settings.total, record.settings.passing, record.settings.within_one_point
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::{CandidateInput, Meaning, ScoreInput};

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|one| (*one).to_string()).collect()
    }

    /// Decision 13: Q2 on a kind with 50 questions, two points for conceptual
    /// questions, and no loss for questions in two languages.
    #[test]
    fn each_guard_reads_its_own_kind() {
        let kinds = names(&["name", "small", "conceptual", "two_languages"]);
        let today = [(50, 60.0), (49, 60.0), (10, 60.0), (10, 60.0)];
        let holds = [(50, 58.0), (49, 1.0), (10, 58.0), (10, 60.0)];
        assert_eq!(failed_guards(&kinds, &today, &holds), Vec::<String>::new());
        let fails = [(50, 57.9), (49, 1.0), (10, 57.9), (10, 59.9)];
        assert_eq!(
            failed_guards(&kinds, &today, &fails),
            [
                "Q2 name",
                "conceptual loses more than 2 points",
                "two_languages is below today"
            ]
        );
    }

    #[test]
    fn the_mean_is_that_of_the_kinds_and_not_of_the_questions() {
        let kinds = means(3, [(0, 1.0), (0, 1.0), (0, 1.0), (1, 0.0)].into_iter());
        assert_eq!(kinds, [(3, 100.0), (1, 0.0), (0, 0.0)]);
        assert_eq!(mean_of_kinds(&kinds), 50.0);
    }

    /// Decision 13: the middle one of the good settings, not the best one.
    #[test]
    fn the_middle_setting_of_a_flat_area_is_chosen() {
        // Two knobs of three values each, all but one corner good.
        let mut area: Vec<(Vec<usize>, f64)> = (0..9)
            .map(|k| (vec![k % 3, k / 3], 60.0))
            .filter(|(at, _)| at != &[2, 2])
            .collect();
        area[0].1 = 61.0;
        let at = middle(&area).expect("settings");
        assert_eq!(area[at].0, [1, 1]);

        // Equal distances: the higher mean, then the first.
        let pair = [(vec![0], 60.0), (vec![1], 60.5), (vec![1], 60.5)];
        assert_eq!(middle(&pair[..2]), Some(1));
        assert_eq!(middle(&pair), Some(1));
        assert_eq!(middle(&[(vec![0], 60.0), (vec![1], 60.0)]), Some(0));
        assert_eq!(middle(&[]), None);
    }

    #[test]
    fn only_passing_settings_within_one_point_are_near() {
        let grid = Grid(BTreeMap::from([(
            "name_weight".to_string(),
            vec![json!(1), json!(2), json!(3), json!(4), json!(5)],
        )]));
        let choice = choose(
            &grid,
            &[
                Tried::Passes(58.9),
                Tried::Passes(59.0),
                Tried::Passes(60.0),
                Tried::FailsAGuard,
                Tried::WithoutTheRule,
            ],
        );
        assert_eq!(choice.best, Some(2));
        assert_eq!(choice.counts.passing, 3);
        assert_eq!(choice.counts.within_one_point, 2);
        assert_eq!(choice.counts.without_one_more_word, 1);
        assert_eq!(choice.counts.failing_guards, 1);
        assert_eq!(choice.chosen, Some(2), "of two, the higher mean");
        assert_eq!(choose(&grid, &[Tried::FailsAGuard]).chosen, None);
    }

    #[test]
    fn a_grid_gives_each_setting_once() {
        let start = RankingConfig::default();
        let grid = Grid::parse(
            r#"{"limits": [true, false], "share_min": [0.1, 0.2]}"#,
            &start,
        )
        .expect("a grid");
        let settings: Vec<(f64, bool)> = (0..grid.len())
            .map(|number| {
                let (ranking, limits) = grid.setting(number, &start).expect("in range");
                (ranking.score.share_min, limits)
            })
            .collect();
        assert_eq!(
            settings,
            [(0.1, true), (0.1, false), (0.2, true), (0.2, false)]
        );
        for wrong in [
            r#"{"share_min": [0.1]}"#,
            r#"{"limits": [true], "share_mn": [0.1]}"#,
            r#"{"limits": [true], "share_min": []}"#,
            r#"{"limits": [true], "saturation": [-1]}"#,
        ] {
            assert!(Grid::parse(wrong, &start).is_err(), "{wrong}");
        }
    }

    /// The committed grid is that of the appendix of ADR-0110.
    #[test]
    fn the_committed_grid_has_the_settings_of_the_decision() {
        let text = include_str!("../configs/score-grid.json");
        let grid = Grid::parse(text, &RankingConfig::default()).expect("the grid");
        assert_eq!(grid.len(), 27_648);
    }

    #[test]
    fn the_self_check_finds_a_wrong_order() {
        let candidate = |document: u32, places: u32| CandidateInput {
            document,
            counts: vec![[places, 0, 0, 0]],
            lengths: (None, 1, 1),
            meaning: Meaning::NoVector,
            codes: 0,
            place: document,
            factor: 1.0,
            same: document,
            shown: true,
        };
        let input = ScoreInput {
            b: 0.75,
            passage_cap: 8,
            concepts: vec![seeky_engine::ConceptInput {
                rank: 0,
                rarity: seeky_engine::Rarity::Passages { with: 1, of: 9 },
            }],
            documents: 2,
            candidates: vec![candidate(0, 1), candidate(1, 3)],
            ..ScoreInput::default()
        };
        let line = |order: &[u32]| InputLine {
            query: "q7".to_string(),
            limits: true,
            documents: names(&["a", "b"]),
            order: order.to_vec(),
            reranker: Vec::new(),
            input: input.clone(),
        };
        let ranking = RankingConfig::default();
        self_check(&[line(&[1, 0])], &ranking, 10).expect("the order of the engine");
        self_check(&[line(&[1])], &ranking, 1).expect("cut at the limit");
        for wrong in [&[0, 1][..], &[1], &[]] {
            let failure = self_check(&[line(wrong)], &ranking, 10).expect_err("another order");
            assert!(failure.message.contains("q7"), "{}", failure.message);
        }
    }
}
