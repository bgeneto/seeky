//! SPEC-0003 R47 and R48: `blind` shows the lists of two systems side by side
//! without saying which is new. Every list and index here is synthetic. No test
//! needs Node or a browser; the script of the page runs where Node is.

#![allow(clippy::unwrap_used)]

use seeky_bench::private_index::{APP_IDENTIFIER, SCRATCH_NAME, ScratchIndex};
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchOptions, SearchRequest,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `seeky-bench blind` with `args`, as a process. `home` is where the folders
/// of the user are, and no model or pack is named.
fn blind_command(home: Option<&Path>, args: &[&dyn AsRef<std::ffi::OsStr>]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seeky-bench"));
    command.arg("blind");
    for argument in args {
        command.arg(argument.as_ref());
    }
    for variable in [
        "SEEKY_MODEL_DIR",
        "SEEKY_RERANK_DIR",
        "SEEKY_OCR_DIR",
        "SEEKY_BENCH_INDEX_TRACE",
        "SEEKY_BENCH_ROOT",
    ] {
        command.env_remove(variable);
    }
    if let Some(home) = home {
        command
            .env("APPDATA", home.join("roaming"))
            .env("LOCALAPPDATA", home.join("local"))
            .env("USERPROFILE", home)
            .env("HOME", home)
            .env("XDG_DATA_HOME", home.join("xdg"));
    }
    command
}

fn blind_at(home: Option<&Path>, args: &[&dyn AsRef<std::ffi::OsStr>]) -> Output {
    blind_command(home, args).output().unwrap()
}

fn blind(args: &[&dyn AsRef<std::ffi::OsStr>]) -> Output {
    blind_at(None, args)
}

fn succeeded(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// The message of a command that failed with `code`.
fn failed(output: &Output, code: i32) -> String {
    let message = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(output.status.code(), Some(code), "{message}");
    message
}

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

/// The data folder of a closed index of the files in `work/corpus`.
fn index(work: &Path, files: &[(&str, &str)]) -> PathBuf {
    let data = work.join("data");
    index_at(work, &data, files);
    data
}

/// The same in `data`. Made in its place: Windows refuses to move a folder
/// while any program, such as a virus scanner, reads a file in it.
fn index_at(work: &Path, data: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        write(&work.join("corpus").join(name), text);
    }
    let config = EngineConfig {
        data_dir: data.to_path_buf(),
        resource_dir: None,
    };
    let engine = Engine::open_without_model(config, Arc::new(NoopEvents)).unwrap();
    engine.add_root(&work.join("corpus")).unwrap();
    engine.index_path(&work.join("corpus")).unwrap();
    engine.shutdown_and_wait().unwrap();
}

const SMALL: [(&str, &str); 3] = [
    (
        "home/lease.txt",
        "The lease of the house runs for twelve months.",
    ),
    (
        "home/garden.txt",
        "Notes about the garden and the roof of the house.",
    ),
    ("car.txt", "The car goes to the workshop in March."),
];

fn small_index(work: &Path) -> PathBuf {
    index(work, &SMALL)
}

/// A configuration without a model, so that the test needs none.
fn lexical(work: &Path) -> PathBuf {
    let path = work.join("lexical.json");
    write(
        &path,
        r#"{"schema_version": 1, "name": "lexical", "backend": "cpu", "semantic": false}"#,
    );
    path
}

/// The hash of every file below `folder`, by its path.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.insert(path.clone(), Vec::new());
                folders.push(path);
            } else {
                let hash = Sha256::digest(std::fs::read(&path).unwrap()).to_vec();
                files.insert(path, hash);
            }
        }
    }
    files
}

/// A file of a list: its path below the indexed folder, its title, and the
/// start of each of its passages.
fn file(path: &str, title: &str, starts: &[i64]) -> Value {
    let hits: Vec<Value> = starts
        .iter()
        .map(|start| {
            json!({"start": start, "end": start + 100, "page": null,
                   "snippet": format!("snippet of {title} at {start}")})
        })
        .collect();
    json!({"folder": "/synthetic/desk", "path": path, "title": title,
           "extension": "txt", "hits": hits})
}

fn query(id: &str, kind: Option<&str>, text: &str, files: &[Value]) -> Value {
    json!({"id": id, "kind": kind, "text": text, "files": files})
}

/// A file of lists. `mark` is in each field that names its system, so that a
/// page that names a system holds it.
fn lists(mark: char, year: u16, queries: &[Value]) -> Value {
    let digits = |length: usize| mark.to_string().repeat(length);
    json!({
        "schema_version": 1,
        "kind": "blind_lists",
        "generated_at": format!("{year}-02-03T04:05:06Z"),
        "commit": {"sha": digits(40), "dirty": false},
        "system": {
            "system_id": digits(8),
            "config_hash": digits(64),
            "models": [{"id": format!("model-{}", digits(6)), "task": "embedding",
                        "variant": "v", "sha256": digits(64), "provider": "cpu"}],
            "provider": "cpu",
        },
        "index": {"files": 3, "passages": 4, "vectors": 0},
        "depth": 20,
        "queries": queries,
    })
}

/// `count` queries whose two lists are in another order.
fn differing(count: usize) -> (Vec<Value>, Vec<Value>) {
    (1..=count)
        .map(|number| {
            let id = format!("q{number}");
            let text = format!("question {number}");
            let first = file("a.txt", &format!("first {number}"), &[0]);
            let second = file("b.txt", &format!("second {number}"), &[0]);
            (
                query(&id, None, &text, &[first.clone(), second.clone()]),
                query(&id, None, &text, &[second, first]),
            )
        })
        .unzip()
}

/// Run `blind --baseline --candidate --output` over two files of lists, and
/// return the page and the key.
fn pairs(work: &Path, name: &str, baseline: &Value, candidate: &Value) -> (String, Value) {
    let before = work.join(format!("{name}-earlier.json"));
    let after = work.join(format!("{name}-later.json"));
    write(&before, &baseline.to_string());
    write(&after, &candidate.to_string());
    let output = work.join(name);
    succeeded(&blind(&[
        &"--baseline",
        &before,
        &"--candidate",
        &after,
        &"--output",
        &output,
    ]));
    (
        std::fs::read_to_string(output.join("pairs.html")).unwrap(),
        read_json(&output.join("key.json")),
    )
}

/// The data that the page holds.
fn data(page: &str) -> Value {
    let (_, rest) = page
        .split_once(r#"<script type="application/json" id="data">"#)
        .unwrap();
    let (json, _) = rest.split_once("</script>").unwrap();
    serde_json::from_str(json).unwrap()
}

/// The page without its data and without the identifier that is new each time.
fn frame(page: &str) -> String {
    let id = data(page)["id"].as_str().unwrap().to_string();
    let (start, rest) = page
        .split_once(r#"<script type="application/json" id="data">"#)
        .unwrap();
    let (_, end) = rest.split_once("</script>").unwrap();
    format!("{start}{end}").replace(&id, "ID")
}

fn side_of_candidate(key: &Value, index: usize) -> &str {
    key["pairs"][index]["candidate"].as_str().unwrap()
}

fn other(side: &str) -> &'static str {
    if side == "left" { "right" } else { "left" }
}

// ---------------------------------------------------------------------------
// the page
// ---------------------------------------------------------------------------

// SPEC-0003-R47
#[test]
fn blind_pairs_hide_which_side_is_new() {
    let work = tempfile::tempdir().unwrap();
    let (mut earlier, mut later) = differing(40);
    for row in earlier.iter_mut().chain(&mut later) {
        row["kind"] = json!("kind-of-the-question");
    }
    let baseline = lists('b', 2031, &earlier);
    let candidate = lists('c', 2032, &later);

    let (page, key) = pairs(work.path(), "one", &baseline, &candidate);
    let (swapped, swapped_key) = pairs(work.path(), "two", &candidate, &baseline);

    for page in [&page, &swapped] {
        // The identifier is random and can hold "2031" by chance, about
        // once in 560 runs of this test.
        let id = data(page)["id"].as_str().unwrap().to_string();
        let lower = page.replace(&id, "").to_lowercase();
        for word in [
            "baseline",
            "candidate",
            "bbbbbbbb",
            "cccccccc",
            "2031",
            "2032",
            "model-",
            "kind-of-the-question",
            "one-earlier",
            "one-later",
            "two-earlier",
            "two-later",
            // A row shows the last two folders, not the whole path.
            "/synthetic/desk",
            "a.txt",
        ] {
            assert!(!lower.contains(word), "the page holds `{word}`");
        }
    }

    // The same page around the data, and the same shape of the data.
    assert_eq!(frame(&page), frame(&swapped));
    let (shown, shown_swapped) = (data(&page), data(&swapped));
    for (index, row) in later.iter().enumerate() {
        let pair = &shown["pairs"][index];
        let twin = &shown_swapped["pairs"][index];
        assert_eq!(pair["query"], row["text"]);
        assert_eq!(twin["query"], row["text"]);
        assert_eq!(key["pairs"][index]["id"], row["id"]);
        assert_eq!(key["pairs"][index]["number"], index + 1);
        let new = side_of_candidate(&key, index);
        let new_swapped = side_of_candidate(&swapped_key, index);
        // With the key, each side shows the rows of its own file in both
        // pages: the later list is the candidate of one and the baseline of
        // the other.
        assert_eq!(pair[new], twin[other(new_swapped)]);
        assert_eq!(pair[other(new)], twin[new_swapped]);
        assert_eq!(pair[new][0]["title"], row["files"][0]["title"]);
        assert_eq!(pair[new][0]["folder"], "synthetic/desk");
        assert_eq!(
            pair[new][0]["snippet"],
            row["files"][0]["hits"][0]["snippet"]
        );
    }

    // Each side gets the candidate, and another page draws again. Forty equal
    // draws have a chance of one in 10^12.
    let sides = |key: &Value| -> Vec<String> {
        (0..40)
            .map(|index| side_of_candidate(key, index).to_string())
            .collect()
    };
    let drawn: BTreeSet<String> = sides(&key).into_iter().collect();
    assert_eq!(drawn.len(), 2);
    let (again, again_key) = pairs(work.path(), "three", &baseline, &candidate);
    assert_ne!(sides(&key), sides(&again_key));
    assert_ne!(data(&page)["id"], data(&again)["id"]);
    assert_eq!(key["page"], data(&page)["id"]);

    // The key names both systems as their lists do.
    assert_eq!(key["baseline"]["commit"], baseline["commit"]);
    assert_eq!(key["candidate"]["commit"], candidate["commit"]);
    assert_eq!(
        key["candidate"]["system"]["system_id"],
        candidate["system"]["system_id"]
    );
    assert_eq!(key["baseline"]["generated_at"], baseline["generated_at"]);
    assert_eq!(key["pairs"][0]["kind"], "kind-of-the-question");
}

/// The page can be opened from a disk and asks for nothing.
#[test]
fn the_page_allows_no_request_and_needs_no_other_file() {
    let work = tempfile::tempdir().unwrap();
    let (earlier, later) = differing(1);
    let (page, _) = pairs(
        work.path(),
        "page",
        &lists('b', 2031, &earlier),
        &lists('c', 2032, &later),
    );

    let id = data(&page)["id"].as_str().unwrap().to_string();
    let policy = format!(
        "content=\"default-src 'none'; script-src 'nonce-{id}'; style-src 'nonce-{id}'; \
         base-uri 'none'; form-action 'none'\""
    );
    assert!(page.contains(&policy));
    for outside in ["http:", "https:", "src=", "href=", "@import", "url("] {
        assert!(!page.contains(outside), "the page has `{outside}`");
    }
}

#[test]
fn equal_lists_are_counted_and_not_shown() {
    let work = tempfile::tempdir().unwrap();
    let a = |start| file("a.txt", "a", &[start]);
    let b = || file("b.txt", "b", &[0]);
    let mut moved = a(0);
    moved["folder"] = json!("/synthetic/other");
    let mut reworded = a(0);
    reworded["hits"][0]["snippet"] = json!("another snippet of the same passage");
    let kind = Some("name");
    let earlier = [
        query("same", kind, "equal one", &[a(0), b()]),
        query("snippet", None, "equal two", &[a(0)]),
        query("order", kind, "other order", &[a(0), b()]),
        query("passage", None, "other passage", &[a(0)]),
        query("folder", None, "other folder", &[a(0)]),
        query("more", None, "one passage more", &[a(0)]),
        query("less", None, "one file less", &[a(0), b()]),
    ];
    let later = [
        query("same", kind, "equal one", &[a(0), b()]),
        query("snippet", None, "equal two", &[reworded]),
        query("order", kind, "other order", &[b(), a(0)]),
        query("passage", None, "other passage", &[a(7)]),
        query("folder", None, "other folder", &[moved]),
        query(
            "more",
            None,
            "one passage more",
            &[file("a.txt", "a", &[0, 200])],
        ),
        query("less", None, "one file less", &[a(0)]),
    ];

    let (page, key) = pairs(
        work.path(),
        "equal",
        &lists('b', 2031, &earlier),
        &lists('c', 2032, &later),
    );

    assert_eq!(key["equal_lists"], 2);
    assert_eq!(key["equal_lists_by_kind"], json!({"name": 1}));
    assert_eq!(data(&page)["equal"], 2);
    let shown = data(&page)["pairs"].as_array().unwrap().len();
    assert_eq!(shown, 5);
    assert!(!page.contains("equal one") && !page.contains("equal two"));
}

#[test]
fn lists_of_other_questions_or_depth_are_refused() {
    let work = tempfile::tempdir().unwrap();
    let (earlier, later) = differing(2);
    let baseline = lists('b', 2031, &earlier);
    let good = lists('c', 2032, &later);

    let mut other_text = good.clone();
    other_text["queries"][1]["text"] = json!("a secret other question");
    let mut other_id = good.clone();
    other_id["queries"][1]["id"] = json!("q9");
    let mut fewer = good.clone();
    fewer["queries"].as_array_mut().unwrap().pop();
    let mut deeper = good.clone();
    deeper["depth"] = json!(30);
    let mut not_lists = good.clone();
    not_lists["kind"] = json!("blind_key");
    let mut future = good.clone();
    future["schema_version"] = json!(2);

    let before = work.path().join("before.json");
    write(&before, &baseline.to_string());
    for (number, candidate) in [other_text, other_id, fewer, deeper, not_lists, future]
        .into_iter()
        .enumerate()
    {
        let after = work.path().join(format!("after-{number}.json"));
        write(&after, &candidate.to_string());
        let output = work.path().join(format!("out-{number}"));
        let message = failed(
            &blind(&[
                &"--baseline",
                &before,
                &"--candidate",
                &after,
                &"--output",
                &output,
            ]),
            3,
        );
        assert!(!message.contains("question"), "{message}");
        assert!(!output.exists(), "case {number}");
    }

    // A file that is not JSON: the message has no words of it.
    let broken = work.path().join("broken.json");
    write(&broken, r#"{"schema_version": "a secret word"}"#);
    let message = failed(
        &blind(&[
            &"--baseline",
            &before,
            &"--candidate",
            &broken,
            &"--output",
            &work.path().join("out"),
        ]),
        3,
    );
    assert!(!message.contains("secret"), "{message}");
}

/// A new page would replace the key that the answers to the first one need.
#[test]
fn a_page_with_a_key_is_not_replaced() {
    let work = tempfile::tempdir().unwrap();
    let (earlier, later) = differing(1);
    let baseline = lists('b', 2031, &earlier);
    let candidate = lists('c', 2032, &later);
    let (_, key) = pairs(work.path(), "out", &baseline, &candidate);

    let message = failed(
        &blind(&[
            &"--baseline",
            &work.path().join("out-earlier.json"),
            &"--candidate",
            &work.path().join("out-later.json"),
            &"--output",
            &work.path().join("out"),
        ]),
        2,
    );

    assert!(message.contains("key"), "{message}");
    assert_eq!(read_json(&work.path().join("out/key.json")), key);
}

const HOSTILE: &str =
    "</script><img src=x onerror=alert(1)>\" ' \\ \u{2028}\u{2029} &lt; <!-- <script> {{DATA}}";

#[test]
fn a_hostile_title_stays_text() {
    let work = tempfile::tempdir().unwrap();
    let mut hostile = file("a.txt", HOSTILE, &[0]);
    hostile["hits"][0]["snippet"] = json!(HOSTILE);
    hostile["extension"] = json!("<b>");
    let (page, _) = pairs(
        work.path(),
        "hostile",
        &lists('b', 2031, &[query("q", None, HOSTILE, &[hostile.clone()])]),
        &lists('c', 2032, &[query("q", None, HOSTILE, &[])]),
    );

    // The two script elements of the page, and nothing that the data adds.
    assert_eq!(page.matches("<script").count(), 2);
    assert_eq!(page.matches("</script>").count(), 2);
    assert!(!page.contains("<img") && !page.contains("<!--") && !page.contains("<b>"));
    assert!(!page.contains('\u{2028}') && !page.contains('\u{2029}'));
    let pair = &data(&page)["pairs"][0];
    assert_eq!(pair["query"], HOSTILE);
    let rows = if pair["left"].as_array().unwrap().is_empty() {
        &pair["right"]
    } else {
        &pair["left"]
    };
    assert_eq!(rows[0]["title"], HOSTILE);
    assert_eq!(rows[0]["snippet"], HOSTILE);
    assert_eq!(rows[0]["extension"], "<b>");
}

// ---------------------------------------------------------------------------
// the answers
// ---------------------------------------------------------------------------

fn answers(page: &Value, given: &[(usize, &str)]) -> Value {
    let given: Vec<Value> = given
        .iter()
        .map(|(number, answer)| json!({"number": number, "answer": answer}))
        .collect();
    json!({"schema_version": 1, "kind": "blind_answers", "page": page, "answers": given})
}

fn score(work: &Path, out: &str, answers: &Value) -> Output {
    let path = work.join("answers.json");
    write(&path, &answers.to_string());
    blind(&[
        &"--score",
        &path,
        &"--key",
        &work.join(out).join("key.json"),
    ])
}

/// Ten pairs of kind `name`, six of kind `content`, three without a kind, and
/// one equal list of each kind.
fn kinds() -> (Vec<Value>, Vec<Value>) {
    let (mut earlier, mut later) = differing(19);
    for (number, (first, second)) in earlier.iter_mut().zip(&mut later).enumerate() {
        let kind = match number {
            0..=9 => json!("name"),
            10..=15 => json!("content"),
            _ => Value::Null,
        };
        first["kind"] = kind.clone();
        second["kind"] = kind;
    }
    for (id, kind) in [("e1", Some("name")), ("e2", Some("content")), ("e3", None)] {
        let row = query(id, kind, "an equal list", &[file("a.txt", "a", &[0])]);
        earlier.push(row.clone());
        later.push(row);
    }
    (earlier, later)
}

// SPEC-0003-R47
#[test]
fn blind_scores_answers_with_the_key() {
    let work = tempfile::tempdir().unwrap();
    let (earlier, later) = kinds();
    let (_, key) = pairs(
        work.path(),
        "out",
        &lists('b', 2031, &earlier),
        &lists('c', 2032, &later),
    );
    // By name: the candidate is better each time. By content: the baseline is
    // better twice, four are the same. Without a kind: one of each, and one
    // pair without an answer.
    let choose = |number: usize| -> Option<&str> {
        let new = side_of_candidate(&key, number - 1);
        match number {
            1..=10 | 17 => Some(if new == "left" { "left" } else { "right" }),
            11 | 12 | 18 => Some(other(new)),
            13..=16 => Some("same"),
            _ => None,
        }
    };
    let given: Vec<(usize, &str)> = (1..=19)
        .filter_map(|number| choose(number).map(|answer| (number, answer)))
        .collect();

    let text = succeeded(&score(work.path(), "out", &answers(&key["page"], &given)));

    // 11 of 14 with a preference: 2 * (1 + 14 + 91 + 364) / 2^14.
    let expected = "\
all questions
  pairs shown: 19
  answered: 18
  candidate better: 11
  baseline better: 3
  the same: 4
  equal lists, not shown: 3
  by luck alone (two-sided sign test, 14 pairs): p = 0.0574
kind content
  pairs shown: 6
  answered: 6
  candidate better: 0
  baseline better: 2
  the same: 4
  equal lists, not shown: 1
  by luck alone (two-sided sign test, 2 pairs): p = 0.5000
kind name
  pairs shown: 10
  answered: 10
  candidate better: 10
  baseline better: 0
  the same: 0
  equal lists, not shown: 1
  by luck alone (two-sided sign test, 10 pairs): p = 0.0020
";
    assert_eq!(text.replace("\r\n", "\n"), expected);
}

#[test]
fn answers_of_another_page_are_refused() {
    let work = tempfile::tempdir().unwrap();
    let (earlier, later) = differing(2);
    let baseline = lists('b', 2031, &earlier);
    let candidate = lists('c', 2032, &later);
    let (_, key) = pairs(work.path(), "out", &baseline, &candidate);
    let (_, other_key) = pairs(work.path(), "another", &baseline, &candidate);
    let page = &key["page"];

    for (case, wrong) in [
        ("another page", answers(&other_key["page"], &[(1, "left")])),
        ("an unknown number", answers(page, &[(3, "left")])),
        ("number zero", answers(page, &[(0, "left")])),
        (
            "one number twice",
            answers(page, &[(1, "left"), (1, "same")]),
        ),
        (
            "an unknown answer",
            answers(page, &[(1, "a secret answer")]),
        ),
        ("a key", other_key.clone()),
    ] {
        let message = failed(&score(work.path(), "out", &wrong), 3);
        assert!(!message.contains("secret"), "{case}: {message}");
    }
    succeeded(&score(work.path(), "out", &answers(page, &[])));
}

// ---------------------------------------------------------------------------
// the script of the page
// ---------------------------------------------------------------------------

/// A document with no more than the script of the page asks of it. It answers
/// three pairs, goes back, changes one, and saves; then it loads again.
const HARNESS: &str = r#"
"use strict";
const fs = require("fs");
const vm = require("vm");
const [, , path, language, storage] = process.argv;
const html = fs.readFileSync(path, "utf8");
const data = /<script type="application\/json" id="data">([\s\S]*?)<\/script>/.exec(html)[1];
const script = /<script nonce="[0-9a-f]+">([\s\S]*?)<\/script>/.exec(html)[1];
const kept = new Map();
const saved = [];
const blobs = new Map();

function load() {
  const byId = new Map();
  const keys = [];
  function element(tag) {
    return {
      tag, children: [], attributes: {}, listeners: {}, textContent: "", hidden: false,
      append(...more) { this.children.push(...more); },
      replaceChildren(...more) { this.children = more; },
      setAttribute(name, value) { this.attributes[name] = String(value); },
      getAttribute(name) { return this.attributes[name]; },
      addEventListener(type, call) { this.listeners[type] = call; },
      // `detail` counts the clicks of a double click; the keyboard gives 0.
      click(detail = 0) {
        if (this.download) saved.push(blobs.get(this.href));
        if (this.listeners.click) this.listeners.click({ detail });
      },
      focus() {},
    };
  }
  const document = {
    documentElement: element("html"),
    getElementById(id) {
      if (!byId.has(id)) byId.set(id, element("div"));
      return byId.get(id);
    },
    createElement: element,
    addEventListener(type, call) { if (type === "keydown") keys.push(call); },
  };
  document.getElementById("data").textContent = data;
  vm.runInNewContext(script, {
    document,
    navigator: { language },
    window: { scrollTo() {} },
    localStorage: {
      getItem(key) { if (storage === "blocked") throw new Error("blocked"); return kept.has(key) ? kept.get(key) : null; },
      setItem(key, value) { if (storage === "blocked") throw new Error("blocked"); kept.set(key, String(value)); },
    },
    Blob: class { constructor(parts) { this.text = parts.join(""); } },
    URL: {
      createObjectURL(blob) { const url = "blob:" + blobs.size; blobs.set(url, blob.text); return url; },
      revokeObjectURL() {},
    },
    setTimeout(call) { call(); },
  });
  const text = (id) => {
    const walk = (node) => [node.textContent, ...node.children.flatMap(walk)];
    return walk(document.getElementById(id)).filter(Boolean);
  };
  // Whether the page stopped what the browser would do with the key.
  const press = (key, more = {}) => {
    let prevented = false;
    keys.forEach((call) => call({ key, preventDefault() { prevented = true; }, ...more }));
    return prevented;
  };
  const click = (id, detail = 1) => document.getElementById(id).click(detail);
  return { document, text, press, click };
}

const page = load();
const first = {
  language: page.document.documentElement.lang,
  heading: page.text("heading"),
  query: page.text("query"),
  left: page.text("left"),
  right: page.text("right"),
  notice: page.document.getElementById("notice").textContent,
};
page.press("1", { ctrlKey: true });
page.press("ArrowLeft", { altKey: true });
page.press("ArrowDown");
page.press("x");
// The second click of a double click, on each kind of button that moves.
for (const id of ["answer-left", "answer-same", "answer-right", "next"]) page.click(id, 2);
const untouched = page.text("heading");
// The browser clicks a focused button again while Enter is held.
const stopped = [
  page.press("Enter", { repeat: true }),
  page.press(" ", { repeat: true }),
  page.press("Enter"),
  page.press(" "),
];
page.press("1");
page.press("ArrowRight");
page.press("3");
page.click("previous");
page.click("previous");
page.press("2");
page.click("save");
const again = load();
again.click("save");
process.stdout.write(JSON.stringify({
  first, untouched, stopped,
  saved: saved.map((file) => JSON.parse(file)),
  reloaded: again.text("heading"),
  progress: again.text("progress"),
}));
"#;

fn node() -> bool {
    Command::new("node").arg("--version").output().is_ok()
}

fn run_script(work: &Path, page: &Path, language: &str, storage: &str) -> Value {
    let harness = work.join("harness.js");
    write(&harness, HARNESS);
    let output = Command::new("node")
        .arg(&harness)
        .arg(page)
        .args([language, storage])
        .output()
        .unwrap();
    serde_json::from_str(&succeeded(&output)).unwrap()
}

#[test]
fn the_script_of_the_page_keeps_and_saves_answers_only() {
    if !node() {
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let (mut earlier, mut later) = differing(4);
    for rows in [&mut earlier, &mut later] {
        rows[0]["text"] = json!(HOSTILE);
        rows[0]["files"][0]["title"] = json!(HOSTILE);
    }
    let (html, key) = pairs(
        work.path(),
        "out",
        &lists('b', 2031, &earlier),
        &lists('c', 2032, &later),
    );
    let page = work.path().join("out/pairs.html");

    let run = run_script(work.path(), &page, "en-GB", "kept");

    assert_eq!(run["first"]["language"], "en");
    assert_eq!(run["first"]["heading"], json!(["Search 1 of 4"]));
    assert_eq!(run["first"]["query"], json!([HOSTILE]));
    for side in ["left", "right"] {
        let shown = run["first"][side].as_array().unwrap();
        assert!(shown.contains(&json!(HOSTILE)), "{side}");
        assert!(shown.contains(&json!("TXT")), "{side}");
        assert!(shown.contains(&json!("synthetic/desk")), "{side}");
    }
    assert_eq!(run["first"]["notice"], "");
    // A key with a modifier, the key that scrolls, another key, and the second
    // click of a double click answer nothing.
    assert_eq!(run["untouched"], json!(["Search 1 of 4"]));
    // A held Enter or Space is one click; a single press stays one.
    assert_eq!(run["stopped"], json!([true, true, false, false]));
    // Pairs 1 to 3 got left, right, same; then pair 2 was changed to right
    // again after two steps back.
    let answers = answers(&key["page"], &[(1, "left"), (2, "right"), (3, "same")]);
    assert_eq!(run["saved"][0], answers);
    assert_eq!(run["saved"][1], answers, "after a new load");
    assert_eq!(run["reloaded"], json!(["Search 4 of 4"]));
    assert_eq!(run["progress"], json!(["3 of 4 answered"]));
    for word in ["question", "first", "second"] {
        assert!(!run["saved"].to_string().contains(word));
    }
    assert!(html.contains("answers.json"));

    let blocked = run_script(work.path(), &page, "pt-BR", "blocked");
    assert_eq!(blocked["first"]["language"], "pt");
    assert_eq!(blocked["first"]["heading"], json!(["Busca 1 de 4"]));
    assert_ne!(blocked["first"]["notice"], "");
    assert_eq!(blocked["saved"][0], answers);
}

// ---------------------------------------------------------------------------
// the lists of an index
// ---------------------------------------------------------------------------

// SPEC-0003-R47, SPEC-0003-R48
#[test]
fn the_lists_of_an_index_have_its_files_and_leave_it_unchanged() {
    let work = tempfile::tempdir().unwrap();
    let data = small_index(work.path());
    let queries = work.path().join("queries.jsonl");
    write(
        &queries,
        concat!(
            r#"{"_id": "one", "text": "house roof", "kind": "content", "filters": {}}"#,
            "\n\n",
            r#"{"_id": "two", "text": "zyzzyva"}"#,
            "\n",
        ),
    );
    let output = work.path().join("output");
    let lists = output.join("lists.json");
    let before = tree(&data);

    let text = succeeded(&blind(&[
        &"--index",
        &data,
        &"--queries",
        &queries,
        &"--lists",
        &lists,
        &"--config",
        &lexical(work.path()),
    ]));

    assert_eq!(tree(&data), before, "byte for byte");
    assert!(!output.join(SCRATCH_NAME).exists());
    let left: Vec<_> = std::fs::read_dir(&output).unwrap().collect();
    assert_eq!(left.len(), 1, "only the lists");
    assert!(!text.contains("house") && !text.contains("lease"), "{text}");

    let written = read_json(&lists);
    assert_eq!(written["schema_version"], 1);
    assert_eq!(written["kind"], "blind_lists");
    assert_eq!(written["depth"], 20);
    assert_eq!(written["commit"]["sha"].as_str().unwrap().len(), 40);
    assert_eq!(written["system"]["pipeline"]["name"], "app");
    assert_eq!(written["index"]["files"], 3);
    assert_eq!(written["index"]["passages"], 3);
    assert_eq!(written["index"]["vectors"], 0);
    assert_eq!(written["queries"][0]["id"], "one");
    assert_eq!(written["queries"][0]["kind"], "content");
    assert_eq!(written["queries"][0]["text"], "house roof");
    assert_eq!(written["queries"][1]["kind"], Value::Null);
    assert_eq!(written["queries"][1]["files"], json!([]));

    let found = written["queries"][0]["files"].as_array().unwrap();
    assert_eq!(found[0]["path"], "home/garden.txt");
    assert_eq!(found[0]["title"], "garden");
    assert_eq!(found[0]["extension"], "txt");
    let folder = found[0]["folder"].as_str().unwrap();
    assert!(folder.ends_with("corpus"), "{folder}");
    let hit = found[0]["hits"][0].as_object().unwrap();
    let fields: BTreeSet<&str> = hit.keys().map(String::as_str).collect();
    assert_eq!(fields, BTreeSet::from(["start", "end", "page", "snippet"]));
    assert!(hit["snippet"].as_str().unwrap().contains("garden"));
}

/// A text file: a query in each line, and the number of the line as its ID.
#[test]
fn queries_come_from_a_text_file_too_and_equal_ids_are_refused() {
    let work = tempfile::tempdir().unwrap();
    let data = small_index(work.path());
    let config = lexical(work.path());
    let lists = work.path().join("output/lists.json");
    let run = |queries: &Path| {
        blind(&[
            &"--index",
            &data,
            &"--queries",
            &queries,
            &"--lists",
            &lists,
            &"--config",
            &config,
            &"--depth",
            &"1",
        ])
    };
    let plain = work.path().join("queries.txt");
    write(&plain, "\u{feff}house\r\n\r\n   \r\ngarden roof\r\n");

    succeeded(&run(&plain));

    let written = read_json(&lists);
    let queries = written["queries"].as_array().unwrap();
    assert_eq!(queries.len(), 2);
    assert_eq!(
        (&queries[0]["id"], &queries[0]["text"]),
        (&json!("1"), &json!("house"))
    );
    assert_eq!(
        (&queries[1]["id"], &queries[1]["text"]),
        (&json!("4"), &json!("garden roof"))
    );
    // Two files have the word; one is asked for.
    assert_eq!(written["depth"], 1);
    assert_eq!(queries[0]["files"].as_array().unwrap().len(), 1);

    std::fs::remove_file(&lists).unwrap();
    for (name, text) in [
        (
            "twice.jsonl",
            "{\"_id\": \"a\", \"text\": \"secret one\"}\n{\"_id\": \"a\", \"text\": \"secret two\"}\n",
        ),
        ("broken.jsonl", "{\"_id\": \"a\", \"text\": secret}\n"),
        ("no-text.jsonl", "{\"_id\": \"secret\", \"text\": \"  \"}\n"),
        ("empty.txt", "\n\n"),
    ] {
        let file = work.path().join(name);
        write(&file, text);
        let message = failed(&run(&file), 3);
        assert!(!message.contains("secret"), "{name}: {message}");
        assert!(!lists.exists(), "{name}");
    }
    // No list holds more files than the application shows results.
    for depth in ["0", "25"] {
        let message = failed(
            &blind(&[
                &"--index",
                &data,
                &"--queries",
                &plain,
                &"--lists",
                &lists,
                &"--depth",
                &depth,
            ]),
            2,
        );
        assert!(message.contains("--depth"), "{message}");
    }
}

/// A run that searches with a model is that of the application only when the
/// passages of the index have the vectors of that model.
#[test]
fn an_index_without_vectors_makes_no_lists_of_a_model() {
    let work = tempfile::tempdir().unwrap();
    let data = small_index(work.path());
    let queries = work.path().join("queries.txt");
    write(&queries, "house\n");
    let lists = work.path().join("output/lists.json");
    // A folder that is named as the model and holds none: the check for a
    // missing model passes, and no query gets a vector.
    let model = work.path().join("model");
    std::fs::create_dir_all(&model).unwrap();

    let run = blind_command(
        Some(&work.path().join("home")),
        &[
            &"--index",
            &data,
            &"--queries",
            &queries,
            &"--lists",
            &lists,
        ],
    )
    .env("SEEKY_MODEL_DIR", &model)
    .output()
    .unwrap();

    let message = failed(&run, 4);
    assert!(
        message.contains("INDEX_INCOMPATIBLE: 0 of 3 passages"),
        "{message}"
    );
    assert!(!lists.exists());
}

/// The application, without a model, would give lists of its words only, and
/// nobody would see that.
#[test]
fn the_application_without_its_model_makes_no_lists() {
    let work = tempfile::tempdir().unwrap();
    let data = small_index(work.path());
    let queries = work.path().join("queries.txt");
    write(&queries, "house\n");
    let lists = work.path().join("output/lists.json");

    let message = failed(
        &blind(&[
            &"--index",
            &data,
            &"--queries",
            &queries,
            &"--lists",
            &lists,
        ]),
        4,
    );

    assert!(message.contains("SEEKY_MODEL_DIR"), "{message}");
    assert!(!lists.exists());
    assert!(!work.path().join("output").join(SCRATCH_NAME).exists());
}

// SPEC-0003-R48
#[test]
fn the_scratch_copy_is_gone_after_lists_that_fail() {
    let work = tempfile::tempdir().unwrap();
    let data = small_index(work.path());
    let queries = work.path().join("queries.txt");
    write(&queries, "house\n");
    // The engine is open when the run finds that no reranker is loaded.
    let config = work.path().join("rerank.json");
    write(
        &config,
        r#"{"schema_version": 1, "name": "rerank", "semantic": false,
            "ranking": {"rerank": {"enabled": true, "latency_budget_ms": null}}}"#,
    );
    let output = work.path().join("output");
    let before = tree(&data);

    let message = failed(
        &blind(&[
            &"--index",
            &data,
            &"--queries",
            &queries,
            &"--lists",
            &output.join("lists.json"),
            &"--config",
            &config,
        ]),
        2,
    );

    assert!(message.contains("SEEKY_RERANK_DIR"), "{message}");
    assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
    assert_eq!(tree(&data), before);

    // An index that does not open: the words of the engine are not said.
    let broken = work.path().join("broken");
    write(&broken.join("seeky.db"), &"not a database ".repeat(400));
    let message = failed(
        &blind(&[
            &"--index",
            &broken,
            &"--queries",
            &queries,
            &"--lists",
            &output.join("lists.json"),
            &"--config",
            &lexical(work.path()),
        ]),
        4,
    );
    // The engine says `storage error: Database is corrupt`.
    assert!(!message.to_lowercase().contains("corrupt"), "{message}");
    assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
}

// SPEC-0003-R48
#[test]
fn blind_refuses_the_live_index_and_each_path_in_a_repository() {
    let work = tempfile::tempdir().unwrap();
    let home = work.path().join("home");
    let folder = home.join(if cfg!(windows) {
        "roaming"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        "xdg"
    });
    let live = folder.join(APP_IDENTIFIER);
    index_at(work.path(), &live, &SMALL);
    let queries = work.path().join("queries.txt");
    write(&queries, "house\n");
    let repository = work.path().join("checkout");
    write(&repository.join(".git/HEAD"), "ref: refs/heads/main\n");
    let (earlier, later) = differing(1);
    let baseline = lists('b', 2031, &earlier);
    let candidate = lists('c', 2032, &later);
    let (_, key) = pairs(work.path(), "plain", &baseline, &candidate);
    let plain_lists = work.path().join("plain-earlier.json");
    let inside_lists = repository.join("lists.json");
    write(&inside_lists, &baseline.to_string());
    let plain_key = work.path().join("plain/key.json");
    let inside_key = repository.join("key.json");
    write(&inside_key, &key.to_string());
    let plain_answers = work.path().join("answers.json");
    let inside_answers = repository.join("answers.json");
    write(&plain_answers, &answers(&key["page"], &[]).to_string());
    write(&inside_answers, &answers(&key["page"], &[]).to_string());
    let output = work.path().join("output");

    // The queries are not there: the index is refused before anything is read.
    let no_queries = work.path().join("no-queries.txt");
    let message = failed(
        &blind_at(
            Some(&home),
            &[
                &"--index",
                &live,
                &"--queries",
                &no_queries,
                &"--lists",
                &output.join("lists.json"),
            ],
        ),
        2,
    );
    assert!(message.contains("LIVE_INDEX"), "{message}");
    assert!(!message.contains(APP_IDENTIFIER), "{message}");
    assert!(!output.exists());

    let new_lists = repository.join("deep/new.json");
    let new_output = repository.join("deep");
    // The index is not there: the path is refused before anything is read.
    let no_index = work.path().join("no-index");
    let refused: [(&str, Vec<&dyn AsRef<std::ffi::OsStr>>); 6] = [
        (
            "--lists",
            vec![
                &"--index",
                &no_index,
                &"--queries",
                &queries,
                &"--lists",
                &new_lists,
            ],
        ),
        (
            "--baseline",
            vec![
                &"--baseline",
                &inside_lists,
                &"--candidate",
                &plain_lists,
                &"--output",
                &output,
            ],
        ),
        (
            "--candidate",
            vec![
                &"--baseline",
                &plain_lists,
                &"--candidate",
                &inside_lists,
                &"--output",
                &output,
            ],
        ),
        (
            "--output",
            vec![
                &"--baseline",
                &plain_lists,
                &"--candidate",
                &plain_lists,
                &"--output",
                &new_output,
            ],
        ),
        (
            "--score",
            vec![&"--score", &inside_answers, &"--key", &plain_key],
        ),
        (
            "--key",
            vec![&"--score", &plain_answers, &"--key", &inside_key],
        ),
    ];
    for (flag, args) in refused {
        let message = failed(&blind(&args), 2);
        assert!(
            message.contains(&format!("INSIDE_REPOSITORY: {flag}")),
            "{message}"
        );
        assert!(!message.contains("checkout"), "{message}");
    }
    assert!(!output.exists() && !new_output.exists());
}

/// A shorter request gives the head of a longer one, so the limit changes no
/// place in a list of words.
#[test]
fn a_search_with_the_limit_of_the_application_is_the_head_of_a_longer_one() {
    let work = tempfile::tempdir().unwrap();
    // Sixty files with the words in other numbers and lengths, so that the
    // order is not that of the names.
    let files: Vec<(String, String)> = (0..60)
        .map(|number| {
            let text = format!(
                "{}{}{}",
                "harbour ".repeat(1 + number * 7 % 11),
                "pilot lantern ".repeat(number * 5 % 4),
                "tide ".repeat(number * 13 % 23),
            );
            (format!("note-{number:02}.txt"), text)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let data = index(work.path(), &borrowed);
    let config = seeky_bench::environment::load_run_config(&lexical(work.path())).unwrap();
    let mut scratch = ScratchIndex::copy(&data, &work.path().join("output")).unwrap();
    let engine = scratch.open(&config).unwrap();
    engine.wait_for_derived_sets().unwrap();

    for query in [
        "harbour",
        "harbour pilot lantern",
        "tide harbour",
        "\"pilot lantern\"",
    ] {
        let ask = |limit| {
            let request = SearchRequest {
                query: query.to_string(),
                limit: Some(limit),
                utc_offset_minutes: None,
                typing: false,
            };
            let list = engine
                .final_list(&request, SearchOptions::default())
                .unwrap();
            list.response
                .hits
                .into_iter()
                .map(|hit| (hit.path, hit.start, hit.end))
                .collect::<Vec<_>>()
        };
        let long = ask(seeky_bench::DEFAULT_LIMIT);
        assert!(long.len() > 24, "{query}: {}", long.len());
        assert_eq!(ask(24)[..], long[..24], "{query}");
    }
}
