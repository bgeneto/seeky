//! Chunk-size statistics for the WP-2.10 chunking bake-off.
//!
//! This is internal measurement tooling, never part of the product. It runs the
//! same extraction service and the same chunking plans as the engine, then
//! reports, per plan:
//!
//! - chunk count and character/token size distribution;
//! - characters of the document that no chunk covers (the as-built chunker
//!   silently drops windows shorter than 40 characters);
//! - documents that produced no chunk at all;
//! - how many chunks carry an in-document heading path.
//!
//! Real-token overflow against a candidate tokenizer's maximum is measured by
//! [`measure-tokens.py`] in the results directory, from the chunk dump this
//! tool writes with `--dump`. The chunker itself stays model-independent: the
//! tokenizer is a measurement instrument here, not an input to a boundary
//! (SPEC-0008-R20).
//!
//! ```text
//! cargo run -p seeky-extract --release --example chunk_sizes -- \
//!   --corpus <dir> --plan "chars,chars=1200,overlap=200" --limit 600 \
//!   --dump <scratch>/dump --out <dir>/sizes/<corpus>.json
//! ```
//!
//! The dump is scratch data (hundreds of MB on a large corpus) and is never
//! committed; the JSON report and the token summary are.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use seeky_core::{CancelToken, ExtractInput, ExtractLimits, ExtractionService, classify_extension};
use seeky_extract::{ChunkPlan, InProcessExtraction, chunk_text, chunk_text_of, chunk_with_plan};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

struct Args {
    corpus: PathBuf,
    label: String,
    plans: Vec<String>,
    limit: usize,
    dump: Option<PathBuf>,
    out: PathBuf,
}

fn parse_args() -> Result<Args, String> {
    let mut corpus = None;
    let mut label = None;
    let mut plans = Vec::new();
    let mut limit = 600usize;
    let mut dump = None;
    let mut out = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{argument} requires a value"))
        };
        match argument.as_str() {
            "--corpus" => corpus = Some(PathBuf::from(value()?)),
            "--label" => label = Some(value()?),
            "--plan" => plans.push(value()?),
            "--limit" => {
                limit = value()?
                    .parse()
                    .map_err(|_| "--limit must be an integer".to_string())?;
            }
            "--dump" => dump = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let corpus = corpus.ok_or("--corpus is required")?;
    let label = label.unwrap_or_else(|| {
        corpus
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("corpus")
            .to_string()
    });
    Ok(Args {
        corpus,
        label,
        plans: if plans.is_empty() {
            return Err("at least one --plan is required".into());
        } else {
            plans
        },
        limit,
        dump,
        out: out.ok_or("--out is required")?,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args().map_err(|error| error.clone())?;
    let service = InProcessExtraction::new();

    let mut files = Vec::new();
    collect(&args.corpus, &mut files)?;
    files.sort();
    let total = files.len();
    let stride = files.len().div_ceil(args.limit.max(1)).max(1);
    let sample: Vec<PathBuf> = files
        .iter()
        .step_by(stride)
        .take(args.limit)
        .cloned()
        .collect();

    let mut plans = Vec::new();
    for spec in &args.plans {
        // "legacy" is not a plan: it runs the deployed chunker, which has no
        // recipe to parse. The placeholder is never used.
        let plan = if spec == "legacy" {
            ChunkPlan::CHARS_BASELINE
        } else {
            ChunkPlan::parse(spec).map_err(|error| format!("{spec:?}: {error}"))?
        };
        plans.push((spec.clone(), plan));
    }

    // One extraction pass feeds every plan. Failures are counted per extension
    // because a plan comparison is only valid over the documents every plan
    // could read.
    let mut documents = Vec::new();
    let mut failures: BTreeMap<String, u64> = BTreeMap::new();
    let mut reasons: BTreeMap<String, String> = BTreeMap::new();
    let mut too_short = 0u64;
    for path in &sample {
        match extract(&service, path) {
            Some(document) if document.text.trim().chars().count() >= 20 => {
                documents.push(document);
            }
            Some(_) => too_short += 1,
            None => {
                let extension = extension_of(path);
                *failures.entry(extension.clone()).or_default() += 1;
                let reason = extract_error(&service, path);
                reasons.entry(extension).or_insert_with(|| reason);
            }
        }
    }

    if let Some(directory) = &args.dump {
        std::fs::create_dir_all(directory)?;
    }
    let mut results = Vec::new();
    for (spec, plan) in &plans {
        let dump = args
            .dump
            .as_ref()
            .map(|directory| directory.join(format!("{}.jsonl", slug(spec))));
        results.push(measure(spec, plan, &documents, dump.as_deref()));
    }

    let report = json!({
        "schema_version": 2,
        "corpus": args.label,
        "documents_total": total,
        "documents_sampled": documents.len(),
        "documents_too_short": too_short,
        "extraction_failures": failures,
        "extraction_failure_reasons": reasons,
        "sample_stride": stride,
        "plans": results,
    });
    std::fs::write(&args.out, serde_json::to_string_pretty(&report)?)?;
    println!("wrote {}", args.out.display());
    Ok(())
}

/// A file-name-safe form of a plan spec, used for the dump files.
fn slug(spec: &str) -> String {
    spec.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files)?;
            continue;
        }
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("");
        if classify_extension(extension).is_some() {
            files.push(path);
        }
    }
    Ok(())
}

fn extract(service: &InProcessExtraction, path: &Path) -> Option<seeky_core::ExtractedDocument> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let (format, class) = classify_extension(extension)?;
    let limits = ExtractLimits::for_format(format);
    let input = ExtractInput {
        path,
        format,
        class,
    };
    service.extract(&input, &limits, &CancelToken::new()).ok()
}

/// The first error message for an extension, so a coverage gap is diagnosable.
fn extract_error(service: &InProcessExtraction, path: &Path) -> String {
    let extension = extension_of(path);
    let Some((format, class)) = classify_extension(&extension) else {
        return "unsupported".to_string();
    };
    let limits = ExtractLimits::for_format(format);
    let input = ExtractInput {
        path,
        format,
        class,
    };
    match service.extract(&input, &limits, &CancelToken::new()) {
        Ok(_) => "read on retry".to_string(),
        Err(error) => format!("{error}"),
    }
}

/// Everything one plan produced for one document.
struct Pass {
    spans: Vec<(u32, u32)>,
    heading_paths: usize,
    texts: Vec<String>,
    inputs: Vec<String>,
    sizes: Vec<u64>,
}

fn measure(
    spec: &str,
    plan: &ChunkPlan,
    documents: &[seeky_core::ExtractedDocument],
    dump: Option<&Path>,
) -> Value {
    let is_deployed = spec == "legacy";
    let mut chars: Vec<u64> = Vec::new();
    let mut estimates: Vec<u64> = Vec::new();
    let mut documents_with_heading_path = 0usize;
    let mut chunk_count: u64 = 0;
    let mut uncovered: u64 = 0;
    let mut dropped_whole = 0usize;
    let mut doc_chars: u64 = 0;
    let mut writer = dump.and_then(|path| std::fs::File::create(path).ok());

    for document in documents {
        let characters: Vec<char> = document.text.chars().collect();
        doc_chars += characters.len() as u64;
        let pass = if is_deployed {
            let chunks = chunk_text(&document.text);
            Pass {
                spans: chunks
                    .iter()
                    .map(|(_, start, end)| {
                        (
                            u32::try_from(*start).unwrap_or(0),
                            u32::try_from(*end).unwrap_or(0),
                        )
                    })
                    .collect(),
                heading_paths: 0,
                texts: chunks.into_iter().map(|(text, _, _)| text).collect(),
                inputs: Vec::new(),
                sizes: Vec::new(),
            }
        } else {
            let (chunks, _) = chunk_with_plan(document, plan, &CancelToken::new());
            Pass {
                spans: chunks
                    .iter()
                    .map(|chunk| (chunk.span.start, chunk.span.end))
                    .collect(),
                heading_paths: chunks
                    .iter()
                    .filter(|chunk| !chunk.heading_path.is_empty())
                    .count(),
                texts: chunks
                    .iter()
                    .map(|chunk| chunk_text_of(document, chunk))
                    .collect(),
                inputs: if plan.heading_header {
                    chunks
                        .iter()
                        .map(|chunk| {
                            seeky_extract::embedding_input(document, chunk, 1).into_owned()
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                sizes: chunks
                    .iter()
                    .map(|chunk| u64::from(chunk.token_estimate))
                    .collect(),
            }
        };
        if pass.heading_paths > 0 {
            documents_with_heading_path += 1;
        }
        let mut covered = vec![false; characters.len()];
        for (start, end) in &pass.spans {
            let from = usize::try_from(*start).unwrap_or(0).min(covered.len());
            let to = usize::try_from(*end).unwrap_or(0).min(covered.len());
            for slot in &mut covered[from..to] {
                *slot = true;
            }
        }
        uncovered += characters
            .iter()
            .zip(&covered)
            .filter(|(character, seen)| !**seen && !character.is_whitespace())
            .count() as u64;
        if characters
            .iter()
            .any(|character| !character.is_whitespace())
            && pass.spans.is_empty()
        {
            dropped_whole += 1;
        }
        chunk_count += pass.spans.len() as u64;
        for (index, (start, end)) in pass.spans.iter().enumerate() {
            chars.push(u64::from(end.saturating_sub(*start)));
            estimates.push(if is_deployed {
                estimate_from(&characters, *start, *end)
            } else {
                pass.sizes.get(index).copied().unwrap_or(0)
            });
        }
        if let Some(file) = writer.as_mut() {
            for (index, text) in pass.texts.iter().enumerate() {
                let input = pass.inputs.get(index).map_or("", String::as_str);
                let line = json!({ "text": text, "input": input });
                if let Err(error) = writeln!(file, "{line}") {
                    eprintln!("chunk dump stopped: {error}");
                    writer = None;
                    break;
                }
            }
        }
    }

    json!({
        "plan": spec,
        "documents": documents.len(),
        "chunks": chunk_count,
        "chunks_per_document": if documents.is_empty() { 0.0 } else { chunk_count as f64 / documents.len() as f64 },
        "documents_with_heading_path": documents_with_heading_path,
        "chars": size_table(&chars),
        "estimate_tokens": size_table(&estimates),
        "uncovered_non_whitespace_chars": uncovered,
        "uncovered_share": if doc_chars == 0 { 0.0 } else { uncovered as f64 / doc_chars as f64 },
        "documents_dropped_whole": dropped_whole,
    })
}

fn estimate_from(characters: &[char], start: u32, end: u32) -> u64 {
    let start = usize::try_from(start).unwrap_or(0);
    let end = usize::try_from(end).unwrap_or(0).min(characters.len());
    let text: String = characters
        .get(start..end)
        .map(|slice| slice.iter().collect())
        .unwrap_or_default();
    u64::from(seeky_extract::estimate_tokens(&text))
}

fn size_table(values: &[u64]) -> Value {
    json!({
        "mean": mean(values),
        "p50": percentile(values, 50),
        "p95": percentile(values, 95),
        "p99": percentile(values, 99),
        "max": values.iter().copied().max().unwrap_or(0),
    })
}

fn mean(values: &[u64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<u64>() as f64 / values.len() as f64
}

fn percentile(values: &[u64], percentile: usize) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let index = (sorted.len() - 1) * percentile / 100;
    sorted[index]
}
