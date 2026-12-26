//! `seeky-bench desk-questions`: questions made from the files of a corpus,
//! each with its known target, and questions that no file answers
//! (SPEC-0004-R31, R32). `sdc_generator judgments draft` reads the output.
//!
//! Nothing of the text of a question is printed or put in an error.

use crate::corpus::{self, BenchPaths, CorpusKind};
use crate::desk_questions::{
    DEFAULT_QUESTION_SEED, DeskFile, DeskQuestion, DeskSource, FileKind, count_per_kind,
    in_one_place, long_words, make_questions, text_key, value_changes,
};
use crate::{Failure, Result, parse_flags, perf};
use seeky_engine::extraction::class_of;
use seeky_eval::{AnswerUnit, Passage, QueryKind, SdcCorpus, load_sdc_corpus};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// For each changed value that is asked for, this many more questions of each
/// kind are made: only a part of them has a value that can be changed.
const SPARE_PER_CHANGE: usize = 3;

/// One document of the corpus, as the maker reads it.
struct CorpusFile<'a> {
    id: &'a str,
    family: u64,
    stem: &'a str,
    extension: String,
    folders: Vec<&'a str>,
    recognized: bool,
    language: Option<&'a str>,
    bytes: u64,
    passage_ids: Vec<&'a str>,
    passages: Vec<&'a str>,
    /// The application reads files with this extension, so an index has it.
    is_read: bool,
}

#[derive(Deserialize)]
struct Metadata<'a> {
    #[serde(borrow)]
    format: &'a str,
    #[serde(borrow)]
    languages: Vec<&'a str>,
    content_sha256: &'a str,
    byte_count: u64,
}

/// The documents in the order of their IDs; the number of a file is its place.
struct CorpusFiles<'a>(Vec<CorpusFile<'a>>);

impl<'a> CorpusFiles<'a> {
    fn new(corpus: &'a SdcCorpus) -> Result<Self> {
        let mut passages: BTreeMap<&str, Vec<&Passage>> = BTreeMap::new();
        for passage in corpus.passages.values() {
            passages
                .entry(&passage.document_id)
                .or_default()
                .push(passage);
        }
        let mut files = Vec::with_capacity(corpus.documents.len());
        for document in corpus.documents.values() {
            let wrong = |what: &str| Failure::dataset(format!("{}: {what}", document.id));
            let metadata = Metadata::deserialize(&document.metadata)
                .map_err(|error| wrong(&format!("unreadable metadata: {error}")))?;
            let (folders, name) = document
                .relative_path
                .strip_prefix("files/")
                .and_then(|path| path.rsplit_once('/'))
                .ok_or_else(|| wrong("the file is in no root of the corpus"))?;
            // The first one is the root that the application indexes.
            let folders: Vec<&str> = folders.split('/').collect();
            if !matches!(folders[0], "documents" | "code") {
                return Err(wrong("the file is in no root of the corpus"));
            }
            let name = Path::new(name);
            let stem = name
                .file_stem()
                .and_then(std::ffi::OsStr::to_str)
                .ok_or_else(|| wrong("the file has no name"))?;
            let family = metadata
                .content_sha256
                .get(..16)
                .and_then(|start| u64::from_str_radix(start, 16).ok())
                .ok_or_else(|| wrong("content_sha256 is no SHA-256"))?;
            let mut own = passages.remove(document.id.as_str()).unwrap_or_default();
            own.sort_by_key(|passage| passage.start_utf8);
            files.push(CorpusFile {
                id: &document.id,
                family,
                stem,
                extension: name
                    .extension()
                    .and_then(std::ffi::OsStr::to_str)
                    .unwrap_or("")
                    .to_ascii_lowercase(),
                folders,
                recognized: matches!(metadata.format, "scanned-pdf" | "scanned-image"),
                language: metadata
                    .languages
                    .first()
                    .copied()
                    .filter(|language| *language != "und"),
                bytes: metadata.byte_count,
                passage_ids: own.iter().map(|passage| passage.id.as_str()).collect(),
                passages: own.iter().map(|passage| passage.text.as_str()).collect(),
                is_read: class_of(name).is_some(),
            });
        }
        Ok(Self(files))
    }
}

impl DeskSource for CorpusFiles<'_> {
    fn visit(&self, each: &mut dyn FnMut(&DeskFile<'_>)) -> Result<()> {
        for (number, file) in (0..).zip(&self.0) {
            each(&DeskFile {
                number,
                family: file.family,
                kind: FileKind::of_extension(&file.extension),
                stem: file.stem,
                extension: &file.extension,
                folders: &file.folders,
                recognized: file.recognized,
                language: file.language,
                bytes: file.bytes,
                passages: &file.passages,
                may_be_asked_about: file.is_read,
            });
        }
        Ok(())
    }
}

/// One line of `--missing`: a subject that a person or a model says no file is
/// about.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Missing {
    text: String,
    language: String,
}

fn read_missing(path: &Path) -> Result<Vec<Missing>> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| Failure::dataset(format!("cannot read --missing: {error}")))?;
    text.lines()
        .zip(1..)
        .map(|(line, number)| {
            let wrong = |what: &str| Failure::dataset(format!("--missing line {number}: {what}"));
            // The message of the parser may quote the line.
            let row: Missing = serde_json::from_str(line)
                .map_err(|_| wrong("not an object with a text and a language"))?;
            if long_words(&row.text).is_empty() || row.language.trim().is_empty() {
                return Err(wrong(
                    "it needs a language and a word of three letters or more",
                ));
            }
            Ok(row)
        })
        .collect()
}

#[derive(Serialize)]
struct Output<'a> {
    schema_version: u32,
    kind: &'static str,
    corpus_id: &'a str,
    corpus_hash: &'a str,
    seed: &'a str,
    per_kind: usize,
    questions: Vec<Question<'a>>,
    without_answer: Vec<WithoutAnswer>,
}

#[derive(Serialize)]
struct Question<'a> {
    kind: QueryKind,
    text: &'a str,
    language: &'static str,
    answer: AnswerUnit,
    target_document_ids: Vec<&'a str>,
    evidence: Option<Evidence<'a>>,
}

#[derive(Serialize)]
struct Evidence<'a> {
    document_id: &'a str,
    passage_id: &'a str,
}

#[derive(Serialize)]
struct WithoutAnswer {
    reason: &'static str,
    text: String,
    language: String,
}

fn question<'a>(files: &CorpusFiles<'a>, made: &'a DeskQuestion) -> Question<'a> {
    let file = |number: u32| &files.0[number as usize];
    let mut targets: Vec<&str> = made.targets.iter().map(|number| file(*number).id).collect();
    targets.sort_unstable();
    Question {
        kind: made.kind,
        text: &made.text,
        language: made.language,
        answer: made.answer,
        target_document_ids: targets,
        evidence: made.evidence.map(|(number, passage)| Evidence {
            document_id: file(number).id,
            passage_id: file(number).passage_ids[passage],
        }),
    }
}

/// What to ask of the files: first the words of each missing subject, then the
/// new value of each change. Returns the questions without an answer.
fn without_answer(
    files: &CorpusFiles<'_>,
    missing: Vec<Missing>,
    spare: &[&DeskQuestion],
    changed: usize,
    seed: &str,
) -> Result<Vec<WithoutAnswer>> {
    let changes = value_changes(spare, seed);
    if missing.is_empty() && changes.is_empty() {
        return Ok(Vec::new());
    }
    let sought: Vec<Vec<&str>> = missing
        .iter()
        .map(|row| long_words(&row.text))
        .chain(changes.iter().map(|change| vec![change.word.as_str()]))
        .collect();
    let found = in_one_place(files, &sought)?;
    let (answered, taken) = found.split_at(missing.len());
    if let Some(at) = answered.iter().position(|found| *found) {
        return Err(Failure::dataset(format!(
            "--missing line {}: a file has all words of the question",
            at + 1
        )));
    }

    let mut result = Vec::new();
    let mut used = HashSet::new();
    let mut texts = HashSet::new();
    for (change, taken) in changes.iter().zip(taken) {
        if result.len() == changed {
            break;
        }
        if !taken && !used.contains(&change.question) && texts.insert(text_key(&change.text)) {
            used.insert(change.question);
            result.push(WithoutAnswer {
                reason: "value_changed",
                text: change.text.clone(),
                language: change.language.to_string(),
            });
        }
    }
    result.extend(missing.into_iter().map(|row| WithoutAnswer {
        reason: "subject_missing",
        text: row.text,
        language: row.language,
    }));
    Ok(result)
}

/// Write the file whole or not at all.
fn write_whole(path: &Path, value: &Output<'_>) -> Result<()> {
    let failed = |error: std::io::Error| Failure::report(format!("cannot write --output: {error}"));
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| Failure::report(format!("cannot serialize the questions: {error}")))?;
    text.push('\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temporary, text)
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|error| {
            // Best effort: the error of the write is the one to report.
            let _ = std::fs::remove_file(&temporary);
            failed(error)
        })
}

pub(crate) fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let parsed = parse_flags(
        args,
        &[
            "--corpus",
            "--per-kind",
            "--output",
            "--seed",
            "--missing",
            "--changed",
        ],
    )?;
    let id = parsed.required("--corpus")?;
    let per_kind =
        perf::parse_positive("--per-kind", parsed.required("--per-kind")?, 100_000)? as usize;
    let output = Path::new(parsed.required("--output")?);
    let seed = parsed.value("--seed").unwrap_or(DEFAULT_QUESTION_SEED);
    let changed = match parsed.value("--changed") {
        Some(value) => value
            .parse()
            .ok()
            .filter(|changed| *changed <= 100_000)
            .ok_or_else(|| Failure::usage("--changed must be in 0..=100000"))?,
        None => 0_usize,
    };
    let missing = match parsed.value("--missing") {
        Some(path) => read_missing(Path::new(path))?,
        None => Vec::new(),
    };

    let resolved = corpus::resolve(paths, id, true)?;
    if resolved.kind != CorpusKind::Sdc {
        return Err(Failure::usage("desk-questions reads an SDC corpus"));
    }
    let corpus =
        load_sdc_corpus(&resolved.root).map_err(|error| Failure::dataset(error.to_string()))?;
    let files = CorpusFiles::new(&corpus)?;
    let made = make_questions(&files, per_kind, seed)?;
    // The maker takes one wording for each file and kind, so the questions to
    // change come from a larger set: those that the set does not have.
    let more = if changed == 0 {
        Vec::new()
    } else {
        make_questions(&files, per_kind + changed * SPARE_PER_CHANGE, seed)?
    };
    let asked: HashSet<u64> = made.iter().map(|q| text_key(&q.text)).collect();
    let spare: Vec<&DeskQuestion> = more
        .iter()
        .filter(|q| matches!(q.kind, QueryKind::CodeNumber | QueryKind::Data))
        .filter(|q| !asked.contains(&text_key(&q.text)))
        .collect();
    let without = without_answer(&files, missing, &spare, changed, seed)?;

    let result = Output {
        schema_version: 1,
        kind: "desk_questions",
        corpus_id: &corpus.corpus_id,
        corpus_hash: &corpus.corpus_hash,
        seed,
        per_kind,
        questions: made.iter().map(|made| question(&files, made)).collect(),
        without_answer: without,
    };
    write_whole(output, &result)?;

    for (kind, count) in count_per_kind(&made) {
        println!("{}: {count}", kind.as_str());
    }
    for reason in ["value_changed", "subject_missing"] {
        let count = result
            .without_answer
            .iter()
            .filter(|row| row.reason == reason)
            .count();
        println!("without answer, {reason}: {count}");
    }
    Ok(())
}
