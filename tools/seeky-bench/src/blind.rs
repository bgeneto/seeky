//! `seeky-bench blind` (SPEC-0003-R47, R48): the person who owns an index sees
//! two lists for each of his searches, without knowing which one is new, and
//! says which one is better. It guards against numbers that rise while the
//! search gets worse.
//!
//! Nothing here derives `Debug`, and no message has a query, a title, or a
//! path: the data are those of a person.

use crate::corpus::BenchPaths;
use crate::engine::{EngineAdapter, relative_path};
use crate::environment::{self, RunConfig};
use crate::private_index::{
    self, QuietPanics, ScratchIndex, refuse_live_index, refuse_repository, unsaid,
};
use crate::{Failure, Parsed, Result, parse_flags, perf};
use seeky_engine::{
    ComponentRole, ComponentStatus, SearchHit, SearchOptions, SearchRequest, SearchResponse,
};
use seeky_eval::{CommitInfo, SystemInfo};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, RandomState};
use std::path::Path;

const SCHEMA_VERSION: u32 = 1;
const LISTS_KIND: &str = "blind_lists";
const KEY_KIND: &str = "blind_key";
const ANSWERS_KIND: &str = "blind_answers";
/// Files in each list, when `--depth` does not say.
const DEFAULT_DEPTH: usize = 20;
/// The most results that a user of the application can see.
const MAX_DEPTH: u64 = 50;
const PAGE: &str = include_str!("blind.html");

/// The lists of one system, as `--lists` writes them.
#[derive(Serialize, Deserialize)]
struct Lists {
    schema_version: u32,
    kind: String,
    generated_at: String,
    commit: CommitInfo,
    system: SystemInfo,
    index: IndexSize,
    depth: usize,
    queries: Vec<QueryList>,
}

#[derive(Serialize, Deserialize)]
struct IndexSize {
    files: i64,
    passages: i64,
    vectors: i64,
}

#[derive(Serialize, Deserialize)]
struct QueryList {
    id: String,
    kind: Option<String>,
    text: String,
    files: Vec<FileList>,
}

/// A file of a list, at the place of its first hit.
#[derive(Serialize, Deserialize)]
struct FileList {
    /// The indexed folder.
    folder: String,
    /// The path below it, with `/`.
    path: String,
    title: String,
    extension: String,
    hits: Vec<Passage>,
}

#[derive(Serialize, Deserialize)]
struct Passage {
    start: i64,
    end: i64,
    page: Option<i64>,
    snippet: String,
}

/// What the page holds. Nothing of it names a system.
#[derive(Serialize)]
struct PageData<'a> {
    id: &'a str,
    equal: usize,
    pairs: Vec<PagePair<'a>>,
}

#[derive(Serialize)]
struct PagePair<'a> {
    query: &'a str,
    left: Vec<Row<'a>>,
    right: Vec<Row<'a>>,
}

/// One hit, as the result row of the application shows it.
#[derive(Serialize)]
struct Row<'a> {
    title: &'a str,
    extension: &'a str,
    folder: String,
    page: Option<i64>,
    snippet: &'a str,
}

/// What `--score` needs besides the answers.
#[derive(Serialize, Deserialize)]
struct Key {
    schema_version: u32,
    kind: String,
    page: String,
    equal_lists: usize,
    equal_lists_by_kind: BTreeMap<String, usize>,
    pairs: Vec<KeyPair>,
    baseline: System,
    candidate: System,
}

#[derive(Serialize, Deserialize)]
struct KeyPair {
    number: usize,
    id: String,
    kind: Option<String>,
    candidate: Side,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Left,
    Right,
}

/// A system as its lists name it.
#[derive(Serialize, Deserialize)]
struct System {
    generated_at: String,
    commit: CommitInfo,
    system: SystemInfo,
    index: IndexSize,
}

#[derive(Deserialize)]
struct Answers {
    schema_version: u32,
    kind: String,
    page: String,
    answers: Vec<Given>,
}

#[derive(Deserialize)]
struct Given {
    number: usize,
    answer: String,
}

/// Run one of the three forms of `blind`.
pub(crate) fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let _quiet = QuietPanics::set();
    let has = |flag: &str| args.iter().any(|argument| argument == flag);
    if has("--score") {
        score(&parse_flags(args, &["--score", "--key"])?)
    } else if has("--baseline") || has("--candidate") {
        pairs(&parse_flags(
            args,
            &["--baseline", "--candidate", "--output"],
        )?)
    } else {
        let flags = ["--index", "--queries", "--lists", "--config", "--depth"];
        lists(paths, &parse_flags(args, &flags)?)
    }
}

// ---------------------------------------------------------------------------
// the lists of one system
// ---------------------------------------------------------------------------

fn lists(paths: &BenchPaths, parsed: &Parsed) -> Result<()> {
    let index = Path::new(parsed.required("--index")?);
    let queries = Path::new(parsed.required("--queries")?);
    let target = Path::new(parsed.required("--lists")?);
    refuse_live_index(index)?;
    refuse_repository(target, "--lists")?;
    let depth = match parsed.value("--depth") {
        Some(value) => perf::parse_positive("--depth", value, MAX_DEPTH)? as usize,
        None => DEFAULT_DEPTH,
    };
    let config = match parsed.value("--config") {
        Some(path) => environment::load_run_config(Path::new(path))?,
        None => private_index::application(),
    };
    let mut queries = read_queries(queries)?;
    let commit = crate::commit_info(&paths.root)?;

    let folder = match target.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let mut scratch = ScratchIndex::copy(index, folder)?;
    let adapter = scratch.open(&config)?;
    let (system, size) = measure(adapter, &config, depth, &mut queries)?;
    scratch.close()?;

    let lists = Lists {
        schema_version: SCHEMA_VERSION,
        kind: LISTS_KIND.to_string(),
        generated_at: environment::rfc3339_now(),
        commit,
        system,
        index: size,
        depth,
        queries,
    };
    write_file(target, &json(&lists)?, "--lists")?;
    println!("blind: wrote the lists of {} queries", lists.queries.len());
    Ok(())
}

/// Ask each query as the application does, and give the system and the size
/// of its index.
fn measure(
    adapter: &EngineAdapter,
    config: &RunConfig,
    depth: usize,
    queries: &mut [QueryList],
) -> Result<(SystemInfo, IndexSize)> {
    let engine = adapter.engine();
    // The application searches by words alone when it has no model. Lists of
    // that kind would look like those of the application.
    let no_model = engine.component_routing().iter().any(|entry| {
        entry.role == ComponentRole::QueryEmbedding && entry.status == ComponentStatus::NotInstalled
    });
    if config.semantic && no_model {
        return Err(Failure::engine(
            "no text model: name its pack in SEEKY_MODEL_DIR, or set `semantic` to false in a \
             --config file",
        ));
    }
    let system = adapter
        .measured_system(config, None, private_index::readers(engine)?)
        .map_err(|failure| unsaid("the system of the run cannot be named", failure))?
        .info;
    let unreadable = |_| Failure::engine("the index cannot be read");
    let counts = engine.status().map_err(unreadable)?.counts;
    let mut roots: Vec<(String, String)> = engine
        .list_roots()
        .map_err(unreadable)?
        .into_iter()
        .map(|root| {
            let prefix = root.path.replace('\\', "/");
            (prefix.trim_end_matches('/').to_string(), root.path)
        })
        .collect();
    // A folder inside another indexed folder names its files itself.
    roots.sort_by_key(|(prefix, _)| Reverse(prefix.len()));

    let total = queries.len();
    for (number, query) in queries.iter_mut().enumerate() {
        let request = SearchRequest {
            query: query.text.clone(),
            // More than any depth: the engine lowers it to the most that a
            // user of the application can choose.
            limit: Some(crate::DEFAULT_LIMIT),
        };
        let outcome = adapter
            .final_list(&request, SearchOptions::default())
            .map_err(|failure| {
                unsaid(&format!("search {} of {total} failed", number + 1), failure)
            })?;
        query.files = by_file(outcome.response, &roots, depth)?;
    }
    let size = IndexSize {
        files: counts.documents,
        passages: counts.chunks,
        vectors: counts.embeddings,
    };
    Ok((system, size))
}

/// The first `depth` files of a list, each with its hits.
fn by_file(
    response: SearchResponse,
    roots: &[(String, String)],
    depth: usize,
) -> Result<Vec<FileList>> {
    let mut files: Vec<FileList> = Vec::new();
    for hit in response.hits {
        let (folder, path) = place(&hit, roots)?;
        let passage = Passage {
            start: hit.start,
            end: hit.end,
            page: hit.page,
            snippet: hit.snippet,
        };
        let known = files
            .iter()
            .position(|file| file.folder == folder && file.path == path);
        match known {
            Some(at) => files[at].hits.push(passage),
            None if files.len() < depth => files.push(FileList {
                folder,
                path,
                title: hit.title,
                extension: hit.ext,
                hits: vec![passage],
            }),
            None => {}
        }
    }
    Ok(files)
}

/// The indexed folder of a hit, and its path below it.
fn place(hit: &SearchHit, roots: &[(String, String)]) -> Result<(String, String)> {
    roots
        .iter()
        .find_map(|(prefix, folder)| {
            let below = relative_path(&hit.path, &[(prefix.clone(), String::new())])?;
            Some((folder.clone(), below))
        })
        .ok_or_else(|| Failure::engine("a result is outside every indexed folder"))
}

/// The queries of a `.jsonl` set, or of a text file with one in each line.
fn read_queries(path: &Path) -> Result<Vec<QueryList>> {
    #[derive(Deserialize)]
    struct Row {
        #[serde(rename = "_id")]
        id: String,
        text: String,
        kind: Option<String>,
    }
    let text = read_text(path, "--queries")?;
    let jsonl = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"));
    let mut queries = Vec::new();
    let mut lines_of = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if line.trim().is_empty() {
            continue;
        }
        let row = if jsonl {
            serde_json::from_str::<Row>(line)
                .ok()
                .filter(|row| !row.text.trim().is_empty())
                .ok_or_else(|| {
                    Failure::dataset(format!(
                        "--queries line {number} is not a query with `_id` and `text`"
                    ))
                })?
        } else {
            Row {
                id: number.to_string(),
                text: line.trim().to_string(),
                kind: None,
            }
        };
        if let Some(first) = lines_of.insert(row.id.clone(), number) {
            return Err(Failure::dataset(format!(
                "--queries lines {first} and {number} have the same ID"
            )));
        }
        queries.push(QueryList {
            id: row.id,
            kind: row.kind,
            text: row.text,
            files: Vec::new(),
        });
    }
    if queries.is_empty() {
        return Err(Failure::dataset("--queries has no query"));
    }
    Ok(queries)
}

// ---------------------------------------------------------------------------
// the page
// ---------------------------------------------------------------------------

fn pairs(parsed: &Parsed) -> Result<()> {
    let baseline = Path::new(parsed.required("--baseline")?);
    let candidate = Path::new(parsed.required("--candidate")?);
    let output = Path::new(parsed.required("--output")?);
    refuse_repository(baseline, "--baseline")?;
    refuse_repository(candidate, "--candidate")?;
    refuse_repository(output, "--output")?;
    let key_path = output.join("key.json");
    if key_path.exists() {
        return Err(Failure::usage(
            "--output has a page already, and its answers need its key: name another folder",
        ));
    }
    let baseline = read_lists(baseline, "--baseline")?;
    let candidate = read_lists(candidate, "--candidate")?;
    let questions = |lists: &Lists| -> Vec<(String, String)> {
        lists
            .queries
            .iter()
            .map(|query| (query.id.clone(), query.text.clone()))
            .collect()
    };
    if baseline.depth != candidate.depth || questions(&baseline) != questions(&candidate) {
        return Err(Failure::dataset(
            "the two lists are not of the same queries at the same depth",
        ));
    }

    // Keys from the random source of the system, for this page only: no query
    // and no seed decides a side.
    let random = RandomState::new();
    let name = RandomState::new();
    let page = format!("{:016x}{:016x}", name.hash_one(0_u8), name.hash_one(1_u8));
    let mut shown = Vec::new();
    let mut key_pairs = Vec::new();
    let mut equal_lists = 0;
    let mut equal_lists_by_kind = BTreeMap::new();
    for (before, after) in baseline.queries.iter().zip(&candidate.queries) {
        if same_list(&before.files, &after.files) {
            equal_lists += 1;
            if let Some(kind) = &before.kind {
                *equal_lists_by_kind.entry(kind.clone()).or_insert(0) += 1;
            }
            continue;
        }
        let number = shown.len() + 1;
        let (side, left, right) = if random.hash_one(number) & 1 == 0 {
            (Side::Left, after, before)
        } else {
            (Side::Right, before, after)
        };
        shown.push(PagePair {
            query: &before.text,
            left: rows(&left.files),
            right: rows(&right.files),
        });
        key_pairs.push(KeyPair {
            number,
            id: before.id.clone(),
            kind: before.kind.clone(),
            candidate: side,
        });
    }
    let data = PageData {
        id: &page,
        equal: equal_lists,
        pairs: shown,
    };
    let html = render(&data)?;
    let key = Key {
        schema_version: SCHEMA_VERSION,
        kind: KEY_KIND.to_string(),
        page: page.clone(),
        equal_lists,
        equal_lists_by_kind,
        pairs: key_pairs,
        baseline: system(baseline),
        candidate: system(candidate),
    };
    write_file(&key_path, &json(&key)?, "--output")?;
    write_file(&output.join("pairs.html"), &html, "--output")?;
    println!(
        "blind: wrote pairs.html and key.json: {} pairs, {equal_lists} equal lists",
        key.pairs.len()
    );
    Ok(())
}

fn read_lists(path: &Path, flag: &str) -> Result<Lists> {
    let lists: Lists = read_json(path, flag)?;
    require_file(&lists.kind, lists.schema_version, LISTS_KIND, flag)?;
    let ids: BTreeSet<&str> = lists
        .queries
        .iter()
        .map(|query| query.id.as_str())
        .collect();
    if ids.len() != lists.queries.len() {
        return Err(Failure::dataset(format!(
            "{flag} has two queries with the same ID"
        )));
    }
    Ok(lists)
}

fn system(lists: Lists) -> System {
    System {
        generated_at: lists.generated_at,
        commit: lists.commit,
        system: lists.system,
        index: lists.index,
    }
}

/// Whether two lists have the same files in the same order with the same
/// passages. Another snippet of the same passage does not count.
fn same_list(one: &[FileList], other: &[FileList]) -> bool {
    let passages =
        |file: &FileList| -> Vec<_> { file.hits.iter().map(|hit| (hit.start, hit.end)).collect() };
    one.len() == other.len()
        && one.iter().zip(other).all(|(one, other)| {
            one.folder == other.folder && one.path == other.path && passages(one) == passages(other)
        })
}

fn rows(files: &[FileList]) -> Vec<Row<'_>> {
    files
        .iter()
        .flat_map(|file| {
            file.hits.iter().map(|hit| Row {
                title: &file.title,
                extension: &file.extension,
                folder: shown_folder(&file.folder, &file.path),
                page: hit.page,
                snippet: &hit.snippet,
            })
        })
        .collect()
}

/// The folder that the application shows under a title, as `parentPath` in
/// `apps/desktop/src/lib/paths.ts` gives it: the last two folders of the path.
fn shown_folder(folder: &str, below: &str) -> String {
    let windows = !folder.starts_with('/') && folder.contains('\\');
    let separators: &[char] = if windows { &['\\', '/'] } else { &['/'] };
    let path = format!("{}/{below}", folder.trim_end_matches(separators));
    let mut parts: Vec<&str> = path.split(separators).collect();
    parts.pop();
    let first = parts.len().saturating_sub(2);
    parts[first..].join(if windows { "\\" } else { "/" })
}

/// The page with its data. The data are JSON in which no text of a file can
/// end the script element or start markup.
fn render(data: &PageData<'_>) -> Result<String> {
    let mut escaped = serde_json::to_string(data)
        .map_err(|_| Failure::report("cannot serialize the data of the page"))?;
    // Outside the strings of JSON, none of these characters occurs.
    for (character, escape) in [
        ('<', "\\u003c"),
        ('>', "\\u003e"),
        ('&', "\\u0026"),
        ('\u{2028}', "\\u2028"),
        ('\u{2029}', "\\u2029"),
    ] {
        escaped = escaped.replace(character, escape);
    }
    // The data go in last, so that nothing in them is replaced.
    Ok(PAGE
        .replace("{{NONCE}}", data.id)
        .replace("{{DATA}}", &escaped))
}

// ---------------------------------------------------------------------------
// the totals
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Tally {
    shown: usize,
    answered: usize,
    candidate: usize,
    baseline: usize,
    same: usize,
    equal: usize,
}

impl Tally {
    fn lines(&self, name: &str) -> String {
        let preferred = self.candidate + self.baseline;
        let p = sign_test(self.candidate, self.baseline);
        let p = if p < 0.0001 {
            "p < 0.0001".to_string()
        } else {
            format!("p = {p:.4}")
        };
        format!(
            "{name}\n  pairs shown: {}\n  answered: {}\n  candidate better: {}\n  \
             baseline better: {}\n  the same: {}\n  equal lists, not shown: {}\n  by luck alone \
             (two-sided sign test, {preferred} pairs): {p}",
            self.shown, self.answered, self.candidate, self.baseline, self.same, self.equal
        )
    }
}

fn score(parsed: &Parsed) -> Result<()> {
    let answers = Path::new(parsed.required("--score")?);
    let key = Path::new(parsed.required("--key")?);
    refuse_repository(answers, "--score")?;
    refuse_repository(key, "--key")?;
    let answers: Answers = read_json(answers, "--score")?;
    let key: Key = read_json(key, "--key")?;
    require_file(&key.kind, key.schema_version, KEY_KIND, "--key")?;
    require_file(
        &answers.kind,
        answers.schema_version,
        ANSWERS_KIND,
        "--score",
    )?;
    if answers.page != key.page {
        return Err(Failure::dataset("the answers are of another page"));
    }
    let mut given = BTreeMap::new();
    for answer in &answers.answers {
        if !key.pairs.iter().any(|pair| pair.number == answer.number) {
            return Err(Failure::dataset("an answer has an unknown pair number"));
        }
        let choice = match answer.answer.as_str() {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "same" => None,
            _ => {
                return Err(Failure::dataset(
                    "an answer is not `left`, `right`, or `same`",
                ));
            }
        };
        if given.insert(answer.number, choice).is_some() {
            return Err(Failure::dataset("a pair has two answers"));
        }
    }

    let mut total = Tally {
        equal: key.equal_lists,
        ..Tally::default()
    };
    let mut kinds: BTreeMap<&str, Tally> = BTreeMap::new();
    for (kind, equal) in &key.equal_lists_by_kind {
        kinds.entry(kind).or_default().equal = *equal;
    }
    for pair in &key.pairs {
        let count = |tally: &mut Tally| {
            tally.shown += 1;
            let Some(choice) = given.get(&pair.number) else {
                return;
            };
            tally.answered += 1;
            match choice {
                Some(side) if *side == pair.candidate => tally.candidate += 1,
                Some(_) => tally.baseline += 1,
                None => tally.same += 1,
            }
        };
        count(&mut total);
        if let Some(kind) = &pair.kind {
            count(kinds.entry(kind).or_default());
        }
    }
    println!("{}", total.lines("all questions"));
    for (kind, tally) in kinds {
        println!("{}", tally.lines(&format!("kind {kind}")));
    }
    Ok(())
}

/// How likely a split at least this uneven is when each system is as likely to
/// be preferred (two-sided sign test, exact). The terms are added as
/// logarithms, so that many pairs do not end in zero.
fn sign_test(one: usize, other: usize) -> f64 {
    let pairs = one + other;
    let mut term = -(pairs as f64) * std::f64::consts::LN_2;
    let mut tail = 0.0;
    for count in 0..=one.min(other) {
        tail += term.exp();
        term += ((pairs - count) as f64 / (count + 1) as f64).ln();
    }
    (2.0 * tail).min(1.0)
}

// ---------------------------------------------------------------------------
// files
// ---------------------------------------------------------------------------

fn read_text(path: &Path, flag: &str) -> Result<String> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        Failure::dataset(format!("cannot read the file of {flag}: {}", error.kind()))
    })?;
    // Editors of Windows put a mark at the start of a file.
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_string)
        .unwrap_or(text))
}

fn read_json<T: DeserializeOwned>(path: &Path, flag: &str) -> Result<T> {
    // The words of the parser can quote the file.
    serde_json::from_str(&read_text(path, flag)?).map_err(|error| {
        Failure::dataset(format!(
            "the file of {flag} is not one that `blind` reads (line {}, column {})",
            error.line(),
            error.column()
        ))
    })
}

fn require_file(kind: &str, version: u32, expected: &str, flag: &str) -> Result<()> {
    if kind == expected && version == SCHEMA_VERSION {
        return Ok(());
    }
    Err(Failure::dataset(format!(
        "the file of {flag} is not `{expected}` of schema version {SCHEMA_VERSION}"
    )))
}

fn json(value: &impl Serialize) -> Result<String> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|_| Failure::report("cannot serialize an output of `blind`"))?;
    text.push('\n');
    Ok(text)
}

/// Write a file whole or not at all.
fn write_file(path: &Path, text: &str, flag: &str) -> Result<()> {
    let failure = |error: std::io::Error| {
        Failure::report(format!("cannot write into {flag}: {}", error.kind()))
    };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failure)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    std::fs::write(&temporary, text)
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            failure(error)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(value: f64, expected: f64) {
        assert!((value - expected).abs() < 1e-9, "{value} and {expected}");
    }

    #[test]
    fn the_sign_test_is_exact_and_two_sided() {
        near(sign_test(10, 0), 2.0 / 1024.0);
        near(sign_test(0, 10), 2.0 / 1024.0);
        near(sign_test(12, 6), 2.0 * 31_180.0 / 262_144.0);
        near(sign_test(5, 5), 1.0);
        near(sign_test(0, 0), 1.0);
        near(sign_test(1, 0), 1.0);
        // Far beyond the smallest number of a plain product.
        assert!(sign_test(3_000, 1_000) < 1e-200);
        near(sign_test(2_000, 2_000), 1.0);
    }

    #[test]
    fn a_row_shows_the_folder_as_the_application_does() {
        assert_eq!(shown_folder(r"C:\Desk\Home", "car/a.txt"), r"Home\car");
        assert_eq!(shown_folder(r"C:\", "a.txt"), "C:");
        assert_eq!(shown_folder("/home/desk", "a.txt"), "home/desk");
        assert_eq!(shown_folder("/", "a.txt"), "");
    }
}
