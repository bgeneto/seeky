//! SPEC-0003 R46 and R48: `seeky-bench desk-check`, run as the program on an
//! index that the engine makes here. Every file and word is synthetic.

#![allow(clippy::unwrap_used)]

use seeky_bench::private_index::SEARCH_LIMIT;
use seeky_engine::{Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

/// Words that no output of the command may hold: of texts, names, folders, and
/// the indexed folder. No word of the program.
const PRIVATE: [&str; 11] = [
    "vruxal", "quembo", "tislo", "pranzol", "dromek", "fuzzlit", "kraviz", "wompet", "glorbix",
    "zyxomma", "blorptak",
];

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A temporary folder with an index, a benchmark root with a profile, and a
/// home for the program.
struct Desk {
    work: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let desk = Self {
            work: tempfile::tempdir().unwrap(),
        };
        let lease = "Contrato de aluguel dromek\n\
            O inquilino fuzzlit paga o aluguel da casa kraviz em outubro.\n\
            A garagem wompet fica incluida no contrato de aluguel numero 84719.";
        desk.file("quembo/aluguel pranzol.txt", lease);
        desk.file("quembo/copia/aluguel pranzol.txt", lease);
        desk.file(
            "quembo/recibo pranzol.txt",
            "Recibo do aluguel dromek\n\
             O inquilino fuzzlit pagou o aluguel da casa kraviz e da garagem wompet.\n\
             O contrato foi assinado em outubro.",
        );
        desk.file(
            "tislo/garden zyxomma.md",
            "Notes about the wompet garden\n\
             The kraviz roof needs a dromek repair before the winter.\n\
             The fuzzlit gutter leaks near the garage of the house.",
        );
        desk.file(
            "tislo/roof report.md",
            "Report about the kraviz roof\n\
             The dromek repair of the gutter and the garden was paid in winter.\n\
             The fuzzlit garage of the house is dry.",
        );
        desk.file("tislo/scan glorbix.txt", "");
        write(
            &desk.path("bench-root/bench/corpora/sdc/profiles/sdc-desk.json"),
            &json!({"desk": {"proportions": {"documents": 0.28, "with_an_exact_copy": 0.34}}})
                .to_string(),
        );
        write(
            &desk.path("lexical.json"),
            r#"{"schema_version":1,"name":"lexical","backend":"cpu","semantic":false}"#,
        );
        desk.index();
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.work.path().join(name)
    }

    fn file(&self, name: &str, text: &str) {
        write(&self.path("vruxal").join(name), text);
    }

    /// Index the files into `data`.
    fn index(&self) {
        self.index_into("data");
    }

    fn index_into(&self, data: &str) {
        let config = EngineConfig {
            data_dir: self.path(data),
            resource_dir: None,
        };
        let engine = Engine::open_without_model(config, Arc::new(NoopEvents)).unwrap();
        engine.index_path(&self.path("vruxal")).unwrap();
        engine.shutdown_and_wait().unwrap();
    }

    /// Index the same files into `data` in another order: those of the folder
    /// `last` come last, so the index numbers them otherwise. The files of
    /// `without` are not in this index.
    fn index_otherwise(&self, data: &str, last: &str, without: &[&str]) {
        let aside = |name: &str| self.path("aside").join(name);
        let moved: Vec<&str> = without.iter().copied().chain([last]).collect();
        for name in &moved {
            std::fs::create_dir_all(aside(name).parent().unwrap()).unwrap();
            std::fs::rename(self.path("vruxal").join(name), aside(name)).unwrap();
        }
        self.index_into(data);
        std::fs::rename(aside(last), self.path("vruxal").join(last)).unwrap();
        self.index_into(data);
        for name in without {
            std::fs::rename(aside(name), self.path("vruxal").join(name)).unwrap();
        }
    }

    /// The program with `args` after `desk-check`, in an environment of its
    /// own: no model, no reader, and a home where the application has no data.
    fn run(&self, args: &[&str]) -> Output {
        let home = self.path("home");
        let mut command = Command::new(env!("CARGO_BIN_EXE_seeky-bench"));
        command.arg("desk-check").args(args);
        for variable in [
            "SEEKY_MODEL_DIR",
            "SEEKY_ORT_LIB",
            "SEEKY_WEBGPU_LIB",
            "SEEKY_OCR_DIR",
            "SEEKY_RERANK_DIR",
            "SEEKY_PDFIUM_DLL",
            "SEEKY_DEV_MODEL_DIR",
            "SEEKY_BENCH_INDEX_TRACE",
        ] {
            command.env_remove(variable);
        }
        command
            .env("SEEKY_BENCH_ROOT", self.path("bench-root"))
            .env("APPDATA", home.join("roaming"))
            .env("LOCALAPPDATA", home.join("local"))
            .env("USERPROFILE", &home)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("xdg"))
            .output()
            .unwrap()
    }

    /// A run on `data` with the output folder `name` and no model.
    fn check(&self, name: &str, more: &[&str]) -> Output {
        self.check_with("lexical.json", name, more)
    }

    fn check_with(&self, config: &str, name: &str, more: &[&str]) -> Output {
        self.check_index("data", config, name, more)
    }

    /// The same on the index in `data`.
    fn check_index(&self, data: &str, config: &str, name: &str, more: &[&str]) -> Output {
        let (data, output, config) = (self.path(data), self.path(name), self.path(config));
        let mut args = vec![
            "--index",
            text(&data),
            "--output",
            text(&output),
            "--config",
            text(&config),
        ];
        args.extend(more);
        self.run(&args)
    }

    fn record_path(&self, name: &str) -> PathBuf {
        self.path(name).join("desk-check.json")
    }

    fn record(&self, name: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.record_path(name)).unwrap()).unwrap()
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn ok(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The run failed with this exit code, and its message has `message`.
fn failed(output: &Output, code: i32, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

/// The hash of every file below `folder`, by its path; nothing for a folder
/// that is not there.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(next) else {
            continue;
        };
        for entry in entries {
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

/// No private word, and not the folder of the test, is in `bytes`.
fn assert_private(desk: &Desk, bytes: &[u8], place: &str) {
    let seen = String::from_utf8_lossy(bytes).to_lowercase();
    let folder = text(Path::new(desk.work.path().file_name().unwrap())).to_lowercase();
    for word in PRIVATE.into_iter().chain([folder.as_str()]) {
        assert!(!seen.contains(word), "`{word}` is in {place}");
    }
}

/// Nothing private is in the output folder, in stdout, or in stderr.
fn assert_run_private(desk: &Desk, name: &str, run: &Output) {
    assert_private(desk, &run.stdout, "stdout");
    assert_private(desk, &run.stderr, "stderr");
    for path in tree(&desk.path(name)).into_keys() {
        let relative = path.strip_prefix(desk.path(name)).unwrap();
        assert_private(desk, text(relative).as_bytes(), "a name of the output");
        if path.is_file() {
            assert_private(desk, &std::fs::read(&path).unwrap(), text(relative));
        }
    }
}

fn files_of(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

// SPEC-0003-R46
#[test]
fn desk_check_writes_numbers_only() {
    let desk = Desk::new();

    let run = desk.check("output", &[]);

    ok(&run);
    assert_run_private(&desk, "output", &run);
    assert_eq!(
        files_of(&desk.path("output")),
        ["checksums.sha256", "desk-check.json", "summary.md"]
    );
    let record = desk.record("output");
    assert_eq!(record["schema_version"], 1);
    assert_eq!(record["kind"], "desk_check");
    assert_eq!(record["commit"], Value::Null, "not in a repository");
    assert_eq!(record["system"]["pipeline"]["name"], "app");
    assert_eq!(record["index"]["files"], 6);
    assert!(record["index"]["passages"].as_u64().unwrap() >= 5);
    assert_eq!(record["index"]["vectors"], 0);
    assert_eq!(record["questions"]["seed"], "sdc-desk-v1");
    assert_eq!(record["questions"]["per_kind"], 200);
    let made = record["questions"]["made"].as_object().unwrap();
    assert_eq!(made.len(), 16, "a kind with no question is there with 0");

    let queries = record["queries"].as_array().unwrap();
    let count: u64 = made.values().map(|count| count.as_u64().unwrap()).sum();
    assert_eq!(queries.len() as u64, count);
    assert_eq!(record["result"]["all"]["questions"], count);
    assert!(made["name"].as_u64().unwrap() > 0, "{made:?}");
    assert!(made["no_text"].as_u64().unwrap() > 0, "{made:?}");
    for query in queries {
        // The name finds a file without text (SPEC-0010-R71).
        if query["kind"] == "no_text" {
            assert_eq!(query["place"], 1);
        }
    }
    assert!(queries.iter().any(|query| query["place"] == 1));
    assert_eq!(record["result"]["kinds"]["no_text"]["first"], 1.0);
    assert!(
        record["result"]["kinds"]["name"]["mrr_10"]
            .as_f64()
            .unwrap()
            > 0.0
    );

    let proportions = &record["proportions"];
    assert_eq!(proportions["has_profile"], true);
    let values = proportions["values"].as_object().unwrap();
    assert_eq!(values.len(), 10);
    assert_eq!(values["documents"], json!({"index": 1.0, "profile": 0.28}));
    assert_eq!(
        values["with_an_exact_copy"],
        json!({"index": null, "profile": 0.34})
    );
    // The two files with the same text, of six.
    let copies = values["with_the_text_of_another_file"]["index"]
        .as_f64()
        .unwrap();
    assert!((copies - 2.0 / 6.0).abs() < 1e-12, "{copies}");

    let summary = std::fs::read_to_string(desk.path("output/summary.md")).unwrap();
    let named = "no model, and the ranking that ships";
    assert!(
        summary.contains(&format!("Searched with {named}.")),
        "{summary}"
    );
    let said = String::from_utf8_lossy(&run.stdout);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(lines[0].ends_with(named), "{said}");
    assert!(
        lines[1].starts_with("desk-check: no search is timed"),
        "{said}"
    );
    assert_eq!(record["times"]["searches"], 0);
    assert!(
        queries
            .iter()
            .all(|query| query["ms"].as_f64().unwrap() > 0.0)
    );

    assert_eq!(record["comparison"], Value::Null);

    // With the questions of another index and a folder that is left out.
    let data = desk.path("data");
    let options = ["--questions-from", text(&data), "--leave-out", "tislo"];
    let run = desk.check("options", &options);
    ok(&run);
    assert_run_private(&desk, "options", &run);
    assert_eq!(
        files_of(&desk.path("options")),
        ["checksums.sha256", "desk-check.json", "summary.md"]
    );

    // A run that fails after its copy is open: the index has no vectors, and
    // a run with the model of the application needs them.
    let (data, output) = (desk.path("data"), desk.path("with-model"));
    let run = desk.run(&["--index", text(&data), "--output", text(&output)]);
    failed(&run, 4, "INDEX_INCOMPATIBLE: 0 of ");
    assert_run_private(&desk, "with-model", &run);
    assert_eq!(files_of(&output), Vec::<String>::new());

    // With more files there are more questions than searches that warm up.
    for word in ["brimsel", "cadrux", "delvop", "fargun", "hultic", "jorvat"] {
        desk.file(
            &format!("tislo/{word} minutes.txt"),
            &format!(
                "Minutes of the {word} meeting\nThe {word} board approved the {word}ane budget."
            ),
        );
    }
    desk.index();
    let run = desk.check("many", &[]);
    ok(&run);
    assert_run_private(&desk, "many", &run);
    let said = String::from_utf8_lossy(&run.stdout);
    let line = said.lines().last().unwrap();
    assert!(
        line.starts_with("desk-check: a search took median "),
        "{said}"
    );
    let record = desk.record("many");
    let queries = record["queries"].as_array().unwrap();
    let timed = queries
        .len()
        .checked_sub(20)
        .expect("more than the warm-up");
    assert!(timed > 0);
    assert_eq!(record["times"]["searches"], timed);
    let slowest = queries[20..]
        .iter()
        .map(|query| query["ms"].as_f64().unwrap())
        .fold(0.0, f64::max);
    assert_eq!(record["times"]["search"]["max_ms"], slowest);
    assert!(record["times"]["stages"]["lexical"]["p95_ms"].is_number());
}

/// What two records of one index and one seed must have in common.
fn without_time(mut record: Value) -> Value {
    for field in ["generated_at", "environment", "comparison"] {
        record.as_object_mut().unwrap().remove(field);
    }
    without_search_times(record)
}

/// A record as a build before the times of the searches wrote it.
fn without_search_times(mut record: Value) -> Value {
    record.as_object_mut().unwrap().remove("times");
    for query in record["queries"].as_array_mut().unwrap() {
        query.as_object_mut().unwrap().remove("ms");
    }
    record
}

#[test]
fn an_older_desk_check_without_times_still_loads() {
    let desk = Desk::new();
    ok(&desk.check("output", &[]));
    let older = without_search_times(desk.record("output")).to_string();
    write(&desk.path("older.json"), &older);
    write(&desk.record_path("output"), &older);
    let baseline = desk.path("older.json");

    // As the baseline, and as the record that the output folder holds.
    let run = desk.check("output", &["--baseline", text(&baseline)]);

    ok(&run);
    let record = desk.record("output");
    let count = record["queries"].as_array().unwrap().len();
    assert_eq!(record["comparison"]["targets"]["same"], count);
}

// SPEC-0003-R46
#[test]
fn desk_check_compares_only_the_same_queries() {
    let desk = Desk::new();
    ok(&desk.check("before", &[]));
    let baseline = desk.record_path("before");
    let against = ["--baseline", text(&baseline)];

    let run = desk.check("same", &against);

    ok(&run);
    assert_run_private(&desk, "same", &run);
    let same = desk.record("same");
    // The same index and seed give the same record.
    assert_eq!(
        without_time(same.clone()),
        without_time(desk.record("before"))
    );
    let count = same["queries"].as_array().unwrap().len();
    let comparison = &same["comparison"];
    assert_eq!(
        comparison["targets"],
        json!({"better": 0, "worse": 0, "same": count})
    );
    assert_eq!(comparison["paired_queries"], count);
    for metric in ["ndcg_10", "mrr_10", "success_1"] {
        assert_eq!(comparison["metrics"][metric]["delta"], 0.0, "{metric}");
    }
    assert_eq!(comparison["ranking_knobs"], json!({}));
    let groups: Vec<&str> = comparison["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["group"].as_str().unwrap())
        .collect();
    assert!(groups.contains(&"kind name"), "{groups:?}");

    // Without the search of the names, fewer targets are found.
    write(
        &desk.path("no-names.json"),
        r#"{"schema_version":1,"name":"no-names","backend":"cpu","semantic":false,
            "ranking":{"candidate":{"filename":0}}}"#,
    );
    ok(&desk.check_with("no-names.json", "variant", &against));
    let comparison = desk.record("variant")["comparison"].take();
    assert!(comparison["targets"]["worse"].as_u64().unwrap() > 0);
    assert_eq!(comparison["targets"]["better"], 0, "{comparison}");
    assert!(comparison["metrics"]["ndcg_10"]["delta"].as_f64().unwrap() < 0.0);
    assert!(
        comparison["ranking_knobs"]["candidate.filename"].is_object(),
        "{comparison}"
    );
    let summary = std::fs::read_to_string(desk.path("variant/summary.md")).unwrap();
    assert!(
        summary.contains("the ranking that ships with `candidate.filename` = 0."),
        "{summary}"
    );

    // Another seed makes other questions.
    let run = desk.check("seed", &["--seed", "other", "--baseline", text(&baseline)]);
    failed(&run, 5, "STATS_INPUT_MISMATCH");
    assert_run_private(&desk, "seed", &run);
    assert!(!desk.record_path("seed").exists());

    // Another search needs a decision.
    let mut other = desk.record("before");
    other["system"]["pipeline"]["version"] = json!(0);
    write(&desk.path("other.json"), &other.to_string());
    let other = desk.path("other.json");
    let run = desk.check("other-search", &["--baseline", text(&other)]);
    failed(&run, 5, "STATS_INPUT_MISMATCH");
    ok(&desk.check(
        "other-search",
        &[
            "--baseline",
            text(&other),
            "--allow-config-change",
            "ADR-0105",
        ],
    ));

    // One more file, and the questions are not the same ones.
    desk.file(
        "quembo/vistoria pranzol.txt",
        "Vistoria da casa kraviz\nA garagem wompet e o telhado foram vistos em outubro.",
    );
    desk.index();
    let run = desk.check("grown", &against);
    failed(&run, 5, "STATS_INPUT_MISMATCH");
    assert_run_private(&desk, "grown", &run);
    assert!(!desk.record_path("grown").exists());
}

fn made(record: &Value) -> u64 {
    let made = record["questions"]["made"].as_object().unwrap();
    made.values().map(|count| count.as_u64().unwrap()).sum()
}

/// The kind and number of each question that a run asked.
fn asked(record: &Value) -> Vec<(String, u64)> {
    record["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|query| {
            let kind = query["kind"].as_str().unwrap().to_string();
            (kind, query["number"].as_u64().unwrap())
        })
        .collect()
}

// SPEC-0003-R46
#[test]
fn desk_check_makes_the_same_questions_of_the_files_indexed_in_another_order() {
    let desk = Desk::new();
    desk.index_otherwise("other-data", "quembo", &[]);

    ok(&desk.check("first", &[]));
    ok(&desk.check_index("other-data", "lexical.json", "other", &[]));

    let (first, other) = (desk.record("first"), desk.record("other"));
    assert_eq!(first["index"]["files"], other["index"]["files"]);
    assert_eq!(first["questions"], other["questions"]);
}

// SPEC-0003-R46
#[test]
fn desk_check_asks_the_questions_of_another_index() {
    let desk = Desk::new();
    // An index of the same files but one, which numbers them otherwise.
    desk.index_otherwise("other-data", "quembo", &["tislo/garden zyxomma.md"]);
    ok(&desk.check("before", &[]));
    let (data, other) = (desk.path("data"), desk.path("other-data"));
    let baseline = desk.record_path("before");
    let kept = (tree(&data), tree(&other));

    let more = [
        "--questions-from",
        text(&data),
        "--baseline",
        text(&baseline),
    ];
    let run = desk.check_index("other-data", "lexical.json", "after", &more);

    ok(&run);
    assert_run_private(&desk, "after", &run);
    assert_eq!((tree(&data), tree(&other)), kept);
    assert!(!desk.path("after/scratch-index").exists());
    let (before, after) = (desk.record("before"), desk.record("after"));
    // The questions are those of the baseline, all of them.
    assert_eq!(after["questions"]["digest"], before["questions"]["digest"]);
    assert_eq!(after["questions"]["made"], before["questions"]["made"]);
    assert_eq!(after["index"]["files"], 5);
    assert_eq!(before["questions"]["from_another_index"], false);
    assert_eq!(before["questions"]["not_asked"], 0);
    assert_eq!(after["questions"]["from_another_index"], true);
    let not_asked = after["questions"]["not_asked"].as_u64().unwrap();
    assert!(not_asked > 0);
    let count = asked(&after).len() as u64;
    assert_eq!(count + not_asked, made(&after));
    assert_eq!(after["result"]["all"]["questions"], count);
    // A question keeps its number, so it is compared with itself.
    let of_baseline = asked(&before);
    assert!(asked(&after).iter().all(|id| of_baseline.contains(id)));
    let comparison = &after["comparison"];
    assert_eq!(comparison["paired_queries"], count);
    // Each target is found again under its other number.
    assert_eq!(comparison["targets"]["worse"], 0, "{comparison}");
    let summary = std::fs::read_to_string(desk.path("after/summary.md")).unwrap();
    let line = format!("The questions come from another index; {not_asked} of them are not asked");
    assert!(summary.contains(&line), "{summary}");

    // The other way round: what the baseline did not ask is not compared.
    let partial = desk.record_path("after");
    ok(&desk.check("whole", &["--baseline", text(&partial)]));
    let whole = desk.record("whole");
    assert_eq!(asked(&whole).len() as u64, made(&whole));
    let comparison = &whole["comparison"];
    assert_eq!(comparison["paired_queries"], count);
    let moved: u64 = ["better", "worse", "same"]
        .iter()
        .map(|way| comparison["targets"][way].as_u64().unwrap())
        .sum();
    assert_eq!(moved, count);
}

// SPEC-0003-R46
#[test]
fn desk_check_leaves_out_the_files_of_a_folder() {
    let desk = Desk::new();
    ok(&desk.check("all", &[]));
    let all = desk.record("all");
    assert_eq!(all["index"]["left_out_files"], 0);
    let summary = std::fs::read_to_string(desk.path("all/summary.md")).unwrap();
    assert!(!summary.contains("left out"), "{summary}");

    let run = desk.check("left", &["--leave-out", "TiSlO"]);

    ok(&run);
    assert_run_private(&desk, "left", &run);
    let left = desk.record("left");
    // The index is whole, and what is said about the files is of those that
    // stay: the file without text is one of the three that are left out.
    assert_eq!(left["index"]["files"], 6);
    assert_eq!(left["index"]["passages"], all["index"]["passages"]);
    assert_eq!(left["index"]["left_out_files"], 3);
    assert_eq!(left["index"]["language_shares"], json!({"other": 1.0}));
    assert_eq!(left["proportions"]["values"]["without_text"]["index"], 0.0);
    assert_eq!(left["questions"]["made"]["no_text"], 0);
    assert!(left["questions"]["made"]["name"].as_u64().unwrap() > 0);
    let summary = std::fs::read_to_string(desk.path("left/summary.md")).unwrap();
    assert!(
        summary.contains("6 files (3 of them left out of the questions)"),
        "{summary}"
    );

    // Each folder that is named.
    let two = ["--leave-out", "tislo", "--leave-out", "copia"];
    ok(&desk.check("two", &two));
    assert_eq!(desk.record("two")["index"]["left_out_files"], 4);

    // A name that no file has, such as a typing error, is not silent.
    let typo = ["--leave-out", "tislo", "--leave-out", "blorptak"];
    let run = desk.check("typo", &typo);
    failed(&run, 2, "--leave-out number 2 ");
    assert_run_private(&desk, "typo", &run);
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(!said.contains("making the questions"), "{said}");
    assert!(!desk.record_path("typo").exists());

    // The indexed folder is a folder of each path too.
    let run = desk.check("root", &["--leave-out", "vruxal"]);
    failed(&run, 3, "NO_QUESTIONS");

    // Another choice makes other questions.
    let baseline = desk.record_path("all");
    let more = ["--leave-out", "tislo", "--baseline", text(&baseline)];
    let run = desk.check("choice", &more);
    failed(&run, 5, "STATS_INPUT_MISMATCH");
    failed(&run, 5, "--leave-out");

    // Enough files of one language to be named: they are not of the share.
    for number in 0..20 {
        desk.file(
            &format!("Blorptak/ata {number}.txt"),
            "A comissão aprovou o orçamento da escola e não houve outras questões.",
        );
    }
    desk.index();
    ok(&desk.check("many", &["--per-kind", "1"]));
    let shares = &desk.record("many")["index"]["language_shares"];
    assert!(shares["pt"].as_f64().unwrap() > 0.5, "{shares}");
    ok(&desk.check(
        "without-many",
        &["--per-kind", "1", "--leave-out", "blorptak"],
    ));
    let record = desk.record("without-many");
    assert_eq!(record["index"]["language_shares"], json!({"other": 1.0}));
}

// SPEC-0003-R46
#[test]
fn desk_check_asks_for_as_many_results_as_the_application() {
    let source = include_str!("../../../apps/desktop/src/search/resultLimit.ts");
    let limit: usize = source
        .split_once("DEFAULT_SEARCH_LIMIT = ")
        .and_then(|(_, rest)| rest.split_once(';'))
        .and_then(|(value, _)| value.parse().ok())
        .expect("the default limit of the application");
    assert_eq!(SEARCH_LIMIT, limit);
}

#[test]
fn a_run_outside_a_repository_says_that_it_has_no_profile() {
    let desk = Desk::new();
    std::fs::remove_dir_all(desk.path("bench-root/bench")).unwrap();

    ok(&desk.check("output", &["--per-kind", "1"]));

    let record = desk.record("output");
    assert_eq!(record["proportions"]["has_profile"], false);
    assert_eq!(
        record["proportions"]["values"]["documents"],
        json!({"index": 1.0, "profile": null})
    );
    let made = record["questions"]["made"].as_object().unwrap();
    assert!(made.values().all(|count| count.as_u64().unwrap() <= 1));
    let summary = std::fs::read_to_string(desk.path("output/summary.md")).unwrap();
    assert!(summary.contains("No profile"), "{summary}");
}

#[test]
fn an_output_with_other_files_is_refused_and_kept() {
    let desk = Desk::new();
    write(&desk.path("output/notes.txt"), "kept");

    failed(&desk.check("output", &[]), 2, "--output holds other things");
    assert_eq!(files_of(&desk.path("output")), ["notes.txt"]);

    // An earlier record is replaced, but not the one that is compared with.
    ok(&desk.check("record", &[]));
    ok(&desk.check("record", &[]));
    let baseline = desk.record_path("record");
    let run = desk.check("record", &["--baseline", text(&baseline)]);
    failed(&run, 2, "--baseline must not be inside --output");
    write(&desk.path("record/more.txt"), "kept");
    failed(&desk.check("record", &[]), 2, "--output holds other things");
    assert!(desk.path("record/more.txt").is_file());

    // A file with another content is not a record.
    write(&desk.path("foreign/desk-check.json"), "{\"blorptak\": 1}");
    failed(
        &desk.check("foreign", &[]),
        2,
        "--output holds other things",
    );
    let foreign = desk.record_path("foreign");
    let run = desk.check("output-2", &["--baseline", text(&foreign)]);
    failed(&run, 2, "cannot read --baseline");
    assert_private(&desk, &run.stderr, "stderr");
}

#[test]
fn flags_out_of_range_are_refused_before_the_index_is_copied() {
    let desk = Desk::new();

    for (flags, message) in [
        (["--per-kind", "0"], "--per-kind"),
        (["--per-kind", "1001"], "--per-kind"),
        (["--seed", "two words"], "--seed"),
        (["--allow-config-change", "yes"], "--allow-config-change"),
    ] {
        failed(&desk.check("output", &flags), 2, message);
    }
    assert!(!desk.path("output").exists());
}

// SPEC-0003-R48
#[test]
fn desk_check_does_not_write_to_the_index_and_deletes_its_copy() {
    let desk = Desk::new();
    let before = tree(&desk.path("data"));

    ok(&desk.check("output", &[]));
    assert_eq!(tree(&desk.path("data")), before);
    assert!(!desk.path("output/scratch-index").exists());

    // A copy that a stopped run left, then a run that fails.
    write(&desk.path("failed/scratch-index/left-behind"), "old");
    let (data, output) = (desk.path("data"), desk.path("failed"));
    let run = desk.run(&["--index", text(&data), "--output", text(&output)]);
    failed(&run, 4, "INDEX_INCOMPATIBLE");
    assert_eq!(tree(&data), before);
    assert!(!output.join("scratch-index").exists());

    // The index of the questions is one more index to keep and to copy.
    let from = ["--questions-from", text(&data)];
    ok(&desk.check("from", &from));
    assert_eq!(tree(&data), before);
    assert!(!desk.path("from/scratch-index").exists());

    // Its copy is made first, and must not delete `--index` on the way.
    let inside = desk.path("overlap/scratch-index");
    write(&inside.join("seeky.db"), "kept");
    let config = desk.path("lexical.json");
    let overlap = desk.path("overlap");
    let run = desk.run(&[
        "--index",
        text(&inside),
        "--output",
        text(&overlap),
        "--config",
        text(&config),
        "--questions-from",
        text(&data),
    ]);
    failed(&run, 2, "--output must not be inside --index");
    assert_eq!(
        std::fs::read_to_string(inside.join("seeky.db")).unwrap(),
        "kept"
    );

    std::fs::create_dir_all(desk.path("empty")).unwrap();
    let empty = desk.path("empty");
    let run = desk.check("no-index", &["--questions-from", text(&empty)]);
    failed(&run, 2, "--questions-from holds no index");
    assert!(!desk.path("no-index/scratch-index").exists());
}

// SPEC-0003-R48
#[test]
fn desk_check_refuses_the_folder_of_the_application() {
    let desk = Desk::new();
    let folders = if cfg!(windows) {
        desk.path("home/roaming")
    } else if cfg!(target_os = "macos") {
        desk.path("home/Library/Application Support")
    } else {
        desk.path("home/xdg")
    };
    let live = folders.join("ai.seeky.desktop");
    std::fs::create_dir_all(&folders).unwrap();
    std::fs::rename(desk.path("data"), &live).unwrap();
    let before = tree(&live);
    let output = desk.path("output");

    let run = desk.run(&["--index", text(&live), "--output", text(&output)]);
    failed(&run, 2, "LIVE_INDEX: --index");
    assert_private(&desk, &run.stderr, "stderr");
    assert!(!output.exists());

    let data = desk.path("data");
    let run = desk.run(&[
        "--index",
        text(&data),
        "--output",
        text(&output),
        "--questions-from",
        text(&live),
    ]);
    failed(&run, 2, "LIVE_INDEX: --questions-from");
    assert_private(&desk, &run.stderr, "stderr");
    assert!(!output.exists());

    let inside = live.join("check");
    std::fs::create_dir_all(desk.path("data")).unwrap();
    let run = desk.run(&["--index", text(&data), "--output", text(&inside)]);
    failed(&run, 2, "LIVE_INDEX: --output");
    assert_eq!(tree(&live), before);
}

// SPEC-0003-R48
#[test]
fn desk_check_refuses_a_path_in_a_repository() {
    let desk = Desk::new();
    write(&desk.path("checkout/.git/HEAD"), "ref: refs/heads/main\n");
    write(&desk.path("checkout/desk-check.json"), "{}");
    let before = tree(&desk.path("checkout"));

    let run = desk.check("checkout/output", &[]);
    failed(&run, 2, "INSIDE_REPOSITORY: --output");
    assert_private(&desk, &run.stderr, "stderr");

    let baseline = desk.path("checkout/desk-check.json");
    let run = desk.check("output", &["--baseline", text(&baseline)]);
    failed(&run, 2, "INSIDE_REPOSITORY: --baseline");
    assert_private(&desk, &run.stderr, "stderr");

    assert_eq!(tree(&desk.path("checkout")), before);
    assert!(!desk.path("output").exists());
}
