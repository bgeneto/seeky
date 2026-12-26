//! `seeky-bench desk-check` (SPEC-0003-R46 and R48): how often a file of an
//! index of a person is found with words that come from it, for each kind of
//! question, before and after a change of the ranking.
//!
//! It searches a scratch copy of the index as the application does. Its record
//! is shown to others, so it holds numbers only: no question, title, name,
//! path, or text leaves the process, also not in a message or a log.
//!
//! Exact copies are found by the hash of the text. A file without text is a
//! family of its own: an index has no hash of the bytes.

use crate::artifact::ArtifactDir;
use crate::corpus::BenchPaths;
use crate::desk_questions::{
    DeskFile, DeskProportions, DeskQuestion, DeskSource, FileKind, count_per_kind, make_questions,
    proportions,
};
use crate::engine::EngineAdapter;
use crate::environment::{self, RunConfig};
use crate::private_index::{
    self, QuietPanics, SCRATCH_NAME, ScratchIndex, refuse_live_folder, refuse_live_index,
    refuse_repository, unsaid,
};
use crate::{Failure, Result};
use seeky_engine::{Engine, RootCoverage, SearchOptions, SearchRequest};
use seeky_eval::{
    CommitInfo, ComparisonReport, EvaluationConfiguration, EvaluationResult, IndexReaders,
    LanguageSlice, QueryContext, QueryKind, Split, SystemInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The number of results that the application asks for
/// (`apps/desktop/src/search/resultLimit.ts`).
pub const SEARCH_LIMIT: usize = 24;
/// The seed of the questions when none is given.
pub const DEFAULT_QUESTION_SEED: &str = "sdc-desk-v1";
const DEFAULT_PER_KIND: usize = 200;
const MOST_PER_KIND: usize = 1000;
const RECORD: &str = "desk-check.json";
const SUMMARY: &str = "summary.md";
const RECORD_KIND: &str = "desk_check";
const SCHEMA: u32 = 1;
/// A text for the first search of a run with a model. It is no question of the
/// index.
const PROBE: &str = "the report of the last meeting";
/// Searches that run at the same time; none of them is timed here. The engine
/// has places for four (SPEC-0002-R34), and a search gives its place back a
/// moment after its last list, so two never find it full.
const SEARCHES_AT_ONCE: usize = 2;
/// How long a run waits until the store has counted its vectors.
const COUNT_LIMIT: Duration = Duration::from_secs(600);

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
}

#[derive(Serialize)]
struct IndexSummary {
    files: u64,
    passages: u64,
    vectors: u64,
    language_shares: BTreeMap<String, f64>,
}

#[derive(Serialize)]
struct Questions {
    digest: String,
    seed: String,
    per_kind: usize,
    made: BTreeMap<QueryKind, usize>,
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
            ],
        )?;
        let index = PathBuf::from(parsed.required("--index")?);
        let output = PathBuf::from(parsed.required("--output")?);
        let baseline = parsed.value("--baseline").map(PathBuf::from);
        refuse_live_index(&index)?;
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
        Ok(Self {
            index,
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

    progress("copying the index");
    let mut scratch = ScratchIndex::copy(&options.index, &options.output)?;
    progress("opening the copy");
    let adapter = scratch.open(&options.config)?;
    let record = measure(adapter, &options, profile.as_ref(), commit)?;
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
    Ok(())
}

/// Ask the questions of the index in the engine of its copy.
fn measure(
    adapter: &EngineAdapter,
    options: &Options,
    profile: Option<&Value>,
    commit: Option<CommitInfo>,
) -> Result<Record> {
    let engine = adapter.engine();
    if options.config.semantic {
        progress("checking the vectors");
        require_vectors(adapter)?;
    }
    let source = IndexSource {
        engine,
        seen: RefCell::default(),
    };
    progress("reading the files");
    let found = proportions(&source)?;
    let seen = source.seen.take();
    progress(&format!(
        "{} files with {} passages",
        found.files, found.passages
    ));
    progress("making the questions");
    let questions = make_questions(&source, options.per_kind, &options.seed)?;
    if questions.is_empty() {
        return Err(Failure::dataset(
            "NO_QUESTIONS: the files of the index give no question",
        ));
    }
    progress(&format!("{} questions made", questions.len()));
    let digest = digest(&questions)?;

    let system = adapter
        .measured_system(&options.config, None, seen.readers)
        .map_err(|failure| unsaid("the search of the copy cannot be named", failure))?
        .info;
    // A baseline that cannot be compared stops the run before it searches.
    if let Some(baseline) = &options.baseline {
        if baseline.questions.digest != digest {
            return Err(Failure::report(
                "STATS_INPUT_MISMATCH: the two runs do not have the same questions",
            ));
        }
        crate::gate::same_search(
            &baseline.system,
            &system,
            options.allow_config_change.as_deref(),
        )?;
    }

    let queries = ask(adapter, &questions, &seen.documents)?;
    let comparison = options
        .baseline
        .as_ref()
        .map(|baseline| {
            compare(
                baseline,
                &digest,
                &questions,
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
            files: found.files,
            passages: found.passages,
            vectors: u64::try_from(vectors).unwrap_or_default(),
            language_shares: seen
                .languages
                .iter()
                .map(|(language, files)| (language.clone(), share(*files, found.files)))
                .collect(),
        },
        questions: Questions {
            digest,
            seed: options.seed.clone(),
            per_kind: options.per_kind,
            made: count_per_kind(&questions),
        },
        result: results(&queries),
        queries,
        proportions: beside(&found, profile),
        comparison,
    })
}

/// A run with a model measures the application only when each passage has a
/// vector and the model of the run made them.
fn require_vectors(adapter: &EngineAdapter) -> Result<()> {
    let engine = adapter.engine();
    let unreadable = |_| Failure::engine("cannot count the vectors of the copy");
    let passages = engine.status().map_err(unreadable)?.counts.chunks;
    if passages == 0 {
        return Ok(());
    }
    let started = Instant::now();
    let roots = loop {
        let roots = engine.semantic_coverage().map_err(unreadable)?;
        if !roots.iter().any(|root| root.counting) {
            break roots;
        }
        if started.elapsed() > COUNT_LIMIT {
            return Err(Failure::engine(
                "INDEX_INCOMPATIBLE: the store has not finished to count its vectors",
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let passages = u64::try_from(passages).unwrap_or_default();
    if let Some((embedded, owed)) = missing_vectors(passages, &roots) {
        return Err(Failure::engine(format!(
            "INDEX_INCOMPATIBLE: {embedded} of {owed} passages of the index have vectors, and a \
             run with a model needs all of them; copy an index with all its vectors, or name a \
             --config with `\"semantic\": false`"
        )));
    }
    if engine.ranking_config().candidate.dense == 0 {
        return Ok(());
    }
    if search(adapter, PROBE)?.response.semantic_used {
        return Ok(());
    }
    let embedded: u64 = roots.iter().map(|root| root.passages_embedded).sum();
    Err(Failure::engine(format!(
        "INDEX_INCOMPATIBLE: no query vector fits the {embedded} vectors of the index: the model \
         of this run did not make them, or no model is loaded (SEEKY_MODEL_DIR, SEEKY_ORT_LIB)"
    )))
}

/// The passages with a vector, and those that owe one, where one is missing. A
/// file can leave passages without a vector on purpose; they are not owed.
/// `passages` are all of the index.
fn missing_vectors(passages: u64, roots: &[RootCoverage]) -> Option<(u64, u64)> {
    let embedded: u64 = roots.iter().map(|root| root.passages_embedded).sum();
    if roots.iter().any(|root| root.generation_id.is_none()) {
        return Some((embedded, passages));
    }
    let owed: u64 = roots.iter().map(|root| root.passages_total).sum();
    (embedded < owed).then_some((embedded, owed))
}

/// One search, as the application makes it.
fn search(adapter: &EngineAdapter, query: &str) -> Result<seeky_engine::SearchOutcome> {
    let request = SearchRequest {
        query: query.to_string(),
        limit: Some(SEARCH_LIMIT),
    };
    adapter
        .final_list(&request, SearchOptions::default())
        .map_err(|failure| unsaid("a search in the copy failed", failure))
}

/// Ask each question.
fn ask(
    adapter: &EngineAdapter,
    questions: &[DeskQuestion],
    documents: &HashMap<String, u32>,
) -> Result<Vec<Place>> {
    let next = AtomicUsize::new(0);
    let asked = AtomicUsize::new(0);
    let ask_some = || {
        let mut found = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(question) = questions.get(at) else {
                return Ok(found);
            };
            let list = search(adapter, &question.text)
                .inspect_err(|_| next.store(questions.len(), Ordering::Relaxed))?;
            let hits = list.response.hits.iter().map(|hit| hit.doc_id.as_str());
            found.push((at, place(hits, documents, &question.targets)));
            let asked = asked.fetch_add(1, Ordering::Relaxed) + 1;
            if asked.is_multiple_of(200) || asked == questions.len() {
                progress(&format!("{asked} of {} asked", questions.len()));
            }
        }
    };
    let mut places = vec![None; questions.len()];
    std::thread::scope(|scope| {
        let searches: Vec<_> = (0..SEARCHES_AT_ONCE)
            .map(|_| scope.spawn(ask_some))
            .collect();
        for search in searches {
            let found: Result<Vec<_>> = search
                .join()
                .unwrap_or_else(|_| Err(Failure::engine("a search in the copy stopped")));
            for (at, place) in found? {
                places[at] = place;
            }
        }
        Ok(())
    })?;

    let mut numbers: BTreeMap<QueryKind, u32> = BTreeMap::new();
    Ok(questions
        .iter()
        .zip(places)
        .map(|(question, place)| {
            let number = numbers.entry(question.kind).or_default();
            *number += 1;
            Place {
                kind: question.kind,
                number: *number,
                place,
            }
        })
        .collect())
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

// ---------------------------------------------------------------------------
// the files of the index
// ---------------------------------------------------------------------------

/// What one walk over the files saw besides what it gave to the maker.
#[derive(Default)]
struct Seen {
    languages: BTreeMap<String, u64>,
    /// The `doc_id` of a search to the number of the file.
    documents: HashMap<String, u32>,
    /// What the index has read, as far as its passages show it.
    readers: IndexReaders,
}

/// The files of the open copy, one at a time.
struct IndexSource<'a> {
    engine: &'a Engine,
    seen: RefCell<Seen>,
}

impl DeskSource for IndexSource<'_> {
    fn visit(&self, each: &mut dyn FnMut(&DeskFile<'_>)) -> Result<()> {
        let mut seen = Seen::default();
        let mut too_many = false;
        self.engine
            .visit_indexed_files(&mut |file| {
                let Ok(number) = u32::try_from(file.file_id) else {
                    too_many = true;
                    return ControlFlow::Break(());
                };
                let passages: Vec<&str> = file.passages.iter().map(String::as_str).collect();
                // Without text there is no hash that says which files are
                // equal.
                let text_hash = file
                    .content_hash
                    .as_deref()
                    .filter(|_| passages.iter().any(|passage| !passage.trim().is_empty()))
                    .and_then(|hash| u64::from_str_radix(hash.get(..16)?, 16).ok());
                let (above, name) = file
                    .relative_path
                    .rsplit_once('/')
                    .unwrap_or(("", &file.relative_path));
                let folders: Vec<&str> = std::iter::once(file.root_name.as_str())
                    .chain(above.split('/'))
                    .filter(|folder| !folder.is_empty())
                    .collect();
                let stem = Path::new(name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(name);
                each(&DeskFile {
                    number,
                    family: text_hash.unwrap_or(u64::from(number)),
                    kind: FileKind::of_extension(&file.extension),
                    stem,
                    extension: &file.extension,
                    folders: &folders,
                    recognized: file.recognized,
                    language: file.language.as_deref(),
                    bytes: u64::try_from(file.bytes).unwrap_or_default(),
                    passages: &passages,
                });
                *seen
                    .languages
                    .entry(language_name(file.language.as_deref()))
                    .or_default() += 1;
                private_index::note_readers(&mut seen.readers, &file);
                if let Some(document) = &file.document_id {
                    seen.documents.insert(document.clone(), number);
                }
                ControlFlow::Continue(())
            })
            .map_err(|_| Failure::engine("cannot read the files of the copy"))?;
        if too_many {
            return Err(Failure::engine("the index has too many files"));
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
fn evaluation(
    digest: &str,
    questions: &[DeskQuestion],
    places: impl Iterator<Item = Place>,
) -> EvaluationResult {
    let mut per_query = BTreeMap::new();
    let mut query_contexts = BTreeMap::new();
    for (question, query) in questions.iter().zip(places) {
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

/// Compare the run with the places of the baseline, question by question.
fn compare(
    baseline: &Baseline,
    digest: &str,
    questions: &[DeskQuestion],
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
    for query in queries {
        let Some(&place) = held.get(&(query.kind, query.number)) else {
            return Err(Failure::report(
                "STATS_INPUT_MISMATCH: the baseline does not have each question",
            ));
        };
        // No place is worse than each place.
        let order = |place: Option<u32>| place.unwrap_or(u32::MAX);
        match order(query.place).cmp(&order(place)) {
            std::cmp::Ordering::Less => moves.better += 1,
            std::cmp::Ordering::Greater => moves.worse += 1,
            std::cmp::Ordering::Equal => moves.same += 1,
        }
        before.push(Place { place, ..*query });
    }
    let comparison = seeky_eval::compare(
        &evaluation(digest, questions, before.into_iter()),
        &evaluation(digest, questions, queries.iter().copied()),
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
    let _ = writeln!(
        text,
        "# desk-check\n\n{} files, {} passages, {} vectors. Seed `{}`, questions `{}`.\n",
        index.files, index.passages, index.vectors, record.questions.seed, record.questions.digest
    );
    let _ = writeln!(text, "Searched with {}.\n", named_search(&record.system));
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
    fn a_passage_without_a_vector_is_missing_unless_it_is_left_out_on_purpose() {
        let root =
            |generation, total, embedded| RootCoverage::new("r", generation, total, embedded);

        // 12 passages, of which 2 are left out on purpose.
        assert_eq!(missing_vectors(12, &[root(Some(1), 10, 10)]), None);
        assert_eq!(
            missing_vectors(12, &[root(Some(1), 8, 8), root(Some(1), 4, 3)]),
            Some((11, 12))
        );
        // No vectors at all: each passage owes one.
        assert_eq!(missing_vectors(12, &[root(None, 0, 0)]), Some((0, 12)));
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
