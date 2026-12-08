//! Print the deterministic query class (SPEC-0010-R15, §5.2) of each query.
//!
//! Internal measurement tooling for per-class benchmark breakdowns (plan
//! `2026-12-07-search-relevance-funnel-bottlenecks`, step S1.3). The class
//! rule table reads one index input, the extension set (`files.ext`, for the
//! known-item `<name> <ext>` shape), so pass the index's extensions to get the
//! class the engine assigns under the default `QueryConfig`.
//!
//! Input on stdin: one `query_id<TAB>query text` per line. Output on stdout:
//! one `query_id<TAB>class` per line, in input order. Lines without a tab are
//! skipped.
//!
//! ```text
//! cargo run -q -p seeky-search --example query-classes -- --extensions pdf,docx < queries.tsv
//! ```

use seeky_core::{QueryClass, QueryConfig};
use seeky_search::{QueryEnvironment, analyze};
use std::io::{self, BufRead, Write};

fn class_name(class: QueryClass) -> &'static str {
    match class {
        QueryClass::Navigational => "navigational",
        QueryClass::Identifier => "identifier",
        QueryClass::Conceptual => "conceptual",
        QueryClass::Mixed => "mixed",
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let extensions: Vec<String> = match args.as_slice() {
        [] => Vec::new(),
        [flag, list] if flag == "--extensions" => {
            let mut extensions: Vec<String> = list
                .split(',')
                .map(|ext| ext.trim().trim_start_matches('.').to_lowercase())
                .filter(|ext| !ext.is_empty())
                .collect();
            extensions.sort();
            extensions.dedup();
            extensions
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "usage: query-classes [--extensions ext1,ext2,...] < queries.tsv",
            ));
        }
    };
    let config = QueryConfig::default();
    let environment = QueryEnvironment {
        extensions: &extensions,
        ..QueryEnvironment::default()
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line?;
        let Some((id, text)) = line.split_once('\t') else {
            continue;
        };
        let analysis = analyze(text, &config, &environment);
        writeln!(out, "{id}\t{}", class_name(analysis.class))?;
    }
    Ok(())
}
