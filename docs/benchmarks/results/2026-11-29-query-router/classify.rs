//! One-off WP-4.2 classifier over the committed `sdc-smoke-v1` dev queries.
//!
//! Not part of the workspace build (it lives under `docs/`); run it from a
//! scratch crate that path-depends on `crates/seeky-search` and
//! `crates/seeky-core`, as described in the report's §5. It prints the §2.1
//! table and the rule histogram; it builds no index and loads no model.
//!
//! Prints a per-category x language table of query-class counts, the rule
//! histogram, and the queries whose class is not `mixed`. No index is built and
//! no model runs: only `seeky_search::analyze` is called.

use seeky_core::QueryConfig;
use seeky_search::{QueryEnvironment, analyze};
use std::collections::BTreeMap;
use std::io::BufRead;

fn main() {
    let root = std::path::Path::new("C:/Users/bernh/Documents/GitHub/seeky-wp42");
    let queries = root.join("bench/qrels/sdc/sdc-smoke-v1/queries.dev.jsonl");
    let corpus = root.join("bench/corpora/sdc/sdc-smoke/files/documents");

    let mut extensions: Vec<String> = Vec::new();
    collect_extensions(&corpus, &mut extensions);
    extensions.sort();
    extensions.dedup();

    let environment = QueryEnvironment {
        now_ns: Some(1_795_966_200_000_000_000),
        extensions: &extensions,
        roots: &[],
    };
    let config = QueryConfig::default();

    let file = std::fs::File::open(&queries).expect("queries");
    let mut rows: BTreeMap<(String, String), Row> = BTreeMap::new();
    let mut rules: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut notable: Vec<String> = Vec::new();
    let mut total = Row::default();
    let mut queries_used = 0_usize;
    for line in std::io::BufReader::new(file).lines() {
        let line = line.expect("line");
        if line.trim().is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(&line).expect("json");
        let configuration = value["configuration"].as_str().unwrap_or("default");
        if configuration != "default" {
            continue;
        }
        queries_used += 1;
        let text = value["text"].as_str().unwrap_or("");
        let category = value["category"].as_str().unwrap_or("?").to_string();
        let language = value["language_slice"].as_str().unwrap_or("?").to_string();
        let analysis = analyze(text, &config, &environment);
        let key = (category.clone(), language.clone());
        let row = rows.entry(key).or_default();
        row.queries += 1;
        *row.classes.entry(format!("{:?}", analysis.class)).or_insert(0) += 1;
        if !analysis.filter_syntax.is_empty() {
            row.filters += 1;
        }
        if !analysis.phrases.is_empty() {
            row.phrases += 1;
        }
        for rule in &analysis.rules {
            *rules.entry(rule.label()).or_insert(0) += 1;
        }
        if !matches!(analysis.class, seeky_core::QueryClass::Mixed) {
            notable.push(format!("{category}/{language} {:?}: {text}", analysis.class));
        }
        total.queries += 1;
        *total.classes.entry(format!("{:?}", analysis.class)).or_insert(0) += 1;
        if !analysis.filter_syntax.is_empty() {
            total.filters += 1;
        }
        if !analysis.phrases.is_empty() {
            total.phrases += 1;
        }
    }

    println!("extensions: {}", extensions.join(","));
    println!("queries: {queries_used}");
    println!();
    println!("| category | language | queries | classes | filters | phrases |");
    println!("|---|---|---|---|---|---|");
    for ((category, language), row) in &rows {
        println!(
            "| {category} | {language} | {} | {} | {} | {} |",
            row.queries,
            classes(row),
            row.filters,
            row.phrases
        );
    }
    println!(
        "| **total** | — | {} | {} | {} | {} |",
        total.queries,
        classes(&total),
        total.filters,
        total.phrases
    );
    println!();
    println!("| rule | queries |");
    println!("|---|---|");
    for (rule, count) in &rules {
        println!("| {rule} | {count} |");
    }
    println!();
    println!("## Queries not classified mixed ({})", notable.len());
    for line in &notable {
        println!("- {line}");
    }
}

#[derive(Default)]
struct Row {
    queries: usize,
    classes: BTreeMap<String, usize>,
    filters: usize,
    phrases: usize,
}

fn classes(row: &Row) -> String {
    row.classes
        .iter()
        .map(|(class, count)| format!("{class} {count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn collect_extensions(dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_extensions(&path, out);
        } else if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
            out.push(extension.to_ascii_lowercase());
        }
    }
}
