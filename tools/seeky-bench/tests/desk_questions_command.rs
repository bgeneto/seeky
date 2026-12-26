//! `seeky-bench desk-questions` (SPEC-0004-R31, R32): the questions of a corpus,
//! each with its known target, and questions that no file answers. The corpus
//! is synthetic and lives in a temporary directory.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::run_with_paths;
use seeky_eval::load_sdc_corpus;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use support::{sha256_text, write};
use tempfile::TempDir;

/// The word of each contract and its process number.
const CONTRACTS: [(&str, &str); 6] = [
    ("telhado", "004512"),
    ("muro", "007731"),
    ("ginásio", "009984"),
    ("refeitório", "003356"),
    ("auditório", "006627"),
    ("estacionamento", "008843"),
];

const VOCABULARY: &str = "processo trata reforma escola municipal telhado muro ginásio \
    refeitório auditório estacionamento relatório orçamento anual despesas biblioteca \
    recibo pagamento mensalidade transporte escolar motorista cliente cidade pedido \
    cartao cartão postal viagem \
    Campinas Mariana calcular média notas alunos contrato praia férias aprovou";

struct Doc {
    path: String,
    format: &'static str,
    language: &'static str,
    passages: Vec<String>,
}

impl Doc {
    fn text(&self) -> String {
        self.passages.join("\n\n")
    }

    /// Its folders, name, and text.
    fn words(&self) -> BTreeSet<String> {
        words(&format!("{} {}", self.path, self.text()))
    }
}

fn doc(path: &str, format: &'static str, language: &'static str, passages: &[&str]) -> Doc {
    Doc {
        path: format!("files/{path}"),
        format,
        language,
        passages: passages.iter().map(ToString::to_string).collect(),
    }
}

const REPORT: &str = "O relatório apresenta o orçamento anual com as despesas da biblioteca \
    municipal durante a reforma.";

/// The documents in the order of their IDs.
fn documents() -> Vec<Doc> {
    let mut docs: Vec<Doc> = CONTRACTS
        .iter()
        .map(|(word, number)| {
            doc(
                &format!("documents/obras/contrato_{word}.txt"),
                "txt",
                "pt-BR",
                // The label says which contract a code is of.
                &[&format!(
                    "O processo {}-{number} trata da reforma do {word} da escola municipal.",
                    word.chars().take(3).collect::<String>().to_uppercase()
                )],
            )
        })
        .collect();
    docs.extend([
        doc(
            "documents/contabilidade/relatorio_orcamento.txt",
            "txt",
            "pt-BR",
            &[REPORT],
        ),
        doc(
            "documents/arquivo/relatorio_orcamento.txt",
            "txt",
            "pt-BR",
            &[REPORT],
        ),
        doc(
            "documents/digitalizado/recibo.pdf",
            "scanned-pdf",
            "pt-BR",
            &["Recibo do pagamento da mensalidade do transporte escolar assinado pelo motorista."],
        ),
        doc("documents/fotos/praia_ferias.png", "picture", "und", &[]),
        doc(
            "documents/dados/clientes.csv",
            "csv",
            "pt-BR",
            &["cliente Mariana cidade Campinas pedido 58213"],
        ),
        doc(
            "code/notas/calcular_media.py",
            "code",
            "en",
            &["def calcular(notas): return sum(notas) / len(notas)  # média dos alunos"],
        ),
        doc(
            "code/estilos/cartao_postal.css",
            "code",
            "en",
            &[".cartao { color: red } /* cartão postal da viagem */"],
        ),
        // The maker takes no sentence of a first passage for `content`.
        doc(
            "documents/biblioteca/ata.txt",
            "txt",
            "pt-BR",
            &[
                "Ata",
                "A biblioteca municipal aprovou o pagamento das despesas anual durante a reforma.",
            ],
        ),
    ]);
    // One word in each passage: it makes a word known to a second family and
    // puts no two words in one place.
    let vocabulary: Vec<&str> = VOCABULARY.split_whitespace().collect();
    docs.push(doc("documents/zz.txt", "txt", "pt-BR", &vocabulary));
    docs
}

struct Desk {
    _dir: TempDir,
    root: PathBuf,
    docs: Vec<Doc>,
}

fn document_id(at: usize) -> String {
    format!("doc-{at:03}")
}

fn jsonl(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

impl Desk {
    fn new() -> Self {
        Self::of(documents())
    }

    fn of(docs: Vec<Doc>) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("repo");
        let corpus = root.join("bench/corpora/sdc/sdc-desk");
        let mut files = Vec::new();
        let mut rows = Vec::new();
        let mut passage_rows = Vec::new();
        for (at, doc) in docs.iter().enumerate() {
            let id = document_id(at);
            let text = doc.text();
            let content = if text.is_empty() { "not a text" } else { &text };
            write(&corpus.join(&doc.path), content);
            let sha = sha256_text(content);
            files.push(json!({"path": doc.path, "byte_count": content.len(), "sha256": sha}));
            rows.push(json!({"_id": id, "title": id, "text": text, "metadata": {
                "relative_path": doc.path, "media_type": "text/plain", "format": doc.format,
                "languages": [doc.language],
                "file_class": if doc.path.starts_with("files/code") {
                    "source_code"
                } else {
                    "document"
                },
                "source_set_id": "fixture", "source_item_id": id,
                "source_sha256": "a".repeat(64), "content_sha256": sha,
                "text_sha256": sha256_text(&text), "byte_count": content.len(),
                "modified_at": "2024-01-01T00:00:00Z", "render_recipe_id": "txt-v1",
                "duplicate_cluster_ids": [], "version_group_id": null, "version_number": null,
                "is_latest": null, "boilerplate_family_ids": []}}));
            let mut start = 0;
            for (number, passage) in doc.passages.iter().enumerate() {
                // The order of the text is not the order of the IDs.
                let number = doc.passages.len() - 1 - number;
                passage_rows.push(json!({
                    "_id": format!("{id}:p:{number:03}"), "document_id": id, "text": passage,
                    "start_utf8": start, "end_utf8": start + passage.len(),
                    "text_sha256": sha256_text(passage), "kind": "paragraph",
                    "locator": {}, "boilerplate_family_id": null}));
                start += passage.len() + 2;
            }
        }
        let sidecars: BTreeMap<&str, String> = [
            ("corpus.jsonl", jsonl(&rows)),
            ("passages.jsonl", jsonl(&passage_rows)),
            ("extraction-truth.jsonl", String::new()),
            ("duplicate-clusters.jsonl", String::new()),
            ("versions.jsonl", String::new()),
        ]
        .into_iter()
        .map(|(name, text)| {
            write(&corpus.join(name), &text);
            (name, sha256_text(&text))
        })
        .collect();
        files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        let roots = ["files/documents", "files/code"];
        let hash = sha256_text(
            &serde_json::to_string(&json!({"files": files, "sidecars": sidecars,
                "default_roots": [roots[0]], "code_enabled_roots": roots}))
            .unwrap(),
        );
        write(
            &corpus.join("manifest.json"),
            &json!({"schema_version": 1, "corpus_id": "sdc-desk",
                "profile_sha256": "a".repeat(64), "source_set_sha256": "b".repeat(64),
                "seed": "s", "generator_version": "0", "renderer_lock_sha256": "c".repeat(64),
                "document_count": docs.len(), "passage_count": passage_rows.len(),
                "default_roots": [roots[0]], "code_enabled_roots": roots, "files": files,
                "sidecars": sidecars, "corpus_hash": hash})
            .to_string(),
        );
        Self {
            _dir: dir,
            root,
            docs,
        }
    }

    fn corpus(&self) -> PathBuf {
        self.root.join("bench/corpora/sdc/sdc-desk")
    }

    fn run(&self, output: &str, more: &[&str]) -> seeky_bench::Result<PathBuf> {
        let output = self.root.join(output);
        let mut args = vec![
            "desk-questions",
            "--corpus",
            "sdc-desk",
            "--output",
            output.to_str().unwrap(),
        ];
        args.extend(more);
        run_with_paths(
            &BenchPaths::at(self.root.clone()),
            args.into_iter().map(str::to_string).collect(),
        )?;
        Ok(output)
    }

    /// Run with a file of missing subjects, one line for each text.
    fn run_missing(&self, texts: &[&str]) -> seeky_bench::Result<PathBuf> {
        let rows: Vec<Value> = texts
            .iter()
            .map(|text| json!({"text": text, "language": "pt"}))
            .collect();
        let missing = self.root.join("missing.jsonl");
        write(&missing, &jsonl(&rows));
        self.run(
            "questions.json",
            &["--per-kind", "50", "--missing", missing.to_str().unwrap()],
        )
    }

    fn holding(&self, id: &Value) -> &Doc {
        let at = id.as_str().unwrap().strip_prefix("doc-").unwrap();
        &self.docs[at.parse::<usize>().unwrap()]
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn list<'a>(value: &'a Value, name: &str) -> &'a Vec<Value> {
    value[name].as_array().unwrap()
}

/// The words of a text, in lower case.
fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// The words of a question that a file must have: no filter, nothing left out.
fn wanted(text: &str) -> BTreeSet<String> {
    let typed: Vec<&str> = text
        .split_whitespace()
        .filter(|word| !word.starts_with("ext:") && !word.starts_with('-'))
        .collect();
    words(&typed.join(" "))
}

#[test]
fn the_questions_of_a_corpus_name_documents_that_hold_their_words() {
    let desk = Desk::new();
    let output = desk
        .run("questions.json", &["--per-kind", "50", "--seed", "seed-1"])
        .unwrap();
    let found = read(&output);
    assert_eq!(found["schema_version"], 1);
    assert_eq!(found["kind"], "desk_questions");
    assert_eq!(found["corpus_id"], "sdc-desk");
    assert_eq!(
        found["corpus_hash"],
        read(&desk.corpus().join("manifest.json"))["corpus_hash"]
    );
    assert_eq!(found["seed"], "seed-1");
    assert_eq!(found["per_kind"], 50);
    assert_eq!(found["without_answer"], json!([]));

    let questions = list(&found, "questions");
    let mut with_evidence = 0;
    for question in questions {
        let text = question["text"].as_str().unwrap();
        let targets = list(question, "target_document_ids");
        let ids: Vec<&str> = targets.iter().map(|id| id.as_str().unwrap()).collect();
        assert!(ids.is_sorted() && !ids.is_empty(), "{question}");
        // The other number of a word is not in the file.
        if question["kind"] != "number_swapped" {
            let wanted = wanted(text);
            assert!(
                targets
                    .iter()
                    .any(|id| wanted.is_subset(&desk.holding(id).words())),
                "{question}"
            );
        }
        let evidence = &question["evidence"];
        if evidence.is_null() {
            continue;
        }
        with_evidence += 1;
        assert!(targets.contains(&evidence["document_id"]), "{question}");
        let passage = evidence["passage_id"].as_str().unwrap();
        let (id, number) = passage.split_once(":p:").unwrap();
        assert_eq!(id, evidence["document_id"].as_str().unwrap());
        // The IDs of the builder run from the end of the text.
        let passages = &desk.holding(&json!(id)).passages;
        let passage = &passages[passages.len() - 1 - number.parse::<usize>().unwrap()];
        if question["kind"] == "content" || question["kind"] == "function_words" {
            assert!(wanted(text).is_subset(&words(passage)), "{question}");
        }
    }
    assert!(with_evidence > 0);
    let kinds: BTreeSet<&str> = questions
        .iter()
        .map(|question| question["kind"].as_str().unwrap())
        .collect();
    for kind in ["name", "no_text", "content", "code_number", "scan", "data"] {
        assert!(kinds.contains(kind), "no question of the kind {kind}");
    }
}

#[test]
fn the_folders_of_a_file_begin_with_the_name_of_its_root() {
    let desk = Desk::new();
    let found = read(&desk.run("questions.json", &["--per-kind", "50"]).unwrap());
    // The only file of `dados`: the folder that says something is the root.
    assert!(
        list(&found, "questions").iter().any(
            |question| question["kind"] == "folder" && question["text"] == "documents clientes"
        )
    );
}

#[test]
fn copies_are_one_family_and_a_scanned_page_is_a_recognized_file() {
    let desk = Desk::new();
    let output = desk.run("questions.json", &["--per-kind", "50"]).unwrap();
    let found = read(&output);
    let path_of = |id: &Value| desk.holding(id).path.clone();
    let of_kind = |kind: &str| -> Vec<&Value> {
        list(&found, "questions")
            .iter()
            .filter(|question| question["kind"] == kind)
            .collect()
    };
    // The title is the same in both copies, so both answer it.
    let titles = of_kind("title");
    let both = titles
        .iter()
        .find(|question| question["text"].as_str().unwrap().contains("orçamento"))
        .unwrap();
    assert_eq!(both["answer"], "family");
    assert_eq!(
        list(both, "target_document_ids")
            .iter()
            .map(path_of)
            .collect::<Vec<_>>(),
        [
            "files/documents/contabilidade/relatorio_orcamento.txt",
            "files/documents/arquivo/relatorio_orcamento.txt",
        ]
    );
    let scans = of_kind("scan");
    assert_eq!(scans.len(), 1);
    assert_eq!(
        path_of(&scans[0]["target_document_ids"][0]),
        "files/documents/digitalizado/recibo.pdf"
    );
}

// SPEC-0004-R31
#[test]
fn a_file_that_the_application_does_not_read_is_no_target() {
    let desk = Desk::new();
    let output = desk.run("questions.json", &["--per-kind", "50"]).unwrap();
    let found = read(&output);
    let targets: BTreeSet<&str> = list(&found, "questions")
        .iter()
        .flat_map(|question| list(question, "target_document_ids"))
        .map(|id| desk.holding(id).path.as_str())
        .collect();
    assert!(targets.contains("files/code/notas/calcular_media.py"));
    assert!(!targets.contains("files/code/estilos/cartao_postal.css"));
}

#[test]
fn a_changed_value_is_in_no_file_keeps_its_shape_and_comes_from_an_unused_question() {
    let desk = Desk::new();
    let output = desk
        .run("questions.json", &["--per-kind", "1", "--changed", "10"])
        .unwrap();
    let found = read(&output);
    let used: BTreeSet<String> = list(&found, "questions")
        .iter()
        .map(|question| question["text"].as_str().unwrap().to_lowercase())
        .collect();
    let in_files: BTreeSet<String> = desk.docs.iter().flat_map(Doc::words).collect();
    let changed = list(&found, "without_answer");
    // Fewer than asked for: each unused question with a value, once.
    assert!((3..10).contains(&changed.len()), "{}", changed.len());
    let mut texts = BTreeSet::new();
    for question in changed {
        assert_eq!(question["reason"], "value_changed");
        assert_eq!(question["language"], "pt");
        let text = question["text"].as_str().unwrap().to_lowercase();
        assert!(texts.insert(text.clone()), "a text comes twice: {text}");
        let digits: Vec<String> = words(&text)
            .into_iter()
            .filter(|word| word.chars().any(|c| c.is_ascii_digit()))
            .collect();
        assert_eq!(digits.len(), 1, "{text}");
        let new = &digits[0];
        assert!(!in_files.contains(new), "{text}");
        assert!(new.chars().all(|c| c.is_ascii_digit()), "{text}");
        // The numbers of the contracts have 6 digits, the order of the data 5.
        assert!(matches!(new.len(), 5 | 6), "{text}");
        // With the old number back, it is no question of the set.
        for number in CONTRACTS.iter().map(|(_, number)| *number).chain(["58213"]) {
            assert!(
                !used.contains(&text.replace(new.as_str(), number)),
                "{text}"
            );
        }
    }
}

#[test]
fn a_new_value_that_some_file_has_is_not_taken() {
    let args = ["--per-kind", "1", "--changed", "10"];
    let new_values = |desk: &Desk| -> BTreeSet<String> {
        let found = read(&desk.run("questions.json", &args).unwrap());
        list(&found, "without_answer")
            .iter()
            .flat_map(|question| words(question["text"].as_str().unwrap()))
            .filter(|word| word.chars().all(|c| c.is_ascii_digit()))
            .collect()
    };
    let before = new_values(&Desk::new());
    assert!(!before.is_empty());
    // The same desk, with a file that has these values: the seed gives them
    // first again, and they are refused.
    let mut docs = documents();
    let values: Vec<&str> = before.iter().map(String::as_str).collect();
    docs.push(doc("documents/zzz.txt", "txt", "pt-BR", &values));
    let after = new_values(&Desk::of(docs));
    assert!(!after.is_empty());
    assert!(after.is_disjoint(&before), "{after:?} {before:?}");
}

#[test]
fn a_missing_subject_that_no_file_has_is_written_in_its_order() {
    let desk = Desk::new();
    // The two words of the last one are in different passages and files.
    let texts = [
        "manual da impressora laser",
        "receita de bolo",
        "telhado biblioteca",
    ];
    let output = desk.run_missing(&texts).unwrap();
    let written: Vec<Value> = texts
        .iter()
        .map(|text| json!({"reason": "subject_missing", "text": text, "language": "pt"}))
        .collect();
    assert_eq!(read(&output)["without_answer"], Value::from(written));
}

#[test]
fn a_missing_subject_that_a_file_answers_is_refused_by_its_line() {
    let desk = Desk::new();
    for answered in [
        // One passage, without regard to case and accents.
        "REFORMA do GINASIO",
        // One name.
        "praia ferias",
        // Short words and a filter do not count.
        "o telhado da reforma ext:pdf",
    ] {
        let failure = desk
            .run_missing(&["receita de bolo", answered])
            .unwrap_err();
        assert_eq!(failure.code, 3, "{answered}");
        assert!(failure.message.contains("line 2"), "{}", failure.message);
        assert!(!failure.message.contains(answered), "{}", failure.message);
        assert!(!desk.root.join("questions.json").exists());
    }
}

#[test]
fn a_broken_line_of_missing_subjects_is_refused_by_its_number() {
    let desk = Desk::new();
    let missing = desk.root.join("missing.jsonl");
    for line in ["not json", r#"{"text": "a b", "language": "pt"}"#] {
        write(
            &missing,
            &format!("{{\"text\": \"receita de bolo\", \"language\": \"pt\"}}\n{line}\n"),
        );
        let failure = desk
            .run(
                "questions.json",
                &["--per-kind", "5", "--missing", missing.to_str().unwrap()],
            )
            .unwrap_err();
        assert_eq!(failure.code, 3, "{line}");
        assert!(failure.message.contains("line 2"), "{}", failure.message);
    }
}

#[test]
fn the_same_corpus_and_seed_give_the_same_bytes() {
    let desk = Desk::new();
    let args = ["--per-kind", "2", "--changed", "2", "--seed", "a"];
    let first = desk.run("first.json", &args).unwrap();
    let second = desk.run("second.json", &args).unwrap();
    assert_eq!(
        std::fs::read(first).unwrap(),
        std::fs::read(second).unwrap()
    );
}

#[test]
fn a_corpus_with_a_wrong_hash_is_refused_as_the_loader_refuses_it() {
    let desk = Desk::new();
    let passages = desk.corpus().join("passages.jsonl");
    let mut text = std::fs::read_to_string(&passages).unwrap();
    text.push('\n');
    std::fs::write(&passages, text).unwrap();
    let expected = load_sdc_corpus(&desk.corpus()).err().unwrap().to_string();
    assert!(expected.contains("HASH_MISMATCH"), "{expected}");
    let failure = desk
        .run("questions.json", &["--per-kind", "5"])
        .unwrap_err();
    assert_eq!(failure.code, 3);
    assert_eq!(failure.message, expected);
    assert!(!desk.root.join("questions.json").exists());
}

#[test]
fn the_command_prints_numbers_and_no_text_of_a_question() {
    let desk = Desk::new();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_seeky-bench"))
        .env("SEEKY_BENCH_ROOT", &desk.root)
        .args(["desk-questions", "--corpus", "sdc-desk", "--per-kind", "50"])
        .args(["--changed", "2", "--output"])
        .arg(desk.root.join("questions.json"))
        .output()
        .unwrap();
    assert!(run.status.success());
    let printed = String::from_utf8(run.stdout).unwrap().to_lowercase();
    assert!(printed.contains("code_number"), "{printed}");
    assert!(printed.contains("value_changed"), "{printed}");
    for (word, _) in CONTRACTS {
        assert!(!printed.contains(word), "{printed}");
    }
}
