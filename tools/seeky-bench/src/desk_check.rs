//! `seeky-bench desk-check` (SPEC-0003-R46 and R48): how often a file of an
//! index of a person is found with words that come from it, for each kind of
//! question, before and after a change of the ranking.
//!
//! It searches a scratch copy of the index as the application does. Its record
//! is shown to others, so it holds numbers only: no question, title, name,
//! path, or text leaves the process, also not in a message or a log.
//!
//! A later build must get the same questions, also from an index that was made
//! again. So files are numbered by their places, and exact copies are the files
//! with the same passages. A file without text is a family of its own: an index
//! has no hash of the bytes. A change that cuts the texts into other passages
//! makes its questions from an index of before (`--questions-from`).
//!
//! The record also says how long the searches took, from the submission of a
//! query to its finished list, and each stage as the lists report it. The
//! first searches warm the process up and are not counted. Two searches run at
//! a time without `--at-once 1`, and the computer can do other work, so a
//! percentile is an upper bound.

use crate::artifact::ArtifactDir;
use crate::corpus::BenchPaths;
use crate::desk_questions::{
    DEFAULT_QUESTION_SEED, DeskFile, DeskProportions, DeskQuestion, DeskSource, FileKind,
    count_per_kind, has_no_text, make_questions, proportions,
};
use crate::engine::EngineAdapter;
use crate::environment::{self, RunConfig};
use crate::perf::stats::percentile_type7;
use crate::perf::suites::{StageSample, stage_label};
use crate::private_index::{
    self, QuietPanics, ReadersSeen, SCRATCH_NAME, ScratchIndex, refuse_live_folder,
    refuse_live_index, refuse_repository, require_vectors, timed_search, unsaid,
};
use crate::{Failure, Result};
use seeky_engine::{Engine, IndexedFile};
use seeky_eval::{
    CommitInfo, ComparisonReport, EvaluationConfiguration, EvaluationResult, LanguageSlice,
    QueryContext, QueryKind, Split, SystemInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const DEFAULT_PER_KIND: usize = 200;
const MOST_PER_KIND: usize = 1000;
const RECORD: &str = "desk-check.json";
const SUMMARY: &str = "summary.md";
const RECORD_KIND: &str = "desk_check";
const SCHEMA: u32 = 1;
/// Searches that run at the same time. The engine has places for four
/// (SPEC-0002-R34), and a search gives its place back a moment after its last
/// list, so two never find it full.
const SEARCHES_AT_ONCE: usize = 2;
/// The first searches of a run are not timed: they fill the caches.
const WARM_UP_SEARCHES: usize = 20;
/// A language with fewer files is counted as `other`: the share of one file
/// says how many files there are.
const FEWEST_FILES_OF_A_LANGUAGE: u64 = 20;

/// The names of `desk.proportions` in the profile `sdc-desk`, each with the
/// value of an index. An index does not know the bytes of a file without text,
/// so it cannot say which files have an exact copy.
type Proportion = (&'static str, fn(&DeskProportions) -> Option<f64>);
const PROPORTIONS: [Proportion; 10] = [
    ("documents", |found| Some(found.documents)),
    ("code", |found| Some(found.code)),
    ("data", |found| Some(found.data)),
    ("images", |found| Some(found.images)),
    ("with_an_exact_copy", |_| None),
    ("with_the_text_of_another_file", |found| {
        Some(found.copies_with_text)
    }),
    ("without_text", |found| Some(found.without_passages)),
    ("passages_in_long_files", |found| {
        Some(found.passages_in_long_files)
    }),
    ("document_names_glued", |found| Some(found.glued_names)),
    ("document_names_letters_and_digits", |found| {
        Some(found.letters_and_digits_names)
    }),
];

// ---------------------------------------------------------------------------
// the record
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Record {
    schema_version: u32,
    kind: &'static str,
    generated_at: String,
    /// `None` for a run outside a repository.
    commit: Option<CommitInfo>,
    environment: Value,
    system: SystemInfo,
    index: IndexSummary,
    questions: Questions,
    result: Results,
    queries: Vec<Place>,
    proportions: Proportions,
    comparison: Option<Comparison>,
    times: Times,
}

/// How long the searches took, without the first ones.
#[derive(Serialize)]
struct Times {
    searches: u64,
    /// `None` when no search is timed.
    search: Option<Spread>,
    /// Over the searches that report the stage. `query_embed` is that of the
    /// query, which runs beside other stages.
    stages: BTreeMap<&'static str, Spread>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Spread {
    median_ms: f64,
    p95_ms: f64,
    max_ms: f64,
}

/// What one search took.
struct Took {
    /// From the submission of the query to the finished list.
    ms: f64,
    stages: Vec<StageSample>,
    query_embedding_ns: Option<u64>,
}

#[derive(Serialize)]
struct IndexSummary {
    files: u64,
    passages: u64,
    vectors: u64,
    /// Files that give no question, since `--leave-out` names a folder above
    /// them.
    left_out_files: u64,
    /// Of the other files.
    language_shares: BTreeMap<String, f64>,
}

#[derive(Serialize)]
struct Questions {
    digest: String,
    seed: String,
    per_kind: usize,
    made: BTreeMap<QueryKind, usize>,
    /// `--questions-from` named the index that they are made from.
    from_another_index: bool,
    /// Questions with a target that `--index` does not have.
    not_asked: usize,
}

#[derive(Serialize)]
struct Results {
    /// The mean of all questions.
    all: Score,
    /// The mean of the kinds that have questions: each weighs the same.
    mean_of_kinds: Shares,
    kinds: BTreeMap<QueryKind, Score>,
}

#[derive(Clone, Copy, Serialize)]
struct Score {
    questions: u64,
    #[serde(flatten)]
    shares: Shares,
}

#[derive(Clone, Copy, Default, Serialize)]
struct Shares {
    first: f64,
    in_first_ten: f64,
    mrr_10: f64,
}

/// Where the target of one question was.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Place {
    kind: QueryKind,
    /// The number of the question inside its kind, from 1.
    number: u32,
    /// In files, from 1; `None` when the list does not hold the target.
    place: Option<u32>,
    /// What the search took; a record of an earlier build has no time.
    ms: Option<f64>,
}

#[derive(Serialize)]
struct Proportions {
    /// `false` for a run outside a repository: there is nothing to compare
    /// with.
    has_profile: bool,
    values: BTreeMap<&'static str, Beside>,
}

#[derive(Serialize)]
struct Beside {
    index: Option<f64>,
    profile: Option<f64>,
}

#[derive(Serialize)]
struct Comparison {
    #[serde(flatten)]
    report: ComparisonReport,
    targets: Moves,
}

/// How many targets got a better place, a worse one, and the same.
#[derive(Default, Serialize)]
struct Moves {
    better: u64,
    worse: u64,
    same: u64,
}

/// What a comparison reads of an earlier record.
#[derive(Deserialize)]
struct Baseline {
    schema_version: u32,
    kind: String,
    commit: Option<CommitInfo>,
    system: SystemInfo,
    questions: BaselineQuestions,
    queries: Vec<Place>,
}

#[derive(Deserialize)]
struct BaselineQuestions {
    digest: String,
}

// ---------------------------------------------------------------------------
// the command
// ---------------------------------------------------------------------------

struct Options {
    index: PathBuf,
    /// The index that the questions are made from, when it is another one.
    questions_from: Option<PathBuf>,
    /// Names of folders, in lower case.
    leave_out: Vec<String>,
    /// Searches that run at the same time.
    at_once: usize,
    output: PathBuf,
    config: RunConfig,
    per_kind: usize,
    seed: String,
    baseline: Option<Baseline>,
    allow_config_change: Option<String>,
}

impl Options {
    /// Read the flags, and refuse what must not be touched before anything is
    /// read or written.
    fn parse(args: &[String]) -> Result<Self> {
        let parsed = crate::parse_flags(
            args,
            &[
                "--index",
                "--output",
                "--config",
                "--per-kind",
                "--baseline",
                "--allow-config-change",
                "--seed",
                "--questions-from",
                "--leave-out",
                "--at-once",
            ],
        )?;
        let index = PathBuf::from(parsed.required("--index")?);
        let output = PathBuf::from(parsed.required("--output")?);
        let baseline = parsed.value("--baseline").map(PathBuf::from);
        refuse_live_index(&index)?;
        let questions_from = parsed.value("--questions-from").map(PathBuf::from);
        if let Some(from) = &questions_from {
            refuse_live_folder(from, "--questions-from")?;
        }
        refuse_live_folder(&output, "--output")?;
        refuse_repository(&output, "--output")?;
        if let Some(baseline) = &baseline {
            refuse_repository(baseline, "--baseline")?;
        }

        let per_kind = match parsed.value("--per-kind") {
            None => DEFAULT_PER_KIND,
            Some(value) => value
                .parse()
                .ok()
                .filter(|count| (1..=MOST_PER_KIND).contains(count))
                .ok_or_else(|| Failure::usage("--per-kind must be in 1..=1000"))?,
        };
        let seed = parsed.value("--seed").unwrap_or(DEFAULT_QUESTION_SEED);
        if !(1..=64).contains(&seed.len()) || !seed.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Failure::usage(
                "--seed must be 1 to 64 printable ASCII characters",
            ));
        }
        let allow_config_change = parsed.value("--allow-config-change").map(str::to_string);
        if let Some(adr) = allow_config_change.as_deref()
            && !crate::smoke_gate::is_valid_adr_id(adr)
        {
            return Err(Failure::usage(
                "--allow-config-change must name an ADR identifier (for example ADR-0027)",
            ));
        }
        refuse_other_output(&output)?;
        let config = match parsed.value("--config") {
            Some(path) => environment::load_run_config(Path::new(path))?,
            None => private_index::application(),
        };
        let baseline = baseline
            .map(|path| {
                let record = read_record(&path).ok_or_else(|| {
                    Failure::usage("cannot read --baseline: it is not a record of desk-check")
                })?;
                // The run replaces the whole output folder.
                if let (Ok(path), Ok(output)) = (path.canonicalize(), output.canonicalize())
                    && path.starts_with(output)
                {
                    return Err(Failure::usage(
                        "--baseline must not be inside --output: the run replaces that folder",
                    ));
                }
                Ok(record)
            })
            .transpose()?;
        let at_once = match parsed.value("--at-once") {
            None => SEARCHES_AT_ONCE,
            Some("1") => 1,
            Some("2") => 2,
            Some(_) => return Err(Failure::usage("--at-once is 1 or 2")),
        };
        let leave_out = parsed
            .values("--leave-out")
            .iter()
            .map(|name| name.to_lowercase())
            .collect();
        Ok(Self {
            index,
            questions_from,
            leave_out,
            at_once,
            output,
            config,
            per_kind,
            seed: seed.to_string(),
            baseline,
            allow_config_change,
        })
    }
}

fn read_record(path: &Path) -> Option<Baseline> {
    // The words of a parse error can quote the file, which may be any file.
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Baseline>(&text)
        .ok()
        .filter(|record| record.schema_version == SCHEMA && record.kind == RECORD_KIND)
}

/// The run replaces the output folder, so it may hold only an earlier record,
/// and the copy that a stopped run left.
fn refuse_other_output(output: &Path) -> Result<()> {
    let unreadable =
        |error: std::io::Error| Failure::usage(format!("cannot read --output: {}", error.kind()));
    let entries = match std::fs::read_dir(output) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(unreadable(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry.map_err(unreadable)?.file_name();
        if name != SCRATCH_NAME {
            names.push(name);
        }
    }
    let ours = |name: &std::ffi::OsString| {
        [RECORD, SUMMARY, "checksums.sha256"]
            .iter()
            .any(|known| name == known)
    };
    if names.is_empty() || (names.iter().all(ours) && read_record(&output.join(RECORD)).is_some()) {
        return Ok(());
    }
    Err(Failure::usage(
        "--output holds other things than a record of desk-check: name an empty folder, or that \
         of an earlier run",
    ))
}

pub(crate) fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let _quiet = QuietPanics::set();
    let options = Options::parse(args)?;
    let profile = load_profile(paths)?;
    let commit = paths
        .root
        .join(".git")
        .exists()
        .then(|| crate::commit_info(&paths.root))
        .transpose()?;

    let elsewhere = options
        .questions_from
        .as_deref()
        .map(|from| questions_of_another_index(from, &options))
        .transpose()?;
    progress("copying the index");
    let mut scratch = ScratchIndex::copy(&options.index, &options.output)?;
    progress("opening the copy");
    let adapter = scratch.open(&options.config)?;
    let record = measure(
        adapter,
        &options,
        elsewhere.as_ref(),
        profile.as_ref(),
        commit,
    )?;
    scratch.close()?;

    let artifacts = ArtifactDir::new(&options.output)?;
    artifacts.write_json(RECORD, &record)?;
    artifacts.write_text(SUMMARY, &summary(&record))?;
    artifacts.commit()?;

    let all = record.result.all;
    println!(
        "desk-check: {} questions, first {}, in the first ten {}, MRR@10 {}; {}",
        all.questions,
        percent(all.shares.first),
        percent(all.shares.in_first_ten),
        percent(all.shares.mrr_10),
        named_search(&record.system),
    );
    println!("desk-check: {}", said_times(&record.times));
    Ok(())
}

/// Questions that are made from another index than the one that is searched.
struct Made {
    questions: Vec<DeskQuestion>,
    /// The places of its files, by the numbers of the targets.
    order: Vec<Address>,
}

/// Make the questions from a copy of `from`, which is deleted before `--index`
/// is copied.
fn questions_of_another_index(from: &Path, options: &Options) -> Result<Made> {
    // Refused before the copy of `from`, which clears the folder of the copies.
    private_index::check_copy(&options.index, "--index", &options.output)?;
    progress("copying the index of the questions");
    let mut scratch = ScratchIndex::copy_of(from, "--questions-from", &options.output)?;
    progress("opening the copy");
    let adapter = scratch.open(&private_index::reading())?;
    progress("reading the files");
    let (source, named) = IndexSource::read(adapter.engine(), &options.leave_out)?;
    let made = Made {
        questions: make(&source, &named, options)?,
        order: source.order,
    };
    scratch.close()?;
    Ok(made)
}

/// The questions of the files of `source`. `named` says of each `--leave-out`
/// whether a file is below such a folder.
fn make(source: &IndexSource<'_>, named: &[bool], options: &Options) -> Result<Vec<DeskQuestion>> {
    // A typing error must not be silent. Only the number of the flag: a name
    // can be private.
    if let Some(at) = named.iter().position(|named| !named) {
        return Err(Failure::usage(format!(
            "--leave-out number {} names a folder that no file of the index is below",
            at + 1
        )));
    }
    progress("making the questions");
    let questions = make_questions(source, options.per_kind, &options.seed)?;
    if questions.is_empty() {
        return Err(Failure::dataset(
            "NO_QUESTIONS: the files of the index give no question",
        ));
    }
    progress(&format!("{} questions made", questions.len()));
    Ok(questions)
}

/// A question that the run asks.
struct Asked<'a> {
    question: &'a DeskQuestion,
    /// Its number inside its kind among all questions, from 1.
    number: u32,
    /// As the searched index numbers its files.
    targets: Vec<u32>,
}

/// The questions of which the searched index has every target, as `find` gives
/// them there. Each keeps the number that it has among all questions, so that
/// two runs compare the same ones.
fn to_ask<'a>(
    questions: &'a [DeskQuestion],
    find: impl Fn(&[u32]) -> Option<Vec<u32>>,
) -> Vec<Asked<'a>> {
    let mut numbers: BTreeMap<QueryKind, u32> = BTreeMap::new();
    questions
        .iter()
        .filter_map(|question| {
            let number = numbers.entry(question.kind).or_default();
            *number += 1;
            Some(Asked {
                question,
                number: *number,
                targets: find(&question.targets)?,
            })
        })
        .collect()
}

/// Ask the questions in the engine of the copy of `--index`.
fn measure(
    adapter: &EngineAdapter,
    options: &Options,
    elsewhere: Option<&Made>,
    profile: Option<&Value>,
    commit: Option<CommitInfo>,
) -> Result<Record> {
    let engine = adapter.engine();
    if options.config.semantic {
        progress("checking the vectors");
        require_vectors(adapter)?;
    }
    progress("reading the files");
    let (source, named) = IndexSource::read(engine, &options.leave_out)?;
    let found = proportions(&source)?;
    let seen = source.seen.take();
    progress(&format!(
        "{} files with {} passages",
        seen.files, seen.passages
    ));
    let own;
    let (questions, asked) = match elsewhere {
        Some(made) => (
            &made.questions,
            to_ask(&made.questions, |targets| {
                find_again(targets, &made.order, &source.order)
            }),
        ),
        None => {
            own = make(&source, &named, options)?;
            (&own, to_ask(&own, |targets| Some(targets.to_vec())))
        }
    };
    let not_asked = questions.len() - asked.len();
    if asked.is_empty() {
        return Err(Failure::dataset(
            "NO_QUESTIONS: --index does not have all targets of any question",
        ));
    }
    if not_asked > 0 {
        progress(&format!(
            "{not_asked} questions are not asked: --index does not have all their targets"
        ));
    }
    let digest = digest(questions)?;

    let system = adapter
        .measured_system(
            &options.config,
            None,
            seen.readers.readers(engine.image_ocr()),
        )
        .map_err(|failure| unsaid("the search of the copy cannot be named", failure))?
        .info;
    // A baseline that cannot be compared stops the run before it searches.
    if let Some(baseline) = &options.baseline {
        if baseline.questions.digest != digest {
            return Err(Failure::report(
                "STATS_INPUT_MISMATCH: the two runs do not have the same questions; both need \
                 questions of the same files (--index or --questions-from) and the same --seed, \
                 --per-kind, and --leave-out",
            ));
        }
        crate::gate::same_search(
            &baseline.system,
            &system,
            options.allow_config_change.as_deref(),
        )?;
    }

    let (queries, took) = ask(adapter, &asked, &seen.documents, options.at_once)?;
    let comparison = options
        .baseline
        .as_ref()
        .map(|baseline| {
            compare(
                baseline,
                &digest,
                &asked,
                &queries,
                commit.as_ref(),
                &system,
            )
        })
        .transpose()?;

    let vectors = engine
        .status()
        .map_err(|_| Failure::engine("cannot count the vectors of the copy"))?
        .counts
        .embeddings;
    Ok(Record {
        schema_version: SCHEMA,
        kind: RECORD_KIND,
        generated_at: environment::rfc3339_now(),
        commit,
        environment: environment::capture("T2", None, None),
        system,
        index: IndexSummary {
            files: seen.files,
            passages: seen.passages,
            vectors: u64::try_from(vectors).unwrap_or_default(),
            left_out_files: seen.files - found.files,
            language_shares: language_shares(&seen.languages),
        },
        questions: Questions {
            digest,
            seed: options.seed.clone(),
            per_kind: options.per_kind,
            made: count_per_kind(questions),
            from_another_index: elsewhere.is_some(),
            not_asked,
        },
        result: results(&queries),
        queries,
        proportions: beside(&found, profile),
        comparison,
        times: times(&took),
    })
}

/// Ask each question.
fn ask(
    adapter: &EngineAdapter,
    questions: &[Asked<'_>],
    documents: &HashMap<String, u32>,
    at_once: usize,
) -> Result<(Vec<Place>, Vec<Took>)> {
    let next = AtomicUsize::new(0);
    let asked = AtomicUsize::new(0);
    let ask_some = || {
        let mut found = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(asked_now) = questions.get(at) else {
                return Ok(found);
            };
            let (list, stages, query_embedding_ns, ms) =
                timed_search(adapter, &asked_now.question.text)
                    .inspect_err(|_| next.store(questions.len(), Ordering::Relaxed))?;
            let hits = list.hits.iter().map(|hit| hit.doc_id.as_str());
            let took = Took {
                ms,
                stages,
                query_embedding_ns,
            };
            found.push((at, place(hits, documents, &asked_now.targets), took));
            let asked = asked.fetch_add(1, Ordering::Relaxed) + 1;
            if asked.is_multiple_of(200) || asked == questions.len() {
                progress(&format!("{asked} of {} asked", questions.len()));
            }
        }
    };
    let mut answers: Vec<Option<(Option<u32>, Took)>> = std::iter::repeat_with(|| None)
        .take(questions.len())
        .collect();
    std::thread::scope(|scope| {
        let searches: Vec<_> = (0..at_once).map(|_| scope.spawn(ask_some)).collect();
        for search in searches {
            let found: Result<Vec<_>> = search
                .join()
                .unwrap_or_else(|_| Err(Failure::engine("a search in the copy stopped")));
            for (at, place, took) in found? {
                answers[at] = Some((place, took));
            }
        }
        Ok(())
    })?;

    // Every question has its answer: else a search failed above.
    Ok(questions
        .iter()
        .zip(answers.into_iter().flatten())
        .map(|(asked, (place, took))| {
            let query = Place {
                kind: asked.question.kind,
                number: asked.number,
                place,
                ms: Some(took.ms),
            };
            (query, took)
        })
        .unzip())
}

/// The place of the first of the targets in the hits of a list, counted in
/// files: a file counts once, at its first hit.
fn place<'a>(
    hits: impl IntoIterator<Item = &'a str>,
    documents: &HashMap<String, u32>,
    targets: &[u32],
) -> Option<u32> {
    let mut files = HashSet::new();
    for document in hits {
        if files.insert(document)
            && documents
                .get(document)
                .is_some_and(|file| targets.contains(file))
        {
            return u32::try_from(files.len()).ok();
        }
    }
    None
}

/// The times of the searches in the order of the questions, without those
/// that warm the process up.
fn times(took: &[Took]) -> Times {
    let timed = took.get(WARM_UP_SEARCHES..).unwrap_or_default();
    let mut stages: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    for search in timed {
        let embedding = search.query_embedding_ns.map(|ns| ("query_embed", ns));
        let samples = search
            .stages
            .iter()
            .map(|sample| (stage_label(sample.stage), sample.duration_ns));
        for (stage, ns) in samples.chain(embedding) {
            stages.entry(stage).or_default().push(ns as f64 / 1e6);
        }
    }
    Times {
        searches: timed.len() as u64,
        search: spread(timed.iter().map(|search| search.ms).collect()),
        stages: stages
            .into_iter()
            .filter_map(|(stage, ms)| Some((stage, spread(ms)?)))
            .collect(),
    }
}

/// `None` without a sample.
fn spread(mut ms: Vec<f64>) -> Option<Spread> {
    ms.sort_by(f64::total_cmp);
    Some(Spread {
        max_ms: *ms.last()?,
        median_ms: percentile_type7(&ms, 0.50),
        p95_ms: percentile_type7(&ms, 0.95),
    })
}

// ---------------------------------------------------------------------------
// the files of the index
// ---------------------------------------------------------------------------

/// Where a file is: the path of its folder, and its path below that.
type Address = (String, String);

/// What one walk over the files saw besides what it gave to the maker.
#[derive(Default)]
struct Seen {
    files: u64,
    passages: u64,
    /// Of the files that may be asked about.
    languages: BTreeMap<String, u64>,
    /// The `doc_id` of a search to the number of the file.
    documents: HashMap<String, u32>,
    /// What the index has read, as far as its passages show it.
    readers: ReadersSeen,
}

/// The files of the open copy, one at a time.
struct IndexSource<'a> {
    engine: &'a Engine,
    /// The places of the files, sorted: the number of a file is its place in
    /// this list. A walk gives the files in the order in which they were made,
    /// which changes when an index is made again.
    order: Vec<Address>,
    leave_out: &'a [String],
    seen: RefCell<Seen>,
}

impl<'a> IndexSource<'a> {
    /// Walk over the files once for their places, before the maker reads them.
    /// The second value says of each folder of `leave_out` whether a file is
    /// below it.
    fn read(engine: &'a Engine, leave_out: &'a [String]) -> Result<(Self, Vec<bool>)> {
        let mut order = Vec::new();
        let mut named = vec![false; leave_out.len()];
        visit_files(engine, &mut |file| {
            for (name, named) in leave_out.iter().zip(&mut named) {
                *named |= is_below(&folders(&file), std::slice::from_ref(name));
            }
            order.push((file.root, file.relative_path));
            ControlFlow::Continue(())
        })?;
        if u32::try_from(order.len()).is_err() {
            return Err(Failure::engine("the index has too many files"));
        }
        order.sort_unstable();
        let source = Self {
            engine,
            order,
            leave_out,
            seen: RefCell::default(),
        };
        Ok((source, named))
    }
}

fn visit_files(
    engine: &Engine,
    each: &mut dyn FnMut(IndexedFile) -> ControlFlow<()>,
) -> Result<()> {
    engine
        .visit_indexed_files(each)
        .map_err(|_| Failure::engine("cannot read the files of the copy"))
}

/// The folders above a file, from the indexed folder down.
fn folders(file: &IndexedFile) -> Vec<&str> {
    let above = file
        .relative_path
        .rsplit_once('/')
        .map_or("", |(above, _)| above);
    std::iter::once(file.root_name.as_str())
        .chain(above.split('/'))
        .filter(|folder| !folder.is_empty())
        .collect()
}

/// Whether one of the folders has one of these names, which are in lower case.
fn is_below(folders: &[&str], names: &[String]) -> bool {
    !names.is_empty()
        && folders
            .iter()
            .any(|folder| names.contains(&folder.to_lowercase()))
}

/// The number of the file at this place.
fn number_of(order: &[Address], root: &str, below: &str) -> Option<u32> {
    order
        .binary_search_by(|(of, path)| (of.as_str(), path.as_str()).cmp(&(root, below)))
        .ok()
        .and_then(|at| u32::try_from(at).ok())
}

/// The targets of a question of the index `from`, as `index` numbers them;
/// `None` when it does not have one of them.
fn find_again(targets: &[u32], from: &[Address], index: &[Address]) -> Option<Vec<u32>> {
    targets
        .iter()
        .map(|&target| {
            let (root, below) = from.get(target as usize)?;
            number_of(index, root, below)
        })
        .collect()
}

/// Equal for the files with the same passages. A file without text is a family
/// of its own, by its number. Not the hash that the index has of a text: it
/// has it for some kinds of files only, and a later build for more.
fn family(passages: &[&str], number: u32) -> u64 {
    if has_no_text(passages) {
        return u64::from(number);
    }
    let mut hash = Sha256::new();
    for passage in passages {
        hash.update(passage.as_bytes());
        // No byte of a text in UTF-8.
        hash.update([0xff]);
    }
    hash.finalize()
        .iter()
        .take(8)
        .fold(0, |family, byte| family << 8 | u64::from(*byte))
}

impl DeskSource for IndexSource<'_> {
    fn visit(&self, each: &mut dyn FnMut(&DeskFile<'_>)) -> Result<()> {
        let mut seen = Seen::default();
        let mut unknown = false;
        visit_files(self.engine, &mut |file| {
            let Some(number) = number_of(&self.order, &file.root, &file.relative_path) else {
                unknown = true;
                return ControlFlow::Break(());
            };
            let passages: Vec<&str> = file.passages.iter().map(String::as_str).collect();
            let name = file
                .relative_path
                .rsplit_once('/')
                .map_or(file.relative_path.as_str(), |(_, name)| name);
            let folders = folders(&file);
            let may_be_asked_about = !is_below(&folders, self.leave_out);
            let stem = Path::new(name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(name);
            each(&DeskFile {
                number,
                family: family(&passages, number),
                kind: FileKind::of_extension(&file.extension),
                stem,
                extension: &file.extension,
                folders: &folders,
                recognized: file.recognized,
                language: file.language.as_deref(),
                bytes: u64::try_from(file.bytes).unwrap_or_default(),
                passages: &passages,
                may_be_asked_about,
            });
            seen.files += 1;
            seen.passages += passages.len() as u64;
            if may_be_asked_about {
                *seen
                    .languages
                    .entry(language_name(file.language.as_deref()))
                    .or_default() += 1;
            }
            seen.readers.note(&file);
            seen.documents.insert(file.document_id.clone(), number);
            ControlFlow::Continue(())
        })?;
        if unknown {
            return Err(Failure::engine("the files of the copy changed"));
        }
        *self.seen.borrow_mut() = seen;
        Ok(())
    }
}

/// The primary part of a language tag. Anything else than a short code is
/// `other`, so that no text of the index can be a name of the record.
fn language_name(tag: Option<&str>) -> String {
    let Some(tag) = tag else {
        return "unknown".to_string();
    };
    let primary = tag.split(['-', '_']).next().unwrap_or(tag);
    if (2..=3).contains(&primary.len()) && primary.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        primary.to_ascii_lowercase()
    } else {
        "other".to_string()
    }
}

// ---------------------------------------------------------------------------
// numbers
// ---------------------------------------------------------------------------

/// SHA-256 of the questions: kind, text, and targets.
fn digest(questions: &[DeskQuestion]) -> Result<String> {
    #[derive(Serialize)]
    struct Asked<'a> {
        kind: QueryKind,
        text: &'a str,
        targets: &'a [u32],
    }
    let asked: Vec<_> = questions
        .iter()
        .map(|question| Asked {
            kind: question.kind,
            text: &question.text,
            targets: &question.targets,
        })
        .collect();
    let json = serde_json::to_vec(&asked)
        .map_err(|_| Failure::report("cannot serialize the questions"))?;
    Ok(environment::sha256_hex(&json))
}

fn share(part: u64, all: u64) -> f64 {
    if all == 0 {
        0.0
    } else {
        part as f64 / all as f64
    }
}

/// The share of the files of each language, to three decimals. The languages
/// with few files are one.
fn language_shares(languages: &BTreeMap<String, u64>) -> BTreeMap<String, f64> {
    let all = languages.values().sum();
    let mut joined: BTreeMap<&str, u64> = BTreeMap::new();
    for (language, files) in languages {
        let name = if *files < FEWEST_FILES_OF_A_LANGUAGE {
            "other"
        } else {
            language
        };
        *joined.entry(name).or_default() += files;
    }
    joined
        .into_iter()
        .map(|(name, files)| {
            let rounded = (1000.0 * share(files, all)).round() / 1000.0;
            (name.to_string(), rounded)
        })
        .collect()
}

/// MRR@10 of one question with one target.
fn reciprocal_rank(place: Option<u32>) -> f64 {
    place
        .filter(|place| *place <= 10)
        .map_or(0.0, |place| 1.0 / f64::from(place))
}

fn score(places: &[Option<u32>]) -> Score {
    let questions = places.len() as u64;
    let count = |most: u32| {
        places
            .iter()
            .filter(|place| place.is_some_and(|place| place <= most))
            .count() as u64
    };
    let sum: f64 = places.iter().map(|place| reciprocal_rank(*place)).sum();
    Score {
        questions,
        shares: Shares {
            first: share(count(1), questions),
            in_first_ten: share(count(10), questions),
            mrr_10: sum / questions.max(1) as f64,
        },
    }
}

fn results(queries: &[Place]) -> Results {
    let mut of_kind: BTreeMap<QueryKind, Vec<Option<u32>>> = BTreeMap::new();
    for query in queries {
        of_kind.entry(query.kind).or_default().push(query.place);
    }
    let kinds: BTreeMap<QueryKind, Score> = of_kind
        .into_iter()
        .map(|(kind, places)| (kind, score(&places)))
        .collect();
    let mean = |value: fn(&Shares) -> f64| {
        kinds.values().map(|kind| value(&kind.shares)).sum::<f64>() / kinds.len().max(1) as f64
    };
    let places: Vec<_> = queries.iter().map(|query| query.place).collect();
    Results {
        all: score(&places),
        mean_of_kinds: Shares {
            first: mean(|shares| shares.first),
            in_first_ten: mean(|shares| shares.in_first_ten),
            mrr_10: mean(|shares| shares.mrr_10),
        },
        kinds,
    }
}

/// The places of one run, as the statistics of `seeky-eval` read them: each
/// question has one relevant family.
fn evaluation<'a>(
    digest: &str,
    places: impl Iterator<Item = (&'a DeskQuestion, Place)>,
) -> EvaluationResult {
    let mut per_query = BTreeMap::new();
    let mut query_contexts = BTreeMap::new();
    for (question, query) in places {
        let id = format!("{}-{:04}", query.kind.as_str(), query.number);
        let gain = query
            .place
            .filter(|place| *place <= 10)
            .map_or(0.0, |place| 1.0 / (1.0 + f64::from(place)).log2());
        let first = if query.place == Some(1) { 1.0 } else { 0.0 };
        per_query.insert(
            id.clone(),
            BTreeMap::from([
                ("ndcg_10".to_string(), gain),
                ("mrr_10".to_string(), reciprocal_rank(query.place)),
                ("success_1".to_string(), first),
            ]),
        );
        query_contexts.insert(
            id,
            QueryContext {
                category: query.kind.category(),
                language_slice: match question.language {
                    "pt" => LanguageSlice::Pt,
                    "en" => LanguageSlice::En,
                    _ => LanguageSlice::Other,
                },
                configuration: EvaluationConfiguration::Default,
                kind: Some(query.kind),
            },
        );
    }
    EvaluationResult {
        dataset_fingerprint: digest.to_string(),
        query_set_sha256: digest.to_string(),
        split: Split::Dev,
        configuration: EvaluationConfiguration::Default,
        per_query,
        query_contexts,
        macro_metrics: BTreeMap::new(),
        category_metrics: BTreeMap::new(),
        language_metrics: BTreeMap::new(),
        kind_metrics: BTreeMap::new(),
        weighted_primary: None,
        queries_without_positive: 0,
        unavailable_metrics: Default::default(),
    }
}

/// Compare the run with the places of the baseline, question by question. A
/// question that one of the two runs did not ask is left out.
fn compare(
    baseline: &Baseline,
    digest: &str,
    asked: &[Asked<'_>],
    queries: &[Place],
    commit: Option<&CommitInfo>,
    system: &SystemInfo,
) -> Result<Comparison> {
    let held: BTreeMap<(QueryKind, u32), Option<u32>> = baseline
        .queries
        .iter()
        .map(|query| ((query.kind, query.number), query.place))
        .collect();
    let mut moves = Moves::default();
    let mut before = Vec::with_capacity(queries.len());
    let mut after = Vec::with_capacity(queries.len());
    for (asked, query) in asked.iter().zip(queries) {
        let Some(&place) = held.get(&(query.kind, query.number)) else {
            continue;
        };
        // No place is worse than each place.
        let order = |place: Option<u32>| place.unwrap_or(u32::MAX);
        match order(query.place).cmp(&order(place)) {
            std::cmp::Ordering::Less => moves.better += 1,
            std::cmp::Ordering::Greater => moves.worse += 1,
            std::cmp::Ordering::Equal => moves.same += 1,
        }
        before.push((asked.question, Place { place, ..*query }));
        after.push((asked.question, *query));
    }
    if before.is_empty() {
        return Err(Failure::report(
            "STATS_INPUT_MISMATCH: the baseline asked none of the questions of this run",
        ));
    }
    let comparison = seeky_eval::compare(
        &evaluation(digest, before.into_iter()),
        &evaluation(digest, after.into_iter()),
        &crate::stats_options(crate::DEFAULT_SEED),
    )
    .map_err(|error| Failure::report(error.to_string()))?;
    let mut report = ComparisonReport::from_comparison(&comparison);
    // A run outside a repository has no commit to name.
    if let (Some(left), Some(right)) = (&baseline.commit, commit) {
        crate::gate::name_the_change(&mut report, (left, &baseline.system), (right, system));
    } else if let (Some(left), Some(right)) = (&baseline.system.pipeline, &system.pipeline) {
        report.ranking_knobs = Some(crate::ranking::differences(
            &left.ranking_config,
            &right.ranking_config,
        ));
    }
    Ok(Comparison {
        report,
        targets: moves,
    })
}

/// `desk.proportions` of the profile `sdc-desk`; `None` outside a repository.
fn load_profile(paths: &BenchPaths) -> Result<Option<Value>> {
    let path = paths.corpora().join("profiles").join("sdc-desk.json");
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Failure::dataset(format!(
                "cannot read the profile sdc-desk: {}",
                error.kind()
            )));
        }
    };
    let mut profile: Value = serde_json::from_str(&text)
        .map_err(|error| Failure::dataset(format!("invalid profile sdc-desk: {error}")))?;
    let proportions = profile["desk"]["proportions"].take();
    if !proportions.is_object() {
        return Err(Failure::dataset(
            "invalid profile sdc-desk: it has no desk.proportions",
        ));
    }
    Ok(Some(proportions))
}

fn beside(found: &DeskProportions, profile: Option<&Value>) -> Proportions {
    Proportions {
        has_profile: profile.is_some(),
        values: PROPORTIONS
            .iter()
            .map(|(name, of_index)| {
                let beside = Beside {
                    index: of_index(found),
                    profile: profile.and_then(|profile| profile[*name].as_f64()),
                };
                (*name, beside)
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// text
// ---------------------------------------------------------------------------

fn percent(share: f64) -> String {
    format!("{:.1} %", 100.0 * share)
}

fn said_times(times: &Times) -> String {
    match &times.search {
        Some(search) => format!(
            "a search took median {:.1} ms, p95 {:.1} ms, maximum {:.1} ms ({} searches after \
             the first {WARM_UP_SEARCHES})",
            search.median_ms, search.p95_ms, search.max_ms, times.searches
        ),
        None => format!("no search is timed: the run has at most {WARM_UP_SEARCHES}"),
    }
}

/// What the numbers are about: the models, and the knobs that are not those of
/// the ranking that ships. The settings of the index can have changed one.
fn named_search(system: &SystemInfo) -> String {
    let models: Vec<_> = system
        .models
        .iter()
        .map(|model| format!("{} ({})", model.id, model.provider))
        .collect();
    let models = if models.is_empty() {
        "no model".to_string()
    } else {
        models.join(", ")
    };
    let changed: Vec<_> = system
        .pipeline
        .iter()
        .flat_map(|pipeline| &pipeline.changed)
        .map(|(knob, value)| format!("`{knob}` = {value}"))
        .collect();
    if changed.is_empty() {
        format!("{models}, and the ranking that ships")
    } else {
        format!(
            "{models}, and the ranking that ships with {}",
            changed.join(", ")
        )
    }
}

fn summary(record: &Record) -> String {
    let mut text = String::new();
    let index = &record.index;
    // Writing to a String cannot fail.
    let left_out = match index.left_out_files {
        0 => String::new(),
        files => format!(" ({files} of them left out of the questions)"),
    };
    let _ = writeln!(
        text,
        "# desk-check\n\n{} files{left_out}, {} passages, {} vectors. Seed `{}`, questions `{}`.\n",
        index.files, index.passages, index.vectors, record.questions.seed, record.questions.digest
    );
    if record.questions.from_another_index {
        let _ = writeln!(
            text,
            "The questions come from another index; {} of them are not asked, since this index \
             does not have all their targets.\n",
            record.questions.not_asked
        );
    }
    let _ = writeln!(text, "Searched with {}.\n", named_search(&record.system));
    let _ = writeln!(text, "Time: {}.\n", said_times(&record.times));
    text.push_str(
        "| Kind | Questions | First | In the first ten | MRR@10 |\n|---|---|---|---|---|\n",
    );
    let mut row = |name: &str, questions: u64, shares: &Shares| {
        let _ = writeln!(
            text,
            "| {name} | {questions} | {} | {} | {} |",
            percent(shares.first),
            percent(shares.in_first_ten),
            percent(shares.mrr_10)
        );
    };
    for (kind, score) in &record.result.kinds {
        row(kind.as_str(), score.questions, &score.shares);
    }
    let all = &record.result.all;
    row("all questions", all.questions, &all.shares);
    row(
        "mean of the kinds",
        all.questions,
        &record.result.mean_of_kinds,
    );

    text.push_str("\n| Proportion | This index | sdc-desk |\n|---|---|---|\n");
    let value = |value: Option<f64>| value.map_or_else(|| "-".to_string(), percent);
    for (name, beside) in &record.proportions.values {
        let _ = writeln!(
            text,
            "| {name} | {} | {} |",
            value(beside.index),
            value(beside.profile)
        );
    }
    if !record.proportions.has_profile {
        text.push_str("\nNo profile: this run is outside the repository.\n");
    }

    if let Some(comparison) = &record.comparison {
        let moves = &comparison.targets;
        let _ = writeln!(
            text,
            "\n## Against the baseline\n\nTargets: {} better, {} worse, {} the same.\n\n\
             | Group | Questions | nDCG@10, points | 95 % interval |\n|---|---|---|---|",
            moves.better, moves.worse, moves.same
        );
        for group in &comparison.report.groups {
            let _ = writeln!(
                text,
                "| {} | {} | {:+.2} | {:+.2} to {:+.2} |",
                group.group, group.questions, group.delta_points, group.ci95_low, group.ci95_high
            );
        }
    }
    text
}

// ---------------------------------------------------------------------------
// what leaves the process
// ---------------------------------------------------------------------------

/// Counts only.
fn progress(line: &str) {
    let _ = writeln!(std::io::stderr(), "desk-check: {line}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::SearchStage;

    // SPEC-0003-R46
    #[test]
    fn a_place_counts_files_and_not_hits() {
        let documents: HashMap<String, u32> = [("a", 1), ("b", 2), ("c", 3)]
            .into_iter()
            .map(|(document, file)| (document.to_string(), file))
            .collect();
        let hits = ["a", "a", "b", "a", "c"];

        assert_eq!(place(hits, &documents, &[1]), Some(1));
        assert_eq!(place(hits, &documents, &[3]), Some(3));
        // The first of the targets.
        assert_eq!(place(hits, &documents, &[2, 3]), Some(2));
        assert_eq!(place(hits, &documents, &[4]), None);
        assert_eq!(place([], &documents, &[1]), None);
    }

    #[test]
    fn the_times_leave_out_the_first_searches() {
        let took = |ms: f64| Took {
            ms,
            stages: vec![StageSample {
                stage: SearchStage::Lexical,
                duration_ns: (ms * 1e6) as u64,
            }],
            query_embedding_ns: None,
        };
        let mut all: Vec<Took> = (0..WARM_UP_SEARCHES).map(|_| took(900.0)).collect();

        let none = times(&all);
        assert_eq!(none.searches, 0);
        assert!(none.search.is_none() && none.stages.is_empty());

        all.extend([3.0, 1.0, 2.0].map(took));
        let some = times(&all);

        assert_eq!(some.searches, 3);
        let search = some.search.expect("three searches are timed");
        for spread in [&search, &some.stages["lexical"]] {
            assert_eq!(spread.median_ms, 2.0);
            assert!((spread.p95_ms - 2.9).abs() < 1e-9, "{}", spread.p95_ms);
            assert_eq!(spread.max_ms, 3.0);
        }
        assert_eq!(some.stages.len(), 1, "no embedding without a model");
    }

    // SPEC-0003-R46
    #[test]
    fn a_family_is_the_files_with_the_same_passages() {
        assert_eq!(family(&["one", "two"], 1), family(&["one", "two"], 2));
        assert_ne!(family(&["one", "two"], 1), family(&["onetwo"], 1));
        assert_ne!(family(&["one", "two"], 1), family(&["two", "one"], 1));
        // A file without text is a family of its own.
        assert_eq!(family(&[], 7), 7);
        assert_eq!(family(&[" \n"], 8), 8);
    }

    // SPEC-0003-R46
    #[test]
    fn a_question_keeps_its_number_when_one_before_it_is_not_asked() {
        let question = |kind, target| DeskQuestion {
            kind,
            text: "text".to_string(),
            language: "en",
            answer: seeky_eval::AnswerUnit::Family,
            targets: vec![target],
            evidence: None,
        };
        let questions = [
            question(QueryKind::Name, 0),
            question(QueryKind::Name, 1),
            question(QueryKind::Title, 2),
        ];
        let address = |path: &str| ("root".to_string(), path.to_string());
        // The searched index has no `a`, so it numbers `b` and `c` otherwise.
        let from = [address("a"), address("b"), address("c")];
        let index = [address("b"), address("c")];

        let asked = to_ask(&questions, |targets| find_again(targets, &from, &index));

        let found: Vec<_> = asked
            .iter()
            .map(|asked| (asked.question.kind, asked.number, asked.targets.as_slice()))
            .collect();
        assert_eq!(
            found,
            [
                (QueryKind::Name, 2, [0].as_slice()),
                (QueryKind::Title, 1, [1].as_slice())
            ]
        );
    }

    // SPEC-0003-R46
    #[test]
    fn a_language_with_few_files_is_joined_with_the_others() {
        let shares = |languages: &[(&str, u64)]| {
            let languages = languages
                .iter()
                .map(|(name, files)| (name.to_string(), *files))
                .collect();
            language_shares(&languages).into_iter().collect::<Vec<_>>()
        };
        let named = |name: &str, share: f64| (name.to_string(), share);

        assert_eq!(
            shares(&[("de", 19), ("en", 20), ("fr", 1), ("pt", 40)]),
            [named("en", 0.25), named("other", 0.25), named("pt", 0.5)]
        );
        // Three decimals.
        assert_eq!(
            shares(&[("en", 20), ("pt", 40)]),
            [named("en", 0.333), named("pt", 0.667)]
        );
    }

    #[test]
    fn the_shares_count_the_first_and_the_first_ten() {
        let found = score(&[Some(1), Some(2), Some(10), Some(11), None]);

        assert_eq!(found.questions, 5);
        assert!((found.shares.first - 0.2).abs() < 1e-12);
        assert!((found.shares.in_first_ten - 0.6).abs() < 1e-12);
        assert!((found.shares.mrr_10 - (1.0 + 0.5 + 0.1) / 5.0).abs() < 1e-12);
    }

    #[test]
    fn the_mean_of_the_kinds_weighs_each_kind_the_same() {
        let query = |kind, place| Place {
            kind,
            number: 1,
            place,
            ms: None,
        };
        let found = results(&[
            query(QueryKind::Name, Some(1)),
            query(QueryKind::Name, Some(1)),
            query(QueryKind::Name, Some(1)),
            query(QueryKind::Title, None),
        ]);

        assert!((found.all.shares.first - 0.75).abs() < 1e-12);
        assert!((found.mean_of_kinds.first - 0.5).abs() < 1e-12);
    }
}
